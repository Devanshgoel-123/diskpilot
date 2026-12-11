//! Files and folders the user picked by hand in Storage.
//!
//! DiskPilot does not judge these: they become "Review first" items that go
//! to the Trash, and every one still passes the planner's safety checks
//! (`safety::authorize_destructive`, confined to the scanned folder and the
//! home folder) and is checked again when the cleanup runs.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::devtools::local_words;
use crate::model::{
    Classification, CleanupMethod, Confidence, PlanRejection, Recommendation, Tier,
};
use crate::scanner::DirIndex;

/// Where `source` says a recommendation came from.
pub const SOURCE: &str = "storage";

/// Places under the home folder whose contents are never removed by hand:
/// keys, credentials and the keychain. On Windows the safety layer already
/// protects the equivalent trees.
const KEY_TREES: &[&str] = &[".ssh", ".gnupg", "Library/Keychains"];

fn under_key_tree(path: &Path, home: &Path) -> bool {
    !cfg!(windows) && KEY_TREES.iter().any(|t| path.starts_with(home.join(t)))
}

/// Turns the paths picked in Storage into recommendations the planner can
/// plan, and says why any were left out. Folders must have been measured by
/// the last scan; files are measured now.
pub fn removal_recommendations(
    selected: &[String],
    index: &DirIndex,
    home: &Path,
    classify: &dyn Fn(&Path, bool) -> Classification,
) -> (Vec<Recommendation>, Vec<PlanRejection>) {
    let mut recs = Vec::new();
    let mut rejected = Vec::new();

    // Unique, valid paths.
    let mut parsed: Vec<(&String, PathBuf)> = Vec::with_capacity(selected.len());
    let mut seen = HashSet::with_capacity(selected.len());
    for raw in selected {
        if !seen.insert(raw.as_str()) {
            continue;
        }
        match crate::safety::parse_user_path(raw) {
            Ok(p) => parsed.push((raw, p)),
            Err(e) => rejected.push(reject(raw, &e.to_string())),
        }
    }
    // Anything inside another chosen folder is already included with it, so
    // it is not counted twice. Checked by walking each path's parents.
    let folders: HashSet<&Path> = parsed
        .iter()
        .filter(|(_, p)| index.contains_key(p))
        .map(|(_, p)| p.as_path())
        .collect();

    for (raw, path) in &parsed {
        if let Some(outer) = path.ancestors().skip(1).find(|a| folders.contains(a)) {
            let name = outer.file_name().map_or_else(
                || outer.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            rejected.push(reject(
                raw,
                &format!("Already included: it is inside “{name}”, which you also chose."),
            ));
            continue;
        }
        if under_key_tree(path, home) {
            rejected.push(reject(
                raw,
                "Keys and credentials are never removed by DiskPilot.",
            ));
            continue;
        }
        let Ok(meta) = path.symlink_metadata() else {
            rejected.push(reject(raw, "It is no longer there."));
            continue;
        };
        let is_dir = meta.file_type().is_dir();
        let (bytes, file_count) = if is_dir {
            let Some(s) = index.get(path) else {
                rejected.push(reject(raw, "Not measured by the last scan. Scan again."));
                continue;
            };
            (s.bytes, s.files)
        } else if meta.file_type().is_file() {
            (crate::scanner::allocated_bytes(&meta), 1)
        } else {
            // A link: the planner refuses it and says why.
            (0, 0)
        };
        recs.push(Recommendation {
            id: (*raw).clone(),
            title: path
                .file_name()
                .map_or_else(|| (*raw).clone(), |n| n.to_string_lossy().into_owned()),
            path: (*raw).clone(),
            bytes,
            file_count,
            tier: Tier::ReviewFirst,
            confidence: Confidence::High,
            classification: classify(path, is_dir),
            detected_because: "You chose it in Storage.".into(),
            safe_because: local_words(
                "It goes to the Trash, so you can put it back until the Trash is emptied.",
            ),
            risks: if is_dir {
                format!(
                    "Everything inside this folder goes with it ({}). DiskPilot cannot tell whether you still need it.",
                    crate::trash::plural(file_count, "file")
                )
            } else {
                "DiskPilot cannot tell whether you still need this file.".into()
            },
            proposed_action: local_words("Move to Trash"),
            methods: vec![CleanupMethod::Trash],
            alternative: None,
            estimated_reclaim_bytes: bytes,
            last_activity_ms: meta.modified().ok().and_then(crate::scanner::to_ms),
            notes: Vec::new(),
            source: SOURCE.into(),
            marker: None,
            clear_in_app: None,
        });
    }
    (recs, rejected)
}

fn reject(path: &str, reason: &str) -> PlanRejection {
    PlanRejection {
        recommendation_id: path.to_string(),
        path: path.to_string(),
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::DirStats;

    fn unknown(path: &Path, is_dir: bool) -> Classification {
        crate::classifier::Classifier::new(Path::new("/nonexistent-home")).classify_path(
            path,
            is_dir,
            &crate::classifier::FsProbe,
        )
    }

    fn stats(bytes: u64, files: u64) -> DirStats {
        DirStats {
            bytes,
            files,
            readable: true,
            ..Default::default()
        }
    }

    #[test]
    fn plans_chosen_files_and_measured_folders() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let folder = home.join("old-project");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), b"hello").unwrap();
        let file = home.join("big.iso");
        std::fs::write(&file, vec![0u8; 4096]).unwrap();
        let mut index = DirIndex::new();
        index.insert(folder.clone(), stats(9_000, 3));

        let paths = vec![
            folder.display().to_string(),
            file.display().to_string(),
            file.display().to_string(),
        ];
        let (recs, rejected) = removal_recommendations(&paths, &index, home, &unknown);
        assert!(rejected.is_empty(), "{rejected:?}");
        assert_eq!(recs.len(), 2, "a path chosen twice is planned once");
        let f = &recs[0];
        assert_eq!(
            (f.bytes, f.file_count, f.tier),
            (9_000, 3, Tier::ReviewFirst)
        );
        assert!(f.risks.contains("3 files"));
        assert_eq!(recs[1].file_count, 1);
        assert!(recs[1].bytes > 0);
        assert!(recs.iter().all(|r| r.methods == vec![CleanupMethod::Trash]));
    }

    #[test]
    fn items_inside_a_chosen_folder_are_not_counted_twice() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let folder = home.join("p");
        std::fs::create_dir(&folder).unwrap();
        let inner = folder.join("x.bin");
        std::fs::write(&inner, b"x").unwrap();
        let mut index = DirIndex::new();
        index.insert(folder.clone(), stats(10, 1));

        let paths = vec![inner.display().to_string(), folder.display().to_string()];
        let (recs, rejected) = removal_recommendations(&paths, &index, home, &unknown);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].path, folder.display().to_string());
        assert_eq!(rejected.len(), 1);
        assert!(rejected[0].reason.contains("Already included"));
    }

    #[test]
    fn refuses_missing_unmeasured_and_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let unmeasured = home.join("new-folder");
        std::fs::create_dir(&unmeasured).unwrap();
        let paths = vec![
            home.join("gone.txt").display().to_string(),
            unmeasured.display().to_string(),
            "relative/path".to_string(),
        ];
        let (recs, rejected) = removal_recommendations(&paths, &DirIndex::new(), home, &unknown);
        assert!(recs.is_empty());
        assert_eq!(rejected.len(), 3);
        assert!(rejected
            .iter()
            .any(|r| r.reason == "It is no longer there."));
        assert!(rejected.iter().any(|r| r.reason.contains("Scan again")));
    }

    #[cfg(not(windows))]
    #[test]
    fn never_offers_keys_and_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir(home.join(".ssh")).unwrap();
        let key = home.join(".ssh/id_ed25519");
        std::fs::write(&key, b"k").unwrap();
        let (recs, rejected) = removal_recommendations(
            &[key.display().to_string()],
            &DirIndex::new(),
            home,
            &unknown,
        );
        assert!(recs.is_empty());
        assert!(rejected[0].reason.contains("Keys and credentials"));
    }
}
