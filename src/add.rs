//! Adding files to the index, like `git add`.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::IoResultExt;
use crate::repository::GIT_DIR;
use crate::workspace::{list_path, store_file};
use crate::{Database, Error, Index, IndexEntry, Lockfile, Result, Stat};

/// Adds `paths` to the index of the repository in `git_dir`. `root` is
/// the working folder and `paths` are relative to it. Folder adds every
/// file inside it and empty path adds the whole working folder.
///
/// Like Git since 2.0 files in the index that are gone from the working
/// folder are removed from the index if they are at or inside one of
/// `paths`.
///
/// # Errors
///
/// Returns [`Error::PathspecNotMatched`] if a path is neither in the
/// working folder nor in the index [`Error::LockHeld`] if someone else is
/// changing the index and the errors of reading files and the index.
pub fn add(root: &Path, git_dir: &Path, database: &Database, paths: &[PathBuf]) -> Result<()> {
    let index_path = git_dir.join("index");
    // Lock first then read
    let lock = Lockfile::acquire(&index_path)?;
    let mut index = Index::read(&index_path, database.hasher())?;

    for path in paths {
        // anything inside `.git` is skipped
        if path.starts_with(GIT_DIR) {
            continue;
        }

        let files = match list_path(root, path)? {
            // 1. Path is on disk: add what is there
            Some(files) => files,
            // 2. Not on a disk but the index has it: it was deleted
            None if !index.paths_under(path).is_empty() => Vec::new(),
            // 3. Not on disk and not in the index: wrong path
            None => return Err(Error::PathspecNotMatched { path: path.clone() }),
        };

        let mut on_disk = HashSet::new();
        for (file, _) in &files {
            on_disk.insert(file.clone());
        }
        // remove files that are not in the disk but in the index
        for indexed in index.paths_under(path) {
            if !on_disk.contains(&indexed) {
                index.remove(&indexed);
            }
        }

        // add files
        for (file, mode) in files {
            let full_path = root.join(&file);

            // 1. take stat
            let metadata = fs::symlink_metadata(&full_path).context("read", &full_path)?;
            // 2. read content and store it as blob
            let id = store_file(root, &file, mode, database)?;
            // 3. put entry to index
            index.add(IndexEntry {
                path: file,
                mode,
                id,
                stat: Stat::from_metadata(&metadata),
            });
        }
    }

    index.write(lock, database.hasher())
}

/// Turns a path as the user typed it into a path relative to the working
/// folder `root`. `cwd` is the folder the user is in.
///
/// `.` and `..` are resolved by their names, without following links, like
/// in Git. `.` in `root` itself becomes the empty path.
///
/// # Errors
///
/// Returns [`Error::OutsideRepository`] if the path is not inside `root`.
pub fn repo_path(root: &Path, cwd: &Path, path: &Path) -> Result<PathBuf> {
    let full_path = cwd.join(path);

    let mut clean = PathBuf::new();
    for part in full_path.components() {
        match part {
            // `.`, do nothing
            Component::CurDir => {}
            // `..`, one folder up
            Component::ParentDir => {
                clean.pop();
            }
            // everything else
            other => clean.push(other),
        }
    }

    match clean.strip_prefix(root) {
        Ok(relative) => Ok(relative.to_path_buf()),
        Err(_) => Err(Error::OutsideRepository {
            path: path.to_path_buf(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_become_relative_to_the_root() {
        let root = Path::new("/work/repo");
        let sub = Path::new("/work/repo/src");

        assert_eq!(
            repo_path(root, root, Path::new(".")).unwrap(),
            Path::new("")
        );
        assert_eq!(
            repo_path(root, root, Path::new("a.txt")).unwrap(),
            Path::new("a.txt")
        );
        assert_eq!(
            repo_path(root, sub, Path::new("main.rs")).unwrap(),
            Path::new("src/main.rs")
        );
        assert_eq!(
            repo_path(root, sub, Path::new("../a.txt")).unwrap(),
            Path::new("a.txt")
        );
        assert_eq!(
            repo_path(root, sub, Path::new("..")).unwrap(),
            Path::new("")
        );
        assert_eq!(
            repo_path(root, sub, Path::new("/work/repo/b.txt")).unwrap(),
            Path::new("b.txt")
        );
    }

    #[test]
    fn paths_outside_the_root_are_refused() {
        let root = Path::new("/work/repo");

        for path in ["..", "../other/a.txt", "/etc/passwd"] {
            let result = repo_path(root, root, Path::new(path));
            assert!(
                matches!(result, Err(Error::OutsideRepository { .. })),
                "{path}"
            );
        }
    }
}
