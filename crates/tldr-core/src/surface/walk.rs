//! The one folder walk every per-language surface walk shares.
//!
//! surface-link-loops-v1 (TRDD-B0SBXCDE): the walks used `path.is_dir()`, which
//! follows a link, so a folder holding a link to itself (`ln -s . again`) or to
//! a parent was entered again at every level and each file was listed many times
//! (64 entries in place of 2 for one Ruby file). The folder rule is the one of
//! `tldr diff` (`walk_tree_folder` in `tldr-cli`): every folder is read once, and
//! a link to a folder is followed only when that folder lies outside the walked
//! folder, is not above it, and has not been read yet. A linked sibling package
//! keeps its API; a link to the folder itself, to a folder above it, to one
//! inside it (read in place anyway), or to one already read adds nothing.
//!
//! Cost: a real folder inside the walked one can be reached a second time only
//! through a followed link, so only a followed link and the folders under it are
//! canonicalized; a tree without links costs no more than before.
//!
//! [`collect_files`] is the walk. A language gives it two things: which
//! sub-folders to enter and which files to keep. The per-folder part of a walk
//! that cannot be flat (C++ prunes its headers at every level) uses
//! [`LinkGuard`] and [`sorted_entries`] itself, so the rule stays in this file.
//! One walk over several roots (Swift library targets) shares one guard, so a
//! folder two roots link to is read once.

use std::collections::HashSet;
use std::fs::DirEntry;
use std::path::{Path, PathBuf};

/// The canonical form of a folder, or the path itself when it cannot be resolved.
fn canonical_dir(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The folders one walk has read, and the roots it is walking.
pub(super) struct LinkGuard {
    /// Canonical roots of the walk. A link into one of them is read in place.
    roots: Vec<PathBuf>,
    /// Canonical folders read through a followed link, plus every root and the
    /// folders above them.
    visited: HashSet<PathBuf>,
}

impl LinkGuard {
    /// A guard that has read nothing and walks no folder yet; call `register`.
    pub(super) fn empty() -> Self {
        LinkGuard {
            roots: Vec::new(),
            visited: HashSet::new(),
        }
    }

    /// A guard for a walk of `root`.
    pub(super) fn new(root: &Path) -> Self {
        let mut guard = Self::empty();
        guard.register(root);
        guard
    }

    /// Add a root of the walk. All roots of one walk are registered before the
    /// first is walked, so a link from one root to another reads the second once.
    pub(super) fn register(&mut self, root: &Path) {
        let root = canonical_dir(root);
        self.visited.extend(root.ancestors().map(Path::to_path_buf));
        if !self.roots.contains(&root) {
            self.roots.push(root);
        }
    }

    /// Whether the walk may look at `entry`. `linked` says the walk is inside a
    /// followed link. `false` for a folder under a followed link that was already
    /// read, and for a link to a folder that lies inside a root (it is read in
    /// place), is above or is a root, or was already read. Everything else (a
    /// file, a link to a file, a link to nothing, a real folder outside any
    /// followed link) is as before.
    pub(super) fn allows(&self, entry: &DirEntry, linked: bool) -> bool {
        let Ok(file_type) = entry.file_type() else {
            return true;
        };
        let path = entry.path();
        if file_type.is_symlink() {
            if !path.is_dir() {
                return true;
            }
            let canonical = canonical_dir(&path);
            return !self.visited.contains(&canonical)
                && !self.roots.iter().any(|root| canonical.starts_with(root));
        }
        !(linked && file_type.is_dir()) || !self.visited.contains(&canonical_dir(&path))
    }

    /// Record that the walk goes into the folder `entry`, and say whether the
    /// folder is under a followed link (it is when `linked` or `entry` is one).
    pub(super) fn descend(&mut self, entry: &DirEntry, linked: bool) -> bool {
        let linked = linked
            || entry
                .file_type()
                .is_ok_and(|file_type| file_type.is_symlink());
        if linked {
            self.visited.insert(canonical_dir(&entry.path()));
        }
        linked
    }
}

/// The entries of `dir` in name order, or `None` once the reason it could not be
/// opened is recorded (`walker::read_dir_or_record`: an unreadable folder is
/// named, a folder that is gone is not). The order makes the folder a shared
/// target is reached through the same on every run.
pub(super) fn sorted_entries(dir: &Path) -> Option<Vec<DirEntry>> {
    let mut entries: Vec<DirEntry> = crate::walker::read_dir_or_record(dir)?.flatten().collect();
    entries.sort_by_key(DirEntry::file_name);
    Some(entries)
}

/// The files under `dir`, sorted. `enter` says whether to walk into a sub-folder
/// and gives the context for what is inside it (a language that needs none uses
/// [`collect_files_flat`]); `keep` says whether a path that is not a folder
/// belongs to the answer.
pub(super) fn collect_files<C: Copy>(
    dir: &Path,
    ctx: C,
    enter: &dyn Fn(&Path, C) -> Option<C>,
    keep: &dyn Fn(&Path, C) -> bool,
) -> Vec<PathBuf> {
    collect_files_in_roots(&[dir.to_path_buf()], ctx, enter, keep)
}

/// [`collect_files`] over several roots with one guard: a folder that more than
/// one root links to is read once.
pub(super) fn collect_files_in_roots<C: Copy>(
    roots: &[PathBuf],
    ctx: C,
    enter: &dyn Fn(&Path, C) -> Option<C>,
    keep: &dyn Fn(&Path, C) -> bool,
) -> Vec<PathBuf> {
    let mut guard = LinkGuard::empty();
    let mut files = Vec::new();
    // Every root counts as read before the first is walked: a link from one root
    // to another must not read the second twice, once through the link and once
    // as a root of its own.
    for root in roots {
        guard.register(root);
    }
    for root in roots {
        collect_into(root, ctx, false, enter, keep, &mut guard, &mut files);
    }
    files.sort();
    files
}

fn collect_into<C: Copy>(
    dir: &Path,
    ctx: C,
    linked: bool,
    enter: &dyn Fn(&Path, C) -> Option<C>,
    keep: &dyn Fn(&Path, C) -> bool,
    guard: &mut LinkGuard,
    files: &mut Vec<PathBuf>,
) {
    let Some(entries) = sorted_entries(dir) else {
        return;
    };
    for entry in entries {
        if !guard.allows(&entry, linked) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if let Some(child_ctx) = enter(&path, ctx) {
                let child_linked = guard.descend(&entry, linked);
                collect_into(&path, child_ctx, child_linked, enter, keep, guard, files);
            }
        } else if keep(&path, ctx) {
            files.push(path);
        }
    }
}

/// [`collect_files`] for a language whose rule does not change with the folder.
pub(super) fn collect_files_flat(
    dir: &Path,
    enter: &dyn Fn(&Path) -> bool,
    keep: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    collect_files_flat_in_roots(&[dir.to_path_buf()], enter, keep)
}

/// [`collect_files_in_roots`] for a language whose rule does not change with the folder.
pub(super) fn collect_files_flat_in_roots(
    roots: &[PathBuf],
    enter: &dyn Fn(&Path) -> bool,
    keep: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    collect_files_in_roots(
        roots,
        (),
        &|path, ()| enter(path).then_some(()),
        &|path, ()| keep(path),
    )
}
