//! Read-only filesystem scanner.
//!
//! Guarantees:
//! - Never writes, renames or deletes anything.
//! - Never follows symbolic links (entries are read without following them).
//! - Never crosses into another volume (mount points are counted and skipped).
//! - Counts allocated blocks, not apparent size, and counts hard-linked files
//!   once.
//! - Unreadable folders are recorded as issues; the scan continues.
//!
//! The scanner knows nothing about Tauri. Progress is reported through a
//! callback so it can be tested in isolation.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rayon::prelude::*;

mod listing;
#[cfg(windows)]
mod mft;
#[cfg_attr(not(windows), allow(dead_code))]
mod ntfs;
#[doc(hidden)]
pub use listing::FORCE_PORTABLE;
#[cfg(windows)]
#[doc(hidden)]
pub use listing::LIST_BUFFER_BYTES;
use listing::{Kind, Stat};

use crate::classifier::rules::RuleKind;
use crate::classifier::{CachedClassifier, Classifier, Context, FsProbe, Probe, Resolved};
use crate::error::describe_io_error;
use crate::filekinds::{self, FileKind, FileKindGroup, LISTED_PER_KIND, MIN_LISTED_BYTES};
use crate::model::{
    Category, CategoryTotal, DetectedLocation, DirectorySize, FileEntry, ScanIssue, ScanProgress,
    ScanSummary,
};
use crate::platform;

const MAX_ERROR_SAMPLES: usize = 200;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub id: String,
    pub root: PathBuf,
    pub home: PathBuf,
    pub largest_files_limit: usize,
    pub locations_limit: usize,
    pub heavy_dirs_limit: usize,
    /// Apply rules matched by the root's ancestors (e.g. scanning a folder
    /// inside `~/Library/Caches` inherits "Application caches"). Disable to
    /// classify relative to the root only.
    pub inherit_ancestor_context: bool,
    /// Folder whose subfolders are measured last. macOS checks every folder
    /// opened inside another app's container (~/Library/Containers), one
    /// check at a time, which can take most of a scan for little data. The
    /// rest of the scan is published first; see [`scan_with_partial`].
    pub defer_children_of: Option<PathBuf>,
    /// Read the NTFS Master File Table instead of listing every folder, when
    /// DiskPilot runs with administrator rights on Windows. Falls back to the
    /// normal scan otherwise (no rights, not NTFS, another platform).
    pub fast: bool,
}

impl ScanOptions {
    pub fn new(id: impl Into<String>, root: impl Into<PathBuf>, home: impl Into<PathBuf>) -> Self {
        Self {
            id: id.into(),
            root: root.into(),
            home: home.into(),
            largest_files_limit: 500,
            locations_limit: 300,
            heavy_dirs_limit: 200,
            inherit_ancestor_context: true,
            defer_children_of: None,
            fast: false,
        }
    }

    /// Measure other apps' containers after everything else. Only macOS
    /// has app containers; elsewhere this changes nothing.
    #[must_use]
    pub fn deferring_app_containers(mut self) -> Self {
        if cfg!(target_os = "macos") {
            self.defer_children_of = Some(self.home.join("Library").join("Containers"));
        }
        self
    }
}

/// Aggregated statistics for one directory (recursive).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirStats {
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub largest_child_dir: u64,
    /// Bytes of files directly in this folder (excluding subfolders).
    pub direct_bytes: u64,
    /// False if the folder itself could not be listed.
    pub readable: bool,
}

pub type DirIndex = HashMap<PathBuf, DirStats>;

#[derive(Debug)]
pub struct ScanOutcome {
    pub summary: ScanSummary,
    pub index: DirIndex,
    /// Key and credential files found by name. Kept in memory only and
    /// never saved with the scan; see [`crate::keyfiles`]. `None` for a scan
    /// loaded from disk.
    pub key_files: Option<Vec<crate::keyfiles::Found>>,
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("Scan was cancelled")]
    Cancelled,
    #[error("Cannot scan {path}: {message}")]
    InvalidRoot { path: String, message: String },
    #[error("Failed to start scan workers: {0}")]
    ThreadPool(String),
}

pub fn now_ms() -> i64 {
    to_ms(SystemTime::now()).unwrap_or(0)
}

pub fn to_ms(t: SystemTime) -> Option<i64> {
    t.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
}

pub fn allocated_bytes(meta: &Metadata) -> u64 {
    crate::platform::allocated_bytes(meta)
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct FileCandidate {
    bytes: u64,
    path: PathBuf,
    logical: u64,
    modified: Option<i64>,
}

struct LocationCandidate {
    ctx: Context,
    bytes: u64,
    files: u64,
}

#[derive(Default, Clone, Copy)]
struct Agg {
    bytes: u64,
    files: u64,
    dirs: u64,
}

struct Deferred {
    path: PathBuf,
    id: u64,
    own_bytes: u64,
    empty: bool,
    ctx: Option<Context>,
}

/// Where folder listings come from.
enum Source {
    /// The file system, one folder at a time.
    Disk,
    /// A volume's file table read up front (Windows, NTFS, administrator).
    /// Folders are identified by record number, passed down as `id`.
    #[cfg_attr(not(windows), allow(dead_code))]
    Table(ntfs::Tree),
}

struct Shared<'a> {
    opts: &'a ScanOptions,
    /// Chosen once the scan starts; see [`fast_source`].
    source: std::sync::OnceLock<Source>,
    classifier: Classifier,
    root_dev: u64,
    cancel: &'a AtomicBool,
    files: AtomicU64,
    dirs: AtomicU64,
    bytes: AtomicU64,
    symlinks: AtomicU64,
    skipped_volumes: AtomicU64,
    errors: AtomicU64,
    error_samples: Mutex<Vec<ScanIssue>>,
    category_bytes: [AtomicU64; Category::COUNT],
    category_files: [AtomicU64; Category::COUNT],
    index: Mutex<DirIndex>,
    top_files: Mutex<BinaryHeap<Reverse<FileCandidate>>>,
    top_threshold: AtomicU64,
    /// Canonical home folder, for telling personal files apart.
    home: Option<PathBuf>,
    kind_bytes: [AtomicU64; FileKind::COUNT],
    kind_files: [AtomicU64; FileKind::COUNT],
    kind_top: [Mutex<BinaryHeap<Reverse<FileCandidate>>>; FileKind::COUNT],
    kind_threshold: [AtomicU64; FileKind::COUNT],
    seen_inodes: Mutex<HashSet<(u64, u64)>>,
    /// Folders where hard links are common and checked for (Windows, whose
    /// listings do not report link counts). See [`hard_links_likely`].
    link_areas: Vec<PathBuf>,
    locations: Mutex<Vec<LocationCandidate>>,
    current: Mutex<PathBuf>,
    /// Canonical folder whose subfolders are set aside, if any.
    defer_parent: Option<PathBuf>,
    deferred: Mutex<Vec<Deferred>>,
    deferred_parent_names: Mutex<Option<std::sync::Arc<HashSet<OsString>>>>,
    containers_total: AtomicU64,
    containers_done: AtomicU64,
    key_files: Mutex<Vec<crate::keyfiles::Found>>,
}

/// Probe that answers from directory listings the scanner already has.
struct ScanProbe<'a> {
    dir: &'a Path,
    own: &'a HashSet<OsString>,
    parent: Option<&'a Path>,
    parent_names: Option<&'a HashSet<OsString>>,
}

impl Probe for ScanProbe<'_> {
    fn has_child(&self, dir: &Path, name: &str) -> bool {
        if dir == self.dir {
            return self.own.contains(&OsString::from(name));
        }
        if let (Some(parent), Some(names)) = (self.parent, self.parent_names) {
            if dir == parent {
                return names.contains(&OsString::from(name));
            }
        }
        FsProbe.has_child(dir, name)
    }
}

impl Shared<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn record_error(&self, path: &Path, err: &std::io::Error) {
        self.errors.fetch_add(1, Ordering::Relaxed);
        let mut samples = self.error_samples.lock().unwrap_or_else(|e| e.into_inner());
        if samples.len() < MAX_ERROR_SAMPLES {
            samples.push(ScanIssue {
                path: path.display().to_string(),
                message: describe_io_error(err),
            });
        }
    }

    fn add_category(&self, cat: Category, bytes: u64, files: u64) {
        self.category_bytes[cat.index()].fetch_add(bytes, Ordering::Relaxed);
        self.category_files[cat.index()].fetch_add(files, Ordering::Relaxed);
    }

    fn consider_file(&self, candidate: FileCandidate) {
        let limit = self.opts.largest_files_limit;
        if limit == 0 || candidate.bytes < self.top_threshold.load(Ordering::Relaxed) {
            return;
        }
        let mut heap = self.top_files.lock().unwrap_or_else(|e| e.into_inner());
        heap.push(Reverse(candidate));
        if heap.len() > limit {
            heap.pop();
        }
        if heap.len() == limit {
            if let Some(Reverse(min)) = heap.peek() {
                self.top_threshold.store(min.bytes, Ordering::Relaxed);
            }
        }
    }

    fn consider_kind_file(&self, kind: FileKind, candidate: FileCandidate) {
        let i = kind.index();
        if candidate.bytes < MIN_LISTED_BYTES
            || candidate.bytes < self.kind_threshold[i].load(Ordering::Relaxed)
        {
            return;
        }
        let mut heap = self.kind_top[i].lock().unwrap_or_else(|e| e.into_inner());
        heap.push(Reverse(candidate));
        if heap.len() > LISTED_PER_KIND {
            heap.pop();
        }
        if heap.len() == LISTED_PER_KIND {
            if let Some(Reverse(min)) = heap.peek() {
                self.kind_threshold[i].store(min.bytes, Ordering::Relaxed);
            }
        }
    }

    /// Allocated size of a file, counting each hard-linked inode once.
    /// `links_likely`: the file is in a folder where hard links are common
    /// but the listing does not report link counts.
    fn file_bytes(&self, stat: &Stat, path: &Path, links_likely: bool) -> u64 {
        // Everything scanned is on the root's volume, so the inode alone
        // identifies a file.
        let key = if stat.nlink > 1 {
            Some(stat.ino)
        } else if links_likely {
            file_index(stat, path)
        } else {
            None
        };
        if let Some(key) = key {
            let mut seen = self.seen_inodes.lock().unwrap_or_else(|e| e.into_inner());
            if !seen.insert((self.root_dev, key)) {
                return 0;
            }
        }
        stat.alloc
    }

    fn list(&self, path: &Path, id: u64) -> std::io::Result<listing::Listing> {
        match self.source.get() {
            Some(Source::Table(tree)) => tree.list(id),
            _ => listing::list(path, self.root_dev),
        }
    }

    /// `id` identifies the folder in a file table; unused for disk listings.
    fn scan_dir(
        &self,
        path: &Path,
        id: u64,
        own_bytes: u64,
        known_empty: bool,
        inherited: Option<Context>,
        parent_names: Option<&HashSet<OsString>>,
    ) -> Agg {
        if self.cancelled() {
            return Agg::default();
        }
        self.dirs.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut cur) = self.current.try_lock() {
            cur.clear();
            cur.push(path);
        }

        self.bytes.fetch_add(own_bytes, Ordering::Relaxed);

        // A folder known to be empty is not opened: inside other apps'
        // containers each open waits on a privacy check (~4 ms), and most
        // folders there are empty.
        let listed = if known_empty {
            Ok(listing::Listing::default())
        } else {
            self.list(path, id)
        };
        let listing = match listed {
            Ok(l) => l,
            Err(err) => {
                self.record_error(path, &err);
                let cat = inherited
                    .as_ref()
                    .map_or(Category::Unknown, |c| c.rule.category);
                self.add_category(cat, own_bytes, 0);
                self.insert_index(
                    path,
                    DirStats {
                        bytes: own_bytes,
                        readable: false,
                        ..Default::default()
                    },
                );
                return Agg {
                    bytes: own_bytes,
                    files: 0,
                    dirs: 1,
                };
            }
        };

        for (p, err) in &listing.errors {
            self.record_error(p, err);
        }
        let entries = listing.entries;
        let names: HashSet<OsString> = entries.iter().map(|(n, _)| n.clone()).collect();

        let probe = ScanProbe {
            dir: path,
            own: &names,
            parent: path.parent(),
            parent_names,
        };
        let (ctx, newly_matched) = self.classifier.descend(path, inherited, &probe);

        let dir_category = ctx.as_ref().map_or(Category::Unknown, |c| c.rule.category);
        let mut local_bytes = [0u64; Category::COUNT];
        let mut local_files = [0u64; Category::COUNT];
        local_bytes[dir_category.index()] += own_bytes;
        // Build output, caches and tool data in a project are made by tools,
        // not put there by the person.
        let tool_made = matches!(
            dir_category,
            Category::Cache
                | Category::BuildArtifacts
                | Category::DeveloperTools
                | Category::DockerStorage
                | Category::ApplicationData
                | Category::SystemFiles
        );
        let personal = !tool_made
            && !in_project_build_output(path, ctx.as_ref())
            && self
                .home
                .as_deref()
                .is_some_and(|home| filekinds::personal_dir(path, home));
        let mut kind_bytes = [0u64; FileKind::COUNT];
        let mut kind_files = [0u64; FileKind::COUNT];
        // Keys are looked for by name in folders a person keeps things in.
        let keys_wanted = self
            .home
            .as_deref()
            .is_some_and(|home| crate::keyfiles::dir_wanted(path, home));
        let mut keys_here: Vec<crate::keyfiles::Found> = Vec::new();

        let mut agg = Agg {
            bytes: own_bytes,
            files: 0,
            dirs: 1,
        };
        let mut subdirs: Vec<(PathBuf, u64, u64, bool)> = Vec::new();
        // A file table reports exact link counts.
        let links_likely = cfg!(windows)
            && !matches!(self.source.get(), Some(Source::Table(_)))
            && hard_links_likely(path, &self.link_areas);

        for (name, stat) in entries {
            let child = path.join(&name);
            if stat.kind == Kind::Dir {
                if stat.other_volume {
                    self.skipped_volumes.fetch_add(1, Ordering::Relaxed);
                } else if self.defer_parent.as_deref() == Some(path) {
                    self.deferred
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(Deferred {
                            path: child,
                            id: stat.ino,
                            own_bytes: stat.alloc,
                            empty: stat.empty_dir,
                            ctx: ctx.clone(),
                        });
                } else {
                    subdirs.push((child, stat.ino, stat.alloc, stat.empty_dir));
                }
                continue;
            }
            let bytes = if stat.kind == Kind::Symlink {
                self.symlinks.fetch_add(1, Ordering::Relaxed);
                stat.alloc
            } else {
                self.file_bytes(&stat, &child, links_likely)
            };
            agg.bytes += bytes;
            agg.files += 1;
            self.files.fetch_add(1, Ordering::Relaxed);
            self.bytes.fetch_add(bytes, Ordering::Relaxed);

            let cat = self
                .classifier
                .resolve_file(&child, ctx.as_ref())
                .category();
            local_bytes[cat.index()] += bytes;
            local_files[cat.index()] += 1;

            if stat.kind == Kind::File && keys_wanted {
                if let Some(kind) = crate::keyfiles::classify(&name, path.file_name()) {
                    keys_here.push(crate::keyfiles::Found {
                        path: child.clone(),
                        kind,
                    });
                }
            }
            if stat.kind == Kind::File {
                let modified = stat.modified_ms;
                let kind = if personal {
                    child.file_name().and_then(FileKind::of)
                } else {
                    None
                };
                if let Some(kind) = kind {
                    kind_bytes[kind.index()] += bytes;
                    kind_files[kind.index()] += 1;
                    self.consider_kind_file(
                        kind,
                        FileCandidate {
                            bytes,
                            logical: stat.logical,
                            modified,
                            path: child.clone(),
                        },
                    );
                }
                self.consider_file(FileCandidate {
                    bytes,
                    logical: stat.logical,
                    modified,
                    path: child,
                });
            }
        }
        for kind in FileKind::ALL {
            let i = kind.index();
            if kind_files[i] > 0 {
                self.kind_bytes[i].fetch_add(kind_bytes[i], Ordering::Relaxed);
                self.kind_files[i].fetch_add(kind_files[i], Ordering::Relaxed);
            }
        }

        for cat in Category::ALL {
            let (b, f) = (local_bytes[cat.index()], local_files[cat.index()]);
            if b > 0 || f > 0 {
                self.add_category(cat, b, f);
            }
        }

        if self.defer_parent.as_deref() == Some(path) {
            let set_aside = self
                .deferred
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len();
            self.containers_total
                .store(set_aside as u64, Ordering::Relaxed);
            *self
                .deferred_parent_names
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(std::sync::Arc::new(names.clone()));
        }

        let direct_bytes = agg.bytes;
        if !keys_here.is_empty() {
            self.key_files
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .append(&mut keys_here);
        }
        let children: Vec<Agg> = subdirs
            .par_iter()
            .map(|(p, id, b, empty)| self.scan_dir(p, *id, *b, *empty, ctx.clone(), Some(&names)))
            .collect();

        let mut largest_child_dir = 0;
        for c in &children {
            agg.bytes += c.bytes;
            agg.files += c.files;
            agg.dirs += c.dirs;
            largest_child_dir = largest_child_dir.max(c.bytes);
        }

        self.insert_index(
            path,
            DirStats {
                bytes: agg.bytes,
                files: agg.files,
                dirs: agg.dirs,
                largest_child_dir,
                direct_bytes,
                readable: true,
            },
        );

        if newly_matched {
            if let Some(ctx) = ctx {
                self.locations
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(LocationCandidate {
                        ctx,
                        bytes: agg.bytes,
                        files: agg.files,
                    });
            }
        }
        agg
    }

    fn insert_index(&self, path: &Path, stats: DirStats) {
        self.index
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_path_buf(), stats);
    }

    fn progress(&self, started: Instant) -> ScanProgress {
        let current = self
            .current
            .lock()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        ScanProgress {
            scan_id: self.opts.id.clone(),
            files_scanned: self.files.load(Ordering::Relaxed),
            dirs_scanned: self.dirs.load(Ordering::Relaxed),
            bytes_scanned: self.bytes.load(Ordering::Relaxed),
            current_path: current,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            containers_total: self.containers_total.load(Ordering::Relaxed),
            containers_done: self.containers_done.load(Ordering::Relaxed),
        }
    }

    /// Add a set-aside folder's totals to every ancestor up to the root.
    fn add_to_ancestors(&self, child: &Path, agg: Agg, root: &Path) {
        let mut index = self.index.lock().unwrap_or_else(|e| e.into_inner());
        let mut child_bytes = agg.bytes;
        let mut cur = child;
        while let Some(parent) = cur.parent() {
            if !parent.starts_with(root) {
                break;
            }
            if let Some(s) = index.get_mut(parent) {
                s.bytes += agg.bytes;
                s.files += agg.files;
                s.dirs += agg.dirs;
                s.largest_child_dir = s.largest_child_dir.max(child_bytes);
                child_bytes = s.bytes;
            }
            if parent == root {
                break;
            }
            cur = parent;
        }
    }
}

/// Identity of a file that may have other names, for counting it once.
/// Windows listings carry the file id; only listings without one (FAT, some
/// network shares) open the file.
#[cfg(windows)]
fn file_index(stat: &Stat, path: &Path) -> Option<u64> {
    if stat.ino != 0 {
        return Some(stat.ino);
    }
    platform::identity_at(path)
        .filter(|id| id.links > 1)
        .map(|id| id.index)
}

/// Unix listings report link counts, so nothing more is needed.
#[cfg(not(windows))]
fn file_index(_stat: &Stat, _path: &Path) -> Option<u64> {
    None
}

/// Folders where Windows itself makes hard links: the Windows folder, where
/// WinSxS shares its files with System32 and others, and pnpm's global
/// store. Canonical, like the scanner's paths.
fn link_areas() -> Vec<PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut areas = Vec::new();
    if let Some(root) = std::env::var_os("SystemRoot") {
        areas.push(PathBuf::from(root));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        areas.push(Path::new(&local).join("pnpm").join("store"));
    }
    areas
        .into_iter()
        .filter_map(|p| crate::platform::canonicalize(&p).ok())
        .collect()
}

/// Whether files in `dir` often have several names. Windows listings do not
/// report link counts and opening every file to ask would slow every scan,
/// so only these folders are checked: `areas` (see [`link_areas`]) and pnpm
/// stores, which hard-link every package file into `node_modules/.pnpm`.
fn hard_links_likely(dir: &Path, areas: &[PathBuf]) -> bool {
    areas.iter().any(|a| dir.starts_with(a))
        || dir.components().any(|c| {
            let name = c.as_os_str();
            name.eq_ignore_ascii_case(".pnpm") || name.eq_ignore_ascii_case(".pnpm-store")
        })
}

/// Folder names that hold build output in a code project.
const BUILD_OUTPUT_NAMES: &[&str] = &["build", "dist", "out"];

/// Whether `dir` is inside a build-output folder of a git project. Projects
/// with a package.json already classify these as build output; this covers
/// the rest (static sites, C and Go projects, plain scripts) for Files by
/// type only, without suggesting them for cleanup.
fn in_project_build_output(dir: &Path, ctx: Option<&Context>) -> bool {
    let Some(ctx) = ctx.filter(|c| c.rule.id == "project.code") else {
        return false;
    };
    dir.strip_prefix(&ctx.path).is_ok_and(|rel| {
        rel.components().any(|c| {
            c.as_os_str()
                .to_str()
                .is_some_and(|n| BUILD_OUTPUT_NAMES.contains(&n))
        })
    })
}

/// Validate and canonicalize a scan root. The root itself may be reached
/// through a symlink (e.g. `/tmp`), but nothing inside it is followed.
pub fn resolve_root(root: &Path) -> Result<PathBuf, ScanError> {
    let invalid = |message: String| ScanError::InvalidRoot {
        path: root.display().to_string(),
        message,
    };
    let canonical =
        crate::platform::canonicalize(root).map_err(|e| invalid(describe_io_error(&e)))?;
    let meta = fs::metadata(&canonical).map_err(|e| invalid(describe_io_error(&e)))?;
    if !meta.is_dir() {
        return Err(invalid("Not a folder".to_string()));
    }
    Ok(canonical)
}

/// Run a full scan. Blocks until finished; call from a background thread.
pub fn scan(
    opts: &ScanOptions,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Result<ScanOutcome, ScanError> {
    scan_with_partial(opts, cancel, on_progress, &|_| {})
}

/// Like [`scan`], but when [`ScanOptions::defer_children_of`] set folders
/// aside, `on_partial` first receives the results without them. The final
/// outcome includes everything. Partial results are complete and exact for
/// every folder outside the set-aside ones; their ancestors grow later.
pub fn scan_with_partial(
    opts: &ScanOptions,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
    on_partial: &(dyn Fn(ScanOutcome) + Sync),
) -> Result<ScanOutcome, ScanError> {
    scan_from(opts, cancel, on_progress, on_partial, &|root| {
        fast_source(opts, root, cancel)
    })
}

/// The file table of the root's volume, when [`ScanOptions::fast`] asks for
/// it and it can be read. `None` means the normal scan.
#[cfg_attr(not(windows), allow(unused_variables))]
fn fast_source(opts: &ScanOptions, root: &Path, cancel: &AtomicBool) -> Option<(Source, u64)> {
    #[cfg(windows)]
    if opts.fast && platform::is_elevated() {
        return mft::load(root, cancel)
            .ok()
            .map(|(tree, id)| (Source::Table(tree), id));
    }
    None
}

/// Run a scan with listings from `source` (called once, on the scan's
/// threads, with the canonical root).
fn scan_from(
    opts: &ScanOptions,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
    on_partial: &(dyn Fn(ScanOutcome) + Sync),
    source: &(dyn Fn(&Path) -> Option<(Source, u64)> + Sync),
) -> Result<ScanOutcome, ScanError> {
    let started_at_ms = now_ms();
    let started = Instant::now();
    let root = resolve_root(&opts.root)?;
    let root_meta = fs::symlink_metadata(&root).map_err(|e| ScanError::InvalidRoot {
        path: root.display().to_string(),
        message: describe_io_error(&e),
    })?;

    let mut classifier = Classifier::new(&opts.home);
    if !opts.inherit_ancestor_context {
        classifier = classifier.with_floor(&root);
    }
    let inherited = root
        .parent()
        .and_then(|p| classifier.context_at(p, &FsProbe));

    let shared = Shared {
        opts,
        source: std::sync::OnceLock::new(),
        classifier,
        root_dev: crate::platform::device(&root_meta),
        cancel,
        files: AtomicU64::new(0),
        dirs: AtomicU64::new(0),
        bytes: AtomicU64::new(0),
        symlinks: AtomicU64::new(0),
        skipped_volumes: AtomicU64::new(0),
        errors: AtomicU64::new(0),
        error_samples: Mutex::new(Vec::new()),
        category_bytes: std::array::from_fn(|_| AtomicU64::new(0)),
        category_files: std::array::from_fn(|_| AtomicU64::new(0)),
        index: Mutex::new(HashMap::new()),
        top_files: Mutex::new(BinaryHeap::new()),
        top_threshold: AtomicU64::new(0),
        home: crate::platform::canonicalize(&opts.home).ok(),
        kind_bytes: std::array::from_fn(|_| AtomicU64::new(0)),
        kind_files: std::array::from_fn(|_| AtomicU64::new(0)),
        kind_top: std::array::from_fn(|_| Mutex::new(BinaryHeap::new())),
        kind_threshold: std::array::from_fn(|_| AtomicU64::new(0)),
        seen_inodes: Mutex::new(HashSet::new()),
        link_areas: link_areas(),
        locations: Mutex::new(Vec::new()),
        current: Mutex::new(root.clone()),
        // Deferring only makes sense when the scan reaches the folder from
        // above; a scan rooted inside it measures everything at once.
        defer_parent: opts
            .defer_children_of
            .as_deref()
            .and_then(|d| crate::platform::canonicalize(d).ok())
            .filter(|d| d.starts_with(&root) && *d != root),
        deferred: Mutex::new(Vec::new()),
        deferred_parent_names: Mutex::new(None),
        containers_total: AtomicU64::new(0),
        containers_done: AtomicU64::new(0),
        key_files: Mutex::new(Vec::new()),
    };

    // Workers spend most of their time waiting on the filesystem rather than
    // the CPU, so twice as many as cores keeps the disk busy. Measured on an
    // 8-core Mac: 9.1s with 8 workers, 6.9s with 16, no gain beyond.
    let workers = std::thread::available_parallelism().map_or(8, |n| n.get() * 2);
    // Deep trees (nested node_modules) need generous stacks for recursion.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .stack_size(16 * 1024 * 1024)
        .thread_name(|i| format!("diskpilot-scan-{i}"))
        .build()
        .map_err(|e| ScanError::ThreadPool(e.to_string()))?;

    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                std::thread::sleep(PROGRESS_INTERVAL);
                if !done.load(Ordering::Relaxed) {
                    on_progress(shared.progress(started));
                }
            }
        });
        pool.install(|| {
            let (source, root_id) = source(&root).unwrap_or((Source::Disk, 0));
            let _ = shared.source.set(source);
            shared.scan_dir(
                &root,
                root_id,
                allocated_bytes(&root_meta),
                false,
                inherited,
                None,
            )
        });

        let deferred =
            std::mem::take(&mut *shared.deferred.lock().unwrap_or_else(|e| e.into_inner()));
        if !deferred.is_empty() && !shared.cancelled() {
            let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            on_partial(build_outcome(
                &shared,
                root.clone(),
                started_at_ms,
                now_ms(),
                elapsed,
            ));
            let names = shared
                .deferred_parent_names
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            pool.install(|| {
                deferred.into_par_iter().for_each(|d| {
                    let agg = shared.scan_dir(
                        &d.path,
                        d.id,
                        d.own_bytes,
                        d.empty,
                        d.ctx,
                        names.as_deref(),
                    );
                    if !shared.cancelled() {
                        shared.add_to_ancestors(&d.path, agg, &root);
                    }
                    shared.containers_done.fetch_add(1, Ordering::Relaxed);
                });
            });
        }
        done.store(true, Ordering::Relaxed);
    });

    if shared.cancelled() {
        return Err(ScanError::Cancelled);
    }
    on_progress(shared.progress(started));

    let finished_at_ms = now_ms();
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(build_outcome(
        &shared,
        root,
        started_at_ms,
        finished_at_ms,
        duration_ms,
    ))
}

fn build_outcome(
    shared: &Shared<'_>,
    root: PathBuf,
    started_at_ms: i64,
    finished_at_ms: i64,
    duration_ms: u64,
) -> ScanOutcome {
    let opts = shared.opts;
    // Listed files share folders; evaluate each folder's rules once.
    let classifier = std::cell::RefCell::new(CachedClassifier::new(&shared.classifier, &FsProbe));

    let mut categories: Vec<CategoryTotal> = Category::ALL
        .iter()
        .map(|&category| CategoryTotal {
            category,
            bytes: shared.category_bytes[category.index()].load(Ordering::Relaxed),
            file_count: shared.category_files[category.index()].load(Ordering::Relaxed),
        })
        .filter(|c| c.bytes > 0)
        .collect();
    categories.sort_by_key(|c| Reverse(c.bytes));

    let files: Vec<FileCandidate> = shared
        .top_files
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|Reverse(c)| FileCandidate {
            bytes: c.bytes,
            path: c.path.clone(),
            logical: c.logical,
            modified: c.modified,
        })
        .collect();
    let entries = |mut files: Vec<FileCandidate>| -> Vec<FileEntry> {
        // Path breaks ties so equal sizes always list in the same order.
        files.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
        files
            .into_iter()
            .map(|c| FileEntry {
                name: c
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                classification: classifier.borrow_mut().classify_path(&c.path, false),
                path: c.path.display().to_string(),
                bytes: c.bytes,
                logical_bytes: c.logical,
                modified_ms: c.modified,
            })
            .collect()
    };
    let largest_files = entries(files);
    let mut file_kinds: Vec<FileKindGroup> = FileKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let i = kind.index();
            let file_count = shared.kind_files[i].load(Ordering::Relaxed);
            (file_count > 0).then(|| {
                // Copied, not taken: a partial summary is built mid-scan.
                let top: Vec<FileCandidate> = shared.kind_top[i]
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .map(|Reverse(c)| FileCandidate {
                        bytes: c.bytes,
                        path: c.path.clone(),
                        logical: c.logical,
                        modified: c.modified,
                    })
                    .collect();
                FileKindGroup {
                    kind,
                    bytes: shared.kind_bytes[i].load(Ordering::Relaxed),
                    file_count,
                    files: entries(top),
                }
            })
        })
        .collect();
    file_kinds.sort_by_key(|g| Reverse(g.bytes));

    let index = shared
        .index
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    // Sizes come from the index, which already includes set-aside folders
    // merged into their ancestors.
    let mut locations: Vec<(Context, u64, u64)> = shared
        .locations
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|l| {
            let (bytes, files) = index
                .get(l.ctx.path.as_ref())
                .map_or((l.bytes, l.files), |s| (s.bytes, s.files));
            (l.ctx.clone(), bytes, files)
        })
        .collect();
    locations.sort_by(|(a, ab, _), (b, bb, _)| bb.cmp(ab).then_with(|| a.path.cmp(&b.path)));
    locations.truncate(opts.locations_limit);
    let detected_locations = locations
        .into_iter()
        .map(|(ctx, bytes, files)| DetectedLocation {
            path: ctx.path.display().to_string(),
            bytes,
            file_count: files,
            container: ctx.rule.kind == RuleKind::Container,
            classification: Resolved::Dir(ctx).to_classification(),
        })
        .collect();

    let heavy_directories = heavy_directories(&index, &root, opts.heavy_dirs_limit)
        .into_iter()
        .map(|(path, stats)| DirectorySize {
            classification: classifier.borrow_mut().classify_path(&path, true),
            path: path.display().to_string(),
            bytes: stats.bytes,
            file_count: stats.files,
        })
        .collect();

    let error_samples = shared
        .error_samples
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let total_bytes = index.get(&root).map_or(0, |s| s.bytes);

    let summary = ScanSummary {
        id: opts.id.clone(),
        root: root.display().to_string(),
        started_at_ms,
        finished_at_ms,
        duration_ms,
        total_bytes,
        file_count: shared.files.load(Ordering::Relaxed),
        dir_count: shared.dirs.load(Ordering::Relaxed),
        symlink_count: shared.symlinks.load(Ordering::Relaxed),
        skipped_volumes: shared.skipped_volumes.load(Ordering::Relaxed),
        error_count: shared.errors.load(Ordering::Relaxed),
        error_samples,
        categories,
        largest_files,
        detected_locations,
        heavy_directories,
        file_kinds,
    };
    // Copied, not taken: the partial results are built first, and the final
    // results replace them, so both need every key file found.
    let key_files = shared
        .key_files
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    ScanOutcome {
        summary,
        index,
        key_files: Some(key_files),
    }
}

/// Folders that hold most of their data directly (in their own files rather
/// than in subfolders). These are where storage physically accumulates, as
/// opposed to the chain of ancestors above them.
pub fn heavy_directories(index: &DirIndex, root: &Path, limit: usize) -> Vec<(PathBuf, DirStats)> {
    // Most folders qualify, so rank borrowed entries and copy only the top.
    let mut heavy: Vec<(&PathBuf, &DirStats)> = index
        .iter()
        .filter(|(path, s)| {
            path.as_path() != root && s.bytes > 0 && s.direct_bytes.saturating_mul(2) >= s.bytes
        })
        .collect();
    let order = |(a, x): &(&PathBuf, &DirStats), (b, y): &(&PathBuf, &DirStats)| {
        y.bytes.cmp(&x.bytes).then_with(|| a.cmp(b))
    };
    if heavy.len() > limit && limit > 0 {
        heavy.select_nth_unstable_by(limit - 1, order);
    }
    heavy.truncate(limit);
    heavy.sort_by(order);
    heavy.into_iter().map(|(p, s)| (p.clone(), *s)).collect()
}

/// Allocated size of one file or folder tree, measured on demand. Same rules
/// as the scanner: no symlinks followed, one volume, hard links once.
/// Unreadable entries are skipped.
pub fn measure(path: &Path) -> u64 {
    measure_until(path, None).unwrap_or(0)
}

/// Like [`measure`], but gives up at `deadline` and returns `None`, for
/// callers that would rather show an older figure than keep someone waiting.
pub fn measure_until(path: &Path, deadline: Option<std::time::Instant>) -> Option<u64> {
    let Ok(root_meta) = fs::symlink_metadata(path) else {
        return Some(0);
    };
    if !root_meta.is_dir() {
        return Some(allocated_bytes(&root_meta));
    }
    let dev = platform::device(&root_meta);
    let mut seen = HashSet::new();
    let mut total = allocated_bytes(&root_meta);
    let mut stack = vec![path.to_path_buf()];
    let mut entries_seen: u32 = 0;
    let late = || deadline.is_some_and(|d| std::time::Instant::now() >= d);
    while let Some(dir) = stack.pop() {
        if late() {
            return None;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            // Some folders hold hundreds of thousands of files.
            entries_seen = entries_seen.wrapping_add(1);
            if entries_seen % 1024 == 0 && late() {
                return None;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let ft = meta.file_type();
            if ft.is_dir() {
                if platform::device(&meta) == dev {
                    total += allocated_bytes(&meta);
                    stack.push(entry.path());
                }
            } else if platform::link_count(&meta) <= 1
                || platform::identity(&meta).is_none_or(|id| seen.insert((id.volume, id.index)))
            {
                total += allocated_bytes(&meta);
            }
        }
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_links_are_checked_where_they_are_common() {
        let areas = [PathBuf::from("/win/Windows")];
        let likely = |p: &str| hard_links_likely(Path::new(p), &areas);
        assert!(likely("/win/Windows/WinSxS/amd64_x"));
        assert!(likely("/win/Windows"));
        assert!(likely(
            "/code/app/node_modules/.pnpm/react@19/node_modules/react"
        ));
        assert!(likely("/code/.pnpm-store/v3/files/00"));
        assert!(likely("/code/app/node_modules/.PNPM/x"));
        assert!(!likely("/win/WindowsApps"));
        assert!(!likely("/code/app/node_modules/react"));
        assert!(!likely("/code/app/.pnpm-debug"));
    }
}

#[cfg(test)]
mod table_tests {
    use super::ntfs::tests::{tree, RecordBuilder as R, JAN_2020};
    use super::*;

    /// A scan fed by a file table: hard links once, junctions not
    /// descended, DOS names ignored, sizes from the records.
    #[test]
    fn scan_from_a_file_table() {
        let dir = tempfile::tempdir().unwrap();
        let runs = [0x21, 0x01, 0x00, 0x10, 0x00];
        let table = tree(&[
            (5, R::dir().std_info(0x10, JAN_2020).name(5, 3, ".").build()),
            (
                16,
                R::dir()
                    .std_info(0x10, JAN_2020)
                    .name(5, 1, "docs")
                    .name(5, 2, "DOCS~1")
                    .build(),
            ),
            (
                17,
                R::file()
                    .std_info(0x20, JAN_2020)
                    .name(16, 1, "a.bin")
                    .name(5, 1, "a-link.bin")
                    .data(0, 1 << 20, 1_000_000, &runs)
                    .build(),
            ),
            (
                18,
                R::file()
                    .std_info(0x20, JAN_2020)
                    .name(16, 1, "b.txt")
                    .resident_data(100)
                    .build(),
            ),
            (
                19,
                R::dir()
                    .std_info(0x410, JAN_2020)
                    .name(5, 1, "junction")
                    .reparse(0xA000_0003)
                    .build(),
            ),
            (
                20,
                R::file()
                    .std_info(0x20, JAN_2020)
                    .name(19, 1, "behind-the-junction.bin")
                    .data(0, 1 << 30, 1 << 30, &runs)
                    .build(),
            ),
        ]);
        let mut opts = ScanOptions::new("t", dir.path(), dir.path());
        opts.inherit_ancestor_context = false;
        let table = Mutex::new(Some(table));
        let o = scan_from(&opts, &AtomicBool::new(false), &|_| {}, &|_| {}, &|_| {
            table
                .lock()
                .unwrap()
                .take()
                .map(|t| (Source::Table(t), ntfs::ROOT_RECORD))
        })
        .unwrap();
        let s = &o.summary;
        // a.bin, a-link.bin, b.txt and the junction (counted as a link).
        assert_eq!(s.file_count, 4);
        assert_eq!(s.symlink_count, 1);
        assert_eq!(s.dir_count, 2);
        assert_eq!(s.total_bytes, (1 << 20) + 104);
        assert_eq!(s.largest_files[0].bytes, 1 << 20);
        assert_eq!(s.largest_files[0].logical_bytes, 1_000_000);
        let root = PathBuf::from(&s.root);
        assert!(o.index.contains_key(&root.join("docs")));
        assert!(!o.index.contains_key(&root.join("junction")));
        let cat_sum: u64 = s.categories.iter().map(|c| c.bytes).sum();
        assert_eq!(cat_sum, s.total_bytes);
    }
}
