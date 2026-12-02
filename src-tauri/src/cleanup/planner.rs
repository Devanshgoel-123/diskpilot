//! Builds a previewable cleanup plan from recommendation ids.
//!
//! The UI sends only ids; paths are always taken from the engine's own
//! recommendations, never from the UI.

use std::path::Path;

use crate::model::{CleanupMethod, CleanupPlan, PlanItem, PlanRejection, Recommendation};
use crate::recommend::policies::policy_for;
use crate::safety;

/// Plans expire so a stale preview can't be executed later.
pub const PLAN_TTL_MS: i64 = 10 * 60 * 1000;

pub fn build_plan(
    id: String,
    recommendations: &[Recommendation],
    selected_ids: &[String],
    method: CleanupMethod,
    scan_root: &Path,
    home: &Path,
    now_ms: i64,
) -> CleanupPlan {
    let mut items = Vec::new();
    let mut rejected = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    let mut seen = std::collections::HashSet::new();
    for rid in selected_ids {
        if !seen.insert(rid) {
            continue;
        }
        let reject = |path: &str, reason: String| PlanRejection {
            recommendation_id: rid.clone(),
            path: path.to_string(),
            reason,
        };
        let Some(rec) = recommendations.iter().find(|r| &r.id == rid) else {
            rejected.push(reject(
                "",
                "Recommendation not found; rescan and try again.".into(),
            ));
            continue;
        };
        if !rec.methods.contains(&method) {
            let reason = if rec.methods.is_empty() {
                "DiskPilot does not remove this item automatically.".to_string()
            } else {
                format!("“{}” is not offered for this item.", method.describe())
            };
            rejected.push(reject(&rec.path, reason));
            continue;
        }
        // Cleanup is confined to the scanned folder and to the home folder.
        let authorized = safety::authorize_destructive(&rec.path, scan_root, home)
            .and_then(|p| safety::ensure_within(&p, home).map(|_| p));
        if let Err(e) = authorized {
            rejected.push(reject(&rec.path, e.to_string()));
            continue;
        }
        if let Some(note) = policy_for(&rec.classification.rule_id).and_then(|p| p.before_you_start)
        {
            if !warnings.iter().any(|w| w == note) {
                warnings.push(note.to_string());
            }
        }
        items.push(PlanItem {
            recommendation_id: rec.id.clone(),
            title: rec.title.clone(),
            path: rec.path.clone(),
            bytes: rec.bytes,
            file_count: rec.file_count,
            tier: rec.tier,
            operation: method.describe().to_string(),
            keep_copy: None,
            was_file: std::path::Path::new(&rec.path)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file()),
            category: Some(rec.classification.category),
        });
    }

    // Dependencies of a project worked on recently: it stops running until
    // they are reinstalled, so name each one before anything is moved.
    let active: Vec<String> = items
        .iter()
        .filter_map(|i| recommendations.iter().find(|r| r.id == i.recommendation_id))
        .filter(|r| r.classification.rule_id == "node.node-modules")
        .filter_map(|r| {
            let days = (now_ms - r.last_activity_ms?) / crate::devtools::DAY_MS;
            (days < crate::devtools::STALE_DAYS).then(|| {
                let project = Path::new(&r.path)
                    .parent()
                    .and_then(Path::file_name)
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| r.path.clone());
                match days {
                    0 => format!("{project} (today)"),
                    1 => format!("{project} (yesterday)"),
                    d => format!("{project} ({d} days ago)"),
                }
            })
        })
        .collect();
    if !active.is_empty() {
        let (n, them) = if active.len() == 1 {
            ("1 project".to_string(), "It stops")
        } else {
            (format!("{} projects", active.len()), "They stop")
        };
        warnings.insert(
            0,
            format!(
                "Still in use? The package files of {n} changed in the last {} days: {}. {them} running until you reinstall their dependencies (npm install).",
                crate::devtools::STALE_DAYS,
                active.join(", ")
            ),
        );
    }

    match method {
        CleanupMethod::Trash => warnings.push(if cfg!(windows) {
            "Items go to the Recycle Bin. Their space is freed only when you empty the Recycle Bin; until then you can restore them."
                .into()
        } else {
            "Items go to the Trash. Their space is freed only when you empty the Trash; until then you can put them back."
                .into()
        }),
        CleanupMethod::Delete => warnings.push(
            "Permanently deleted items cannot be restored by DiskPilot.".into(),
        ),
    }

    CleanupPlan {
        id,
        created_at_ms: now_ms,
        method,
        total_bytes: items.iter().map(|i| i.bytes).sum(),
        items,
        rejected,
        warnings,
    }
}

/// Move items a running program is using (a project's dev server, say) to
/// `rejected`, with what to stop. `blocker` says why an item is in use.
pub fn exclude_in_use(plan: &mut CleanupPlan, blocker: impl Fn(&Path) -> Option<String>) {
    let items = std::mem::take(&mut plan.items);
    for item in items {
        match blocker(Path::new(&item.path)) {
            None => plan.items.push(item),
            Some(reason) => plan.rejected.push(PlanRejection {
                recommendation_id: item.recommendation_id,
                path: item.path,
                reason,
            }),
        }
    }
    plan.total_bytes = plan.items.iter().map(|i| i.bytes).sum();
}

/// Results older than this are re-measured when a preview is built.
pub const REMEASURE_AFTER_MS: i64 = 10 * 60 * 1000;

/// How long building a preview may spend re-measuring.
pub const REMEASURE_BUDGET: std::time::Duration = std::time::Duration::from_millis(1500);

/// What re-measuring one item found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remeasured {
    /// The path no longer exists.
    Missing,
    Size(u64),
    /// Measuring took too long; the scanned size is kept.
    TooSlow,
}

/// Replace scanned sizes with what is on disk now, so a preview built from
/// older (for example, saved) results shows current figures. Items that no
/// longer exist move to `rejected`. Items are measured side by side, and
/// one too big to measure quickly keeps its scanned size, so the preview
/// never waits on a single huge folder.
pub fn refresh_sizes(plan: &mut CleanupPlan, measure: impl Fn(&Path) -> Remeasured + Sync) {
    use rayon::prelude::*;
    let items = std::mem::take(&mut plan.items);
    let found: Vec<Remeasured> = items
        .par_iter()
        .map(|item| measure(Path::new(&item.path)))
        .collect();
    for (mut item, found) in items.into_iter().zip(found) {
        match found {
            Remeasured::Size(bytes) => {
                item.bytes = bytes;
                plan.items.push(item);
            }
            Remeasured::TooSlow => plan.items.push(item),
            Remeasured::Missing => plan.rejected.push(PlanRejection {
                recommendation_id: item.recommendation_id,
                path: item.path,
                reason: "No longer exists. It was moved or removed after the scan.".into(),
            }),
        }
    }
    plan.total_bytes = plan.items.iter().map(|i| i.bytes).sum();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Classification, Confidence, Tier};

    fn rec(path: &str, rule: &str, methods: Vec<CleanupMethod>) -> Recommendation {
        Recommendation {
            id: path.into(),
            title: "t".into(),
            path: path.into(),
            bytes: 100,
            file_count: 1,
            tier: Tier::LikelySafe,
            confidence: Confidence::High,
            classification: Classification {
                category: Category::Cache,
                label: "l".into(),
                explanation: "e".into(),
                rule_id: rule.into(),
                confidence: Confidence::High,
                matched_path: None,
            },
            detected_because: String::new(),
            safe_because: String::new(),
            risks: String::new(),
            proposed_action: String::new(),
            methods,
            alternative: None,
            estimated_reclaim_bytes: 100,
            last_activity_ms: None,
            notes: vec![],
            source: "scan".into(),
            marker: None,
            clear_in_app: None,
        }
    }

    fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = crate::test_support::sandbox();
        let home = crate::platform::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(home.join("proj/node_modules")).unwrap();
        std::fs::create_dir_all(home.join("Library/Caches/com.x")).unwrap();
        (dir, home)
    }

    #[test]
    fn names_recently_active_projects_before_anything_moves() {
        let (_d, home) = fixture();
        let day = crate::devtools::DAY_MS;
        let now = 1_000 * day;
        let mut recs = Vec::new();
        for (name, days_ago) in [("app", 12), ("old", 200)] {
            let nm = home.join(name).join("node_modules");
            std::fs::create_dir_all(&nm).unwrap();
            let mut r = rec(
                &nm.display().to_string(),
                "node.node-modules",
                vec![CleanupMethod::Trash],
            );
            r.last_activity_ms = Some(now - days_ago * day);
            recs.push(r);
        }
        let ids: Vec<String> = recs.iter().map(|r| r.id.clone()).collect();
        let plan = build_plan(
            "p".into(),
            &recs,
            &ids,
            CleanupMethod::Trash,
            &home,
            &home,
            now,
        );
        assert_eq!(plan.items.len(), 2, "still allowed, only warned about");
        let first = &plan.warnings[0];
        assert!(first.starts_with("Still in use?"), "{first}");
        assert!(first.contains("app (12 days ago)"), "{first}");
        assert!(!first.contains("old"), "inactive projects are not named");

        // Only inactive projects: no such warning.
        let plan = build_plan(
            "p".into(),
            &recs,
            &ids[1..],
            CleanupMethod::Trash,
            &home,
            &home,
            now,
        );
        assert!(!plan.warnings.iter().any(|w| w.starts_with("Still in use?")));
    }

    #[test]
    fn plans_only_known_actionable_items_inside_home() {
        let (_d, home) = fixture();
        let nm = home.join("proj/node_modules").display().to_string();
        let cache = home.join("Library/Caches/com.x").display().to_string();
        let recs = vec![
            rec(&nm, "node.node-modules", vec![CleanupMethod::Trash]),
            rec(
                &cache,
                "library.caches",
                vec![CleanupMethod::Trash, CleanupMethod::Delete],
            ),
            rec(
                "/System/Library",
                "system.system",
                vec![CleanupMethod::Trash],
            ),
            rec(
                &home.join("Docker").display().to_string(),
                "docker.desktop-vm",
                vec![],
            ),
        ];
        let ids: Vec<String> = recs
            .iter()
            .map(|r| r.id.clone())
            .chain(["bogus".into()])
            .collect();
        let plan = build_plan(
            "p".into(),
            &recs,
            &ids,
            CleanupMethod::Trash,
            &home,
            &home,
            0,
        );
        let planned: Vec<&str> = plan.items.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(planned, vec![nm.as_str(), cache.as_str()]);
        assert_eq!(plan.rejected.len(), 3);
        assert_eq!(plan.total_bytes, 200);
        assert!(plan.warnings.iter().any(|w| w.contains(if cfg!(windows) {
            "Recycle Bin"
        } else {
            "Trash"
        })));
        assert!(plan.warnings.iter().any(|w| w.contains("Quit")));
    }

    #[test]
    fn permanent_delete_requires_the_policy_to_allow_it() {
        let (_d, home) = fixture();
        let nm = home.join("proj/node_modules").display().to_string();
        let recs = vec![rec(&nm, "node.node-modules", vec![CleanupMethod::Trash])];
        let plan = build_plan(
            "p".into(),
            &recs,
            &[nm],
            CleanupMethod::Delete,
            &home,
            &home,
            0,
        );
        assert!(plan.items.is_empty());
        assert_eq!(plan.rejected.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_protected_and_symlinked_targets() {
        let (_d, home) = fixture();
        std::os::unix::fs::symlink(home.join("proj"), home.join("link")).unwrap();
        let via_link = home.join("link/node_modules").display().to_string();
        let caches_root = home.join("Library/Caches").display().to_string();
        let recs = vec![
            rec(&via_link, "node.node-modules", vec![CleanupMethod::Trash]),
            rec(&caches_root, "library.caches", vec![CleanupMethod::Trash]),
        ];
        let ids = vec![via_link, caches_root];
        let plan = build_plan(
            "p".into(),
            &recs,
            &ids,
            CleanupMethod::Trash,
            &home,
            &home,
            0,
        );
        assert!(plan.items.is_empty(), "{:?}", plan.items);
        assert_eq!(plan.rejected.len(), 2);
    }

    #[test]
    fn items_in_use_are_refused_with_what_to_stop() {
        let (_d, home) = fixture();
        let nm = home.join("proj/node_modules").display().to_string();
        let cache = home.join("Library/Caches/com.x").display().to_string();
        let recs = vec![
            rec(&nm, "node.node-modules", vec![CleanupMethod::Trash]),
            rec(&cache, "library.caches", vec![CleanupMethod::Trash]),
        ];
        let ids = vec![nm.clone(), cache.clone()];
        let mut plan = build_plan(
            "p".into(),
            &recs,
            &ids,
            CleanupMethod::Trash,
            &home,
            &home,
            0,
        );
        exclude_in_use(&mut plan, |p| {
            (p == Path::new(&nm)).then(|| "node.exe (process 7) is running".to_string())
        });
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].path, cache);
        assert_eq!(plan.total_bytes, 100);
        assert_eq!(plan.rejected.len(), 1);
        assert_eq!(plan.rejected[0].path, nm);
        assert!(plan.rejected[0].reason.contains("node.exe"));
    }

    #[test]
    fn refresh_sizes_remeasures_and_drops_missing_items() {
        let (_d, home) = fixture();
        let nm = home.join("proj/node_modules").display().to_string();
        let cache = home.join("Library/Caches/com.x").display().to_string();
        let recs = vec![
            rec(&nm, "node.node-modules", vec![CleanupMethod::Trash]),
            rec(&cache, "library.caches", vec![CleanupMethod::Trash]),
        ];
        let ids = vec![nm.clone(), cache.clone()];
        let mut plan = build_plan(
            "p".into(),
            &recs,
            &ids,
            CleanupMethod::Trash,
            &home,
            &home,
            0,
        );
        assert_eq!(plan.items.len(), 2);
        refresh_sizes(&mut plan, |p| {
            if p == Path::new(&nm) {
                Remeasured::Size(42)
            } else {
                Remeasured::Missing
            }
        });
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].bytes, 42);
        assert_eq!(plan.total_bytes, 42);
        assert_eq!(plan.rejected.len(), 1);
        assert_eq!(plan.rejected[0].path, cache);
    }

    #[test]
    fn an_item_too_big_to_measure_quickly_keeps_its_scanned_size() {
        let (_d, home) = fixture();
        let nm = home.join("proj/node_modules").display().to_string();
        let cache = home.join("Library/Caches/com.x").display().to_string();
        let recs = vec![
            rec(&nm, "node.node-modules", vec![CleanupMethod::Trash]),
            rec(&cache, "library.caches", vec![CleanupMethod::Trash]),
        ];
        let ids = vec![nm.clone(), cache.clone()];
        let mut plan = build_plan(
            "p".into(),
            &recs,
            &ids,
            CleanupMethod::Trash,
            &home,
            &home,
            0,
        );
        refresh_sizes(&mut plan, |p| {
            if p == Path::new(&nm) {
                Remeasured::TooSlow
            } else {
                Remeasured::Size(7)
            }
        });
        // Order is kept, and the slow one shows what the scan found.
        assert_eq!(plan.items[0].path, nm);
        assert_eq!(plan.items[0].bytes, 100);
        assert_eq!(plan.items[1].bytes, 7);
        assert_eq!(plan.total_bytes, 107);
        assert!(plan.rejected.is_empty());
    }
}
