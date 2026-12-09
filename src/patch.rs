//! What `git diff` prints: "patch". For each changed file there is a
//! header then its hunks.
//!
//! - [`diff_unstaged`]: index against the working folder (`git diff`)
//! - [`diff_staged`]: `HEAD` against the index (`git diff --cached`)
//! - [`patch`]: text for a list of changed files

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::diff::{DiffAlgorithm, lines, unified};
use crate::error::IoResultExt;
use crate::status::{Change, commit_files, compare_with_folder, index_mtime};
use crate::workspace::{file_mode, read_blob};
use crate::{Database, Error, Index, Mode, Object, ObjectId, Refs, Result};

/// Git looks for a zero byte in this many bytes at the start of a file to
/// decide if it is binary.
const BINARY_CHECK_LENGTH: usize = 8000;

/// The length of the short ids in the `index` line.
const SHORT_ID_LENGTH: usize = 7;

/// The short id of a missing version.
const NULL_ID: &str = "0000000";

/// One version of a file: in `HEAD`, in index or in working folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileVersion {
    /// Kind of file
    pub mode: Mode,
    /// Id of the content as a blob
    pub id: ObjectId,
    /// The content
    pub data: Vec<u8>,
}

/// File that changed between two versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Path from the top of the working folder
    pub path: PathBuf,
    /// The old version. `None` for a new file.
    pub old: Option<FileVersion>,
    /// The new version. `None` for a deleted file.
    pub new: Option<FileVersion>,
}

/// Changes from `HEAD` to the index: what the next commit would
/// change like `git diff --cached`. Sorted by path.
///
/// # Errors
///
/// Returns the errors of reading the refs, the index and objects.
pub fn diff_staged(git_dir: &Path, database: &Database) -> Result<Vec<FileChange>> {
    let refs = Refs::new(git_dir)?;
    let head_commit = refs.read_ref(refs.read_head()?.ref_name())?;
    let head_files = commit_files(database, head_commit)?;
    let index = Index::read(&git_dir.join("index"), database.hasher())?;

    // Changes by path bytes
    let mut changes = BTreeMap::new();

    let mut in_index = HashSet::new();
    for entry in index.entries() {
        in_index.insert(&entry.path);

        let old = match head_files.get(&entry.path) {
            // The same in `HEAD` and the index: nothing to show
            Some(&(mode, id)) if mode == entry.mode && id == entry.id => continue,
            // Changed
            Some(&(mode, id)) => Some(stored_version(database, mode, id)?),
            // New
            None => None,
        };
        let new = Some(stored_version(database, entry.mode, entry.id)?);
        changes.insert(
            entry.path.as_os_str().as_bytes().to_vec(),
            FileChange {
                path: entry.path.clone(),
                old,
                new,
            },
        );
    }

    // In `HEAD` but not in the index: deleted
    for (path, &(mode, id)) in &head_files {
        if !in_index.contains(path) {
            changes.insert(
                path.as_os_str().as_bytes().to_vec(),
                FileChange {
                    path: path.clone(),
                    old: Some(stored_version(database, mode, id)?),
                    new: None,
                },
            );
        }
    }

    Ok(changes.into_values().collect())
}

/// The changes from the index to the working folder `root`: what is
/// changed but not added yet like `git diff`. Sorted by path.
///
/// Untracked files are not included. It only reads: the index is never
/// written.
///
/// # Errors
///
/// Returns the errors of reading the index, objects and files.
pub fn diff_unstaged(root: &Path, git_dir: &Path, database: &Database) -> Result<Vec<FileChange>> {
    let index_path = git_dir.join("index");
    let index = Index::read(&index_path, database.hasher())?;
    let index_mtime = index_mtime(&index_path);

    // The index is sorted by path so the changes are too
    let mut changes = Vec::new();
    for entry in index.entries() {
        let new = match compare_with_folder(root, entry, index_mtime, database)? {
            None => continue,
            Some(Change::Deleted) => None,
            Some(_) => Some(folder_version(root, &entry.path, database)?),
        };
        changes.push(FileChange {
            path: entry.path.clone(),
            old: Some(stored_version(database, entry.mode, entry.id)?),
            new,
        });
    }
    Ok(changes)
}

/// A version of a file stored in the database.
fn stored_version(database: &Database, mode: Mode, id: ObjectId) -> Result<FileVersion> {
    Ok(FileVersion {
        mode,
        id,
        data: database.load_blob(id)?,
    })
}

/// The version of the file at `path` in the working folder `root`.
fn folder_version(root: &Path, path: &Path, database: &Database) -> Result<FileVersion> {
    let full_path = root.join(path);
    let metadata = fs::symlink_metadata(&full_path).context("read", &full_path)?;
    let mode = match file_mode(&metadata) {
        Ok(mode) => mode,
        Err(what) => {
            return Err(Error::Unsupported {
                path: full_path,
                what,
            });
        }
    };

    let blob = read_blob(root, path, mode)?;
    let id = blob.id(database.hasher());
    let Object::Blob(data) = blob else {
        unreachable!("read_blob always returns a blob");
    };
    Ok(FileVersion { mode, id, data })
}

/// Text `git diff` prints for `changes`. The hunks are found with
/// `algorithm`.
pub fn patch(changes: &[FileChange], algorithm: &dyn DiffAlgorithm) -> Vec<u8> {
    let mut out = Vec::new();
    for change in changes {
        let path = change.path.as_os_str().as_bytes();
        match (&change.old, &change.new) {
            // A file that became a link (or a link that became a file) is
            // shown as deleted and then added, like in Git
            (Some(old), Some(new))
                if (old.mode == Mode::Symlink) != (new.mode == Mode::Symlink) =>
            {
                write_file(&mut out, path, Some(old), None, algorithm);
                write_file(&mut out, path, None, Some(new), algorithm);
            }
            (old, new) => write_file(&mut out, path, old.as_ref(), new.as_ref(), algorithm),
        }
    }
    out
}

/// Writes the header and the hunks of one file.
fn write_file(
    out: &mut Vec<u8>,
    path: &[u8],
    old: Option<&FileVersion>,
    new: Option<&FileVersion>,
    algorithm: &dyn DiffAlgorithm,
) {
    // 1. First line. It names the file twice: `a/` is the old
    //    version and `b/` the new one.
    out.extend_from_slice(b"diff --git a/");
    out.extend_from_slice(path);
    out.extend_from_slice(b" b/");
    out.extend_from_slice(path);
    out.push(b'\n');

    // 2. Modes and the short ids. Missing version has the id
    //    `0000000`. Mode is on the `index` line only if it is the
    //    same in both versions
    match (old, new) {
        (None, Some(new)) => {
            write_line(out, format!("new file mode {}", new.mode.as_str()));
            write_line(out, format!("index {}..{}", NULL_ID, short(new.id)));
        }
        (Some(old), None) => {
            write_line(out, format!("deleted file mode {}", old.mode.as_str()));
            write_line(out, format!("index {}..{}", short(old.id), NULL_ID));
        }
        (Some(old), Some(new)) if old.mode != new.mode => {
            write_line(out, format!("old mode {}", old.mode.as_str()));
            write_line(out, format!("new mode {}", new.mode.as_str()));
            if old.id != new.id {
                write_line(out, format!("index {}..{}", short(old.id), short(new.id)));
            }
        }
        (Some(old), Some(new)) => {
            let ids = format!("{}..{}", short(old.id), short(new.id));
            write_line(out, format!("index {ids} {}", new.mode.as_str()));
        }
        // Not a change nothing more to write
        (None, None) => return,
    }

    // 3. The content. A missing version counts as empty
    let old_data: &[u8] = match old {
        Some(old) => &old.data,
        None => &[],
    };
    let new_data: &[u8] = match new {
        Some(new) => &new.data,
        None => &[],
    };

    // Only the mode changed or an empty file was added or deleted
    if old_data == new_data {
        return;
    }

    let old_name = side_name(b"a/", path, old.is_some());
    let new_name = side_name(b"b/", path, new.is_some());

    // Binary files are not shown line by line
    if is_binary(old_data) || is_binary(new_data) {
        out.extend_from_slice(b"Binary files ");
        out.extend_from_slice(&old_name);
        out.extend_from_slice(b" and ");
        out.extend_from_slice(&new_name);
        out.extend_from_slice(b" differ\n");
        return;
    }

    let (a, b) = (lines(old_data), lines(new_data));
    let edits = algorithm.diff(&a, &b);
    write_name_line(out, b"--- ", &old_name);
    write_name_line(out, b"+++ ", &new_name);
    out.extend_from_slice(&unified(&a, &b, &edits));
}

/// The first `SHORT_ID_LENGTH` hex digits of `id`.
fn short(id: ObjectId) -> String {
    id.to_string()[..SHORT_ID_LENGTH].to_string()
}

/// Writes `text` and a `\n`.
fn write_line(out: &mut Vec<u8>, text: String) {
    out.extend_from_slice(text.as_bytes());
    out.push(b'\n');
}

/// Name of one version in the `---`, `+++` and `Binary files` lines:
/// `prefix` and the path, or `/dev/null` if that version does not exist.
fn side_name(prefix: &[u8], path: &[u8], exists: bool) -> Vec<u8> {
    if !exists {
        return b"/dev/null".to_vec();
    }
    let mut name = prefix.to_vec();
    name.extend_from_slice(path);
    name
}

/// Writes a `---` or `+++` line. Git puts a tab after a name with a space
/// so other tools can tell where the name ends.
fn write_name_line(out: &mut Vec<u8>, start: &[u8], name: &[u8]) {
    out.extend_from_slice(start);
    out.extend_from_slice(name);
    if name.contains(&b' ') {
        out.push(b'\t');
    }
    out.push(b'\n');
}

/// Whether Git treats `data` as binary: it has a zero byte in its first
/// `BINARY_CHECK_LENGTH` bytes.
fn is_binary(data: &[u8]) -> bool {
    let start = &data[..data.len().min(BINARY_CHECK_LENGTH)];
    start.contains(&0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Myers, Sha1Crate};

    /// Version of a file with `data` as if it were stored
    fn version(mode: Mode, data: &str) -> Option<FileVersion> {
        let data = data.as_bytes().to_vec();
        let id = Object::Blob(data.clone()).id(&Sha1Crate);
        Some(FileVersion { mode, id, data })
    }

    /// The patch for one changed file `x` as a string
    fn show(old: Option<FileVersion>, new: Option<FileVersion>) -> String {
        let change = FileChange {
            path: PathBuf::from("x"),
            old,
            new,
        };
        String::from_utf8(patch(&[change], &Myers)).unwrap()
    }

    // Ids checked with `git hash-object`:
    // "a\n" 7898192, "b\n" 6178079, "" e69de29, "a\0\n" 633d14c

    #[test]
    fn changed_file() {
        assert_eq!(
            show(version(Mode::File, "a\n"), version(Mode::File, "b\n")),
            "diff --git a/x b/x\n\
             index 7898192..6178079 100644\n\
             --- a/x\n\
             +++ b/x\n\
             @@ -1 +1 @@\n\
             -a\n\
             +b\n"
        );
    }

    #[test]
    fn new_and_a_deleted_file() {
        assert_eq!(
            show(None, version(Mode::Executable, "a\n")),
            "diff --git a/x b/x\n\
             new file mode 100755\n\
             index 0000000..7898192\n\
             --- /dev/null\n\
             +++ b/x\n\
             @@ -0,0 +1 @@\n\
             +a\n"
        );
        assert_eq!(
            show(version(Mode::File, "a\n"), None),
            "diff --git a/x b/x\n\
             deleted file mode 100644\n\
             index 7898192..0000000\n\
             --- a/x\n\
             +++ /dev/null\n\
             @@ -1 +0,0 @@\n\
             -a\n"
        );
    }

    #[test]
    fn empty_new_file_has_no_hunks() {
        assert_eq!(
            show(None, version(Mode::File, "")),
            "diff --git a/x b/x\nnew file mode 100644\nindex 0000000..e69de29\n"
        );
    }

    #[test]
    fn mode_change() {
        // Only the mode: no `index` line
        assert_eq!(
            show(version(Mode::File, "a\n"), version(Mode::Executable, "a\n")),
            "diff --git a/x b/x\nold mode 100644\nnew mode 100755\n"
        );
        // Mode and content: the `index` line has no mode
        assert!(
            show(version(Mode::File, "a\n"), version(Mode::Executable, "b\n")).starts_with(
                "diff --git a/x b/x\nold mode 100644\nnew mode 100755\nindex 7898192..6178079\n---"
            )
        );
    }

    #[test]
    fn file_that_became_a_link_is_deleted_and_added() {
        let text = show(version(Mode::File, "a\n"), version(Mode::Symlink, "a\n"));

        assert_eq!(text.matches("diff --git").count(), 2);
        assert!(text.contains("deleted file mode 100644\n"));
        assert!(text.contains("new file mode 120000\n"));
    }

    #[test]
    fn binary_files_are_not_shown() {
        assert!(
            show(version(Mode::File, "a\0\n"), None)
                .ends_with("index 633d14c..0000000\nBinary files a/x and /dev/null differ\n")
        );
    }

    #[test]
    fn zero_byte_after_the_first_8000_bytes_is_not_binary() {
        // Numbers, not the constant, so a wrong constant is caught
        let late = format!("{}\0", "a".repeat(8000));
        let early = format!("{}\0", "a".repeat(7999));

        assert!(!is_binary(late.as_bytes()));
        assert!(is_binary(early.as_bytes()));
    }

    #[test]
    fn name_with_a_space_gets_a_tab() {
        let mut out = Vec::new();
        write_name_line(&mut out, b"--- ", b"a/a b");
        write_name_line(&mut out, b"+++ ", b"/dev/null");

        assert_eq!(out, b"--- a/a b\t\n+++ /dev/null\n");
    }
}
