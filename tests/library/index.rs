//! Integration tests for `Index` checked against the index real Git
//! writes

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use wik::{Error, HashAlgorithm, Index, Sha1Crate, Stat};

use crate::helpers::git;

/// wik repository in `tmp` with a few kinds of files added by Git
fn repository(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().join("repo");
    wik::init(&repo).expect("failed to init");
    fs::create_dir(repo.join("src")).expect("failed to create src");
    fs::write(repo.join("README.md"), "read me\n").expect("failed to write");
    fs::write(repo.join("src/main.rs"), "fn main() {}\n").expect("failed to write");
    fs::write(repo.join("déjà vu.txt"), "again\n").expect("failed to write");
    fs::write(repo.join("run.sh"), "echo hi\n").expect("failed to write");
    fs::set_permissions(repo.join("run.sh"), fs::Permissions::from_mode(0o755))
        .expect("failed to chmod");
    symlink("README.md", repo.join("link")).expect("failed to create link");
    git(&repo, &["add", "."]);
    repo
}

fn read_index(repo: &Path) -> wik::Result<Index> {
    Index::read(&repo.join(".git/index"), &Sha1Crate)
}

/// Index as `git ls-files -s` prints it
fn ls_files(index: &Index) -> String {
    let mut out = String::new();
    for entry in index.entries() {
        let path = entry.path.to_str().expect("test paths are UTF-8");
        out += &format!("{} {} 0\t{path}\n", entry.mode.as_str(), entry.id);
    }
    out
}

/// Changes the index file of `repo` with `edit` then fixes its checksum
fn edit_index(repo: &Path, edit: impl Fn(&mut Vec<u8>)) {
    let path = repo.join(".git/index");
    let mut data = fs::read(&path).expect("failed to read index");
    data.truncate(data.len() - 20);
    edit(&mut data);
    let checksum = Sha1Crate.hash(&data);
    data.extend_from_slice(checksum.as_bytes());
    fs::write(path, data).expect("failed to write index");
}

#[test]
fn reads_the_index_git_writes() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let index = read_index(&repo).unwrap();

    // core.quotePath set to false print with non-ASCII characters normally (not escaped)
    let git_ls_files = git(&repo, &["-c", "core.quotePath=false", "ls-files", "-s"]);
    assert_eq!(ls_files(&index), git_ls_files);
}

#[test]
fn writes_the_same_bytes_as_git() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let git_bytes = fs::read(repo.join(".git/index")).unwrap();

    let index = read_index(&repo).unwrap();

    assert_eq!(index.to_bytes(&Sha1Crate), git_bytes);
}

#[test]
fn stat_data_matches_git() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let index = read_index(&repo).unwrap();

    for entry in index.entries() {
        let metadata = fs::symlink_metadata(repo.join(&entry.path)).unwrap();
        assert_eq!(
            entry.stat,
            Stat::from_metadata(&metadata),
            "{:?}",
            entry.path
        );
    }
}

#[test]
fn optional_extensions_are_skipped() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let before = ls_files(&read_index(&repo).unwrap());

    // `git commit` adds the TREE extension to the index
    git(&repo, &["commit", "-q", "-m", "first commit"]);
    let bytes = fs::read(repo.join(".git/index")).unwrap();

    // slides 4 byte window across bytes
    assert!(bytes.windows(4).any(|window| window == b"TREE"));

    assert_eq!(ls_files(&read_index(&repo).unwrap()), before);
}

#[test]
fn missing_index_is_empty() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    wik::init(&repo).unwrap();

    let index = read_index(&repo).unwrap();

    assert_eq!(index.entries().count(), 0);
}

#[test]
fn broken_index_is_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let path = repo.join(".git/index");
    let mut data = fs::read(&path).unwrap();
    let last = data.len() - 1;
    data[last] ^= 0xFF;
    fs::write(&path, data).unwrap();

    let result = read_index(&repo);

    assert!(matches!(result, Err(Error::CorruptIndex { .. })));
}

/// Checks that wik refuses the index of `repo`.
fn assert_unsupported(repo: &Path) {
    let result = read_index(repo);
    assert!(
        matches!(result, Err(Error::UnsupportedIndex { .. })),
        "{result:?}"
    );
}

#[test]
fn version_3_is_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    // `add -N` needs an extended flag so Git switches to version 3
    fs::write(repo.join("later.txt"), "").unwrap();
    git(&repo, &["add", "-N", "later.txt"]);

    assert_unsupported(&repo);
}

#[test]
fn version_4_is_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    git(&repo, &["update-index", "--index-version", "4"]);

    assert_unsupported(&repo);
}

#[test]
fn assume_unchanged_is_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    git(&repo, &["update-index", "--assume-unchanged", "README.md"]);

    assert_unsupported(&repo);
}

#[test]
fn unmerged_files_are_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    // Stage 1 in the flags of the first entry as during a merge
    edit_index(&repo, |data| data[72] |= 0x10);

    assert_unsupported(&repo);
}

#[test]
fn required_extensions_are_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    // A lowercase name like the `link` of a split index
    edit_index(&repo, |data| {
        data.extend_from_slice(b"link");
        data.extend_from_slice(&0u32.to_be_bytes());
    });

    assert_unsupported(&repo);
}
