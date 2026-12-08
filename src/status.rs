//! Comparing `HEAD`, the index and the working folder like `git status`.
//!
//! - files in `HEAD` and index, compared: what the next commit would change
//! - files in the index and folder: changed or deleted but not added yet
//! - files in the folder that are not in the index: untracked

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::workspace::{file_mode, list_files, read_blob};
use crate::{Database, Error, Head, Index, IndexEntry, Mode, ObjectId, Refs, Result, Stat};

/// How a file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// new
    Added,
    /// content or mode changed
    Modified,
    /// gone
    Deleted,
}

/// One file that changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatus {
    /// Path from the top of the working folder
    pub path: PathBuf,
    /// Change from `HEAD` to the index, if any
    pub staged: Option<Change>,
    /// Change from the index to the working folder, if any
    pub unstaged: Option<Change>,
}

/// Result of comparing `HEAD`, the index and the working folder.
#[derive(Debug)]
pub struct Status {
    /// What `HEAD` points to
    pub head: Head,
    /// Commit `HEAD` is on. `None` before the first commit.
    pub head_commit: Option<ObjectId>,
    /// Files that changed sorted by path
    pub files: Vec<FileStatus>,
    /// Files and folders the index does not have sorted. A folder ends
    /// with `/` and is listed instead of its files when none of them is in
    /// the index.
    pub untracked: Vec<Vec<u8>>,
}

impl Status {
    /// Whether there is nothing to commit and nothing untracked.
    pub fn is_clean(&self) -> bool {
        self.files.is_empty() && self.untracked.is_empty()
    }

    /// Status in Git `--porcelain` format: `XY path` per file where
    /// `X` is the staged change and `Y` the unstaged one, then `?? path`
    /// per untracked file or folder.
    pub fn porcelain(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for file in &self.files {
            out.push(letter(file.staged));
            out.push(letter(file.unstaged));
            out.push(b' ');
            out.extend_from_slice(file.path.as_os_str().as_bytes());
            out.push(b'\n');
        }

        for path in &self.untracked {
            out.extend_from_slice(b"?? ");
            out.extend_from_slice(path);
            out.push(b'\n');
        }
        out
    }
}

/// The letter Git uses for a change in `--porcelain`.
fn letter(change: Option<Change>) -> u8 {
    match change {
        None => b' ',
        Some(Change::Added) => b'A',
        Some(Change::Modified) => b'M',
        Some(Change::Deleted) => b'D',
    }
}

/// Compares `HEAD`, the index and the working folder `root` of the
/// repository in `git_dir`.
///
/// It only reads: the index is never written.
///
/// # Errors
///
/// Returns the errors of reading the refs, the index, objects and files.
pub fn status(root: &Path, git_dir: &Path, database: &Database) -> Result<Status> {
    let refs = Refs::new(git_dir)?;
    let head = refs.read_head()?;
    let head_commit = refs.read_ref(head.ref_name())?;
    let index_path = git_dir.join("index");
    let index = Index::read(&index_path, database.hasher())?;

    // Files of the `HEAD` commit: path -> (mode, id)
    let head_files = commit_files(database, head_commit)?;

    // Changes by path. The key is the path bytes they are sorted
    let mut changes = BTreeMap::new();

    // 1. `HEAD` against the index
    let mut in_index = HashSet::new();
    for entry in index.entries() {
        in_index.insert(entry.path.clone());

        // is the index file in head?
        match head_files.get(&entry.path) {
            // NOT in HEAD: a new file
            None => record(&mut changes, &entry.path, Some(Change::Added), None),
            // in HEAD: but its content (id) or mode changed
            Some(&(mode, id)) if mode != entry.mode || id != entry.id => {
                record(&mut changes, &entry.path, Some(Change::Modified), None);
            }
            // the same in HEAD and index: nothing staged
            Some(_) => {}
        }
    }

    for path in head_files.keys() {
        // in HEAD but not in index: deleted
        if !in_index.contains(path) {
            record(&mut changes, path, Some(Change::Deleted), None);
        }
    }

    // 2. The index against the working folder.

    // when the index file was last written (needed for racy git)
    let index_mtime = index_mtime(&index_path);

    for entry in index.entries() {
        // index differs from folder: modified or deleted (not staged)
        if let Some(change) = compare_with_folder(root, entry, index_mtime, database)? {
            record(&mut changes, &entry.path, None, Some(change));
        }
    }

    // 3. Untracked files.
    let untracked = untracked(root, &in_index)?;

    Ok(Status {
        head,
        head_commit,
        files: changes.into_values().collect(),
        untracked,
    })
}

/// Notes a change of `path` in `changes`: staged, unstaged, or both.
fn record(
    changes: &mut BTreeMap<Vec<u8>, FileStatus>,
    path: &Path,
    staged: Option<Change>,
    unstaged: Option<Change>,
) {
    let file = changes
        .entry(path.as_os_str().as_bytes().to_vec())
        .or_insert(FileStatus {
            path: path.to_path_buf(),
            staged: None,
            unstaged: None,
        });
    if staged.is_some() {
        file.staged = staged;
    }
    if unstaged.is_some() {
        file.unstaged = unstaged;
    }
}

/// The files of the commit `commit`: path -> (mode, id). Empty for
/// `None` before the first commit.
pub(crate) fn commit_files(
    database: &Database,
    commit: Option<ObjectId>,
) -> Result<HashMap<PathBuf, (Mode, ObjectId)>> {
    let mut files = HashMap::new();
    if let Some(id) = commit {
        let commit = database.load_commit(id)?;
        add_tree_files(database, commit.tree, Path::new(""), &mut files)?;
    }
    Ok(files)
}

/// Adds every file of the tree `id` to `files` with its path under
/// `prefix`. Subfolders are read too.
fn add_tree_files(
    database: &Database,
    id: ObjectId,
    prefix: &Path,
    files: &mut HashMap<PathBuf, (Mode, ObjectId)>,
) -> Result<()> {
    for entry in database.load_tree(id)?.entries() {
        let path = prefix.join(&entry.name);
        if entry.mode == Mode::Directory {
            add_tree_files(database, entry.id, &path, files)?;
        } else {
            files.insert(path, (entry.mode, entry.id));
        }
    }
    Ok(())
}

/// How the file of `entry` in the working folder differs from the index.
pub(crate) fn compare_with_folder(
    root: &Path,
    entry: &IndexEntry,
    index_mtime: Option<(u32, u32)>,
    database: &Database,
) -> Result<Option<Change>> {
    let full_path = root.join(&entry.path);
    let metadata = match fs::symlink_metadata(&full_path) {
        Ok(metadata) => metadata,
        // Gone or folder above it became a file
        Err(err)
            if err.kind() == io::ErrorKind::NotFound
                || err.kind() == io::ErrorKind::NotADirectory =>
        {
            return Ok(Some(Change::Deleted));
        }
        Err(source) => {
            return Err(Error::Fs {
                action: "read",
                path: full_path,
                source,
            });
        }
    };

    let mode = match file_mode(&metadata) {
        // The file became a folder.
        Ok(Mode::Directory) => return Ok(Some(Change::Deleted)),
        Ok(mode) => mode,
        Err(what) => {
            return Err(Error::Unsupported {
                path: full_path,
                what,
            });
        }
    };
    if mode != entry.mode {
        return Ok(Some(Change::Modified));
    }

    let stat = Stat::from_metadata(&metadata);
    if stat.size != entry.stat.size {
        return Ok(Some(Change::Modified));
    }
    if stat == entry.stat && !is_racy(entry.stat, index_mtime) {
        return Ok(None);
    }

    // The stat data cannot tell so read the file and compare ids
    let id = read_blob(root, &entry.path, mode)?.id(database.hasher());
    if id == entry.id {
        Ok(None)
    } else {
        Ok(Some(Change::Modified))
    }
}

/// Whether the stat data of an entry cannot be trusted ("racy git").
///
/// File saved in the same moment as the index was written can be
/// changed again without its stat data changing because times are not
/// exact. So an entry is trusted only if its file was saved before the
/// index was written.
fn is_racy(stat: Stat, index_mtime: Option<(u32, u32)>) -> bool {
    match index_mtime {
        Some(index_mtime) => (stat.mtime_seconds, stat.mtime_nanoseconds) >= index_mtime,
        None => true,
    }
}

/// When the index file at `index_path` was last written. `None` if there
/// is no index yet.
pub(crate) fn index_mtime(index_path: &Path) -> Option<(u32, u32)> {
    match fs::metadata(index_path) {
        Ok(metadata) => Some(mtime(&metadata)),
        Err(_) => None,
    }
}

/// The modification time as Git keeps it: seconds and nanoseconds.
fn mtime(metadata: &fs::Metadata) -> (u32, u32) {
    (metadata.mtime() as u32, metadata.mtime_nsec() as u32)
}

/// The files in `root` that are not in `tracked` and sorted. A folder with no
/// tracked file inside is listed once as `folder/`.
fn untracked(root: &Path, tracked: &HashSet<PathBuf>) -> Result<Vec<Vec<u8>>> {
    // Every folder that holds a tracked file, at any depth.
    let mut tracked_folders = HashSet::new();
    for path in tracked {
        for folder in path.ancestors().skip(1) {
            tracked_folders.insert(folder.to_path_buf());
        }
    }

    let mut untracked = BTreeSet::new();
    for (path, _) in list_files(root)? {
        if tracked.contains(&path) {
            continue;
        }
        // folder whose path is still a file in the index is
        // skipped with everything in it
        if path
            .ancestors()
            .skip(1)
            .any(|folder| tracked.contains(folder))
        {
            continue;
        }

        // Going up from the file every folder without tracked files would
        // be listed instead of it. The highest one wins
        let mut shown = path.as_os_str().as_bytes().to_vec();
        for folder in path.ancestors().skip(1) {
            if folder.as_os_str().is_empty() || tracked_folders.contains(folder) {
                break;
            }
            shown = folder.as_os_str().as_bytes().to_vec();
            shown.push(b'/');
        }
        untracked.insert(shown);
    }
    Ok(untracked.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(mtime_seconds: u32, mtime_nanoseconds: u32) -> Stat {
        Stat {
            ctime_seconds: 0,
            ctime_nanoseconds: 0,
            mtime_seconds,
            mtime_nanoseconds,
            dev: 0,
            ino: 0,
            uid: 0,
            gid: 0,
            size: 0,
        }
    }

    #[test]
    fn files_saved_before_the_index_are_trusted() {
        assert!(!is_racy(stat(99, 999), Some((100, 0))));
        assert!(!is_racy(stat(100, 4), Some((100, 5))));
    }

    #[test]
    fn files_saved_with_or_after_the_index_are_racy() {
        assert!(is_racy(stat(100, 5), Some((100, 5))));
        assert!(is_racy(stat(101, 0), Some((100, 5))));
        assert!(is_racy(stat(1, 0), None));
    }
}
