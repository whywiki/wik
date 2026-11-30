//! Integration tests for `wik::add` checked against `git add` on the
//! same files

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use wik::{Database, Error, Index, Sha1Crate};

use crate::helpers::git;

/// Two repositories in `tmp`: one made by wik and one made by Git
fn twins(tmp: &TempDir) -> [PathBuf; 2] {
    let wik_repo = tmp.path().join("wik");
    let git_repo = tmp.path().join("git");
    wik::init(&wik_repo).expect("wik init failed");
    git(tmp.path(), &["init", "-q", "-b", "main", "git"]);
    [wik_repo, git_repo]
}

/// Writes the same file into both repositories
fn write_both(repos: &[PathBuf; 2], file: &str, content: &str) {
    for repo in repos {
        let path = repo.join(file);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("failed to create folder");
        }
        fs::write(path, content).expect("failed to write file");
    }
}

/// Removes the same file or folder from both repositories
fn remove_both(repos: &[PathBuf; 2], path: &str) {
    for repo in repos {
        let path = repo.join(path);
        if path.is_dir() {
            fs::remove_dir_all(path).expect("failed to remove folder");
        } else {
            fs::remove_file(path).expect("failed to remove file");
        }
    }
}

/// `wik add` in the first repository and `git add` in the second
fn add_both(repos: &[PathBuf; 2], paths: &[&str]) {
    wik_add(&repos[0], paths).expect("wik add failed");
    let mut args = vec!["add"];
    args.extend_from_slice(paths);
    git(&repos[1], &args);
}

/// `wik add` with `paths` as typed in the top folder of `repo`
fn wik_add(repo: &Path, paths: &[&str]) -> wik::Result<()> {
    let git_dir = repo.join(".git");
    let database = Database::new(&git_dir, Box::new(Sha1Crate));
    let mut repo_paths = Vec::new();
    for path in paths {
        repo_paths.push(wik::repo_path(repo, repo, Path::new(path))?);
    }
    wik::add(repo, &git_dir, &database, &repo_paths)
}

/// Checks that Git sees the same index in both repositories and that
/// Git finds the index wik wrote valid
fn assert_same_index(repos: &[PathBuf; 2]) {
    let [wik_repo, git_repo] = repos;
    assert_eq!(
        git(wik_repo, &["ls-files", "-s"]),
        git(git_repo, &["ls-files", "-s"])
    );
    assert_eq!(
        git(wik_repo, &["status", "--porcelain"]),
        git(git_repo, &["status", "--porcelain"])
    );
    // `fsck` checks the checksum, which `status` does not
    git(wik_repo, &["fsck"]);
}

#[test]
fn add_matches_git_add() {
    let tmp = TempDir::new().unwrap();
    let repos = twins(&tmp);
    write_both(&repos, "README.md", "read me\n");
    write_both(&repos, "src/main.rs", "fn main() {}\n");
    write_both(&repos, "src/lib.rs", "pub fn wik() {}\n");

    // File then folder then everything
    add_both(&repos, &["README.md"]);
    assert_same_index(&repos);
    add_both(&repos, &["src"]);
    assert_same_index(&repos);
    write_both(&repos, "README.md", "read me again\n");
    add_both(&repos, &["."]);
    assert_same_index(&repos);
}

#[test]
fn file_and_folder_replace_each_other() {
    let tmp = TempDir::new().unwrap();
    let repos = twins(&tmp);
    write_both(&repos, "a", "a file\n");
    write_both(&repos, "b/inside.txt", "in a folder\n");
    add_both(&repos, &["."]);

    // `a` becomes a folder and `b` becomes a file.
    remove_both(&repos, "a");
    remove_both(&repos, "b");
    write_both(&repos, "a/inside.txt", "now a folder\n");
    write_both(&repos, "b", "now a file\n");
    add_both(&repos, &["a/inside.txt", "b"]);

    assert_same_index(&repos);
}

#[test]
fn deleted_files_leave_the_index() {
    let tmp = TempDir::new().unwrap();
    let repos = twins(&tmp);
    write_both(&repos, "a.txt", "a\n");
    write_both(&repos, "src/b.rs", "b\n");
    write_both(&repos, "src/c.rs", "c\n");
    add_both(&repos, &["."]);

    remove_both(&repos, "a.txt");
    remove_both(&repos, "src/b.rs");
    // deleted file by its name and one inside a folder
    add_both(&repos, &["a.txt", "src"]);

    assert_same_index(&repos);
}

#[test]
fn a_wrong_path_changes_nothing() {
    let tmp = TempDir::new().unwrap();
    let [repo, _] = twins(&tmp);
    fs::write(repo.join("a.txt"), "a\n").unwrap();

    let result = wik_add(&repo, &["a.txt", "not-there.txt"]);

    assert!(
        matches!(result, Err(Error::PathspecNotMatched { path }) if path == Path::new("not-there.txt"))
    );
    // Not even `a.txt` was added and the lock is gone
    assert!(!repo.join(".git/index").exists());
    assert!(!repo.join(".git/index.lock").exists());
}

#[test]
fn a_held_lock_changes_nothing() {
    let tmp = TempDir::new().unwrap();
    let [repo, _] = twins(&tmp);
    fs::write(repo.join("a.txt"), "a\n").unwrap();
    fs::write(repo.join(".git/index.lock"), "").unwrap();

    let result = wik_add(&repo, &["a.txt"]);

    assert!(matches!(result, Err(Error::LockHeld { .. })));
    assert!(!repo.join(".git/index").exists());
    // The lock belongs to someone else so it stays
    assert!(repo.join(".git/index.lock").exists());
}

#[test]
fn the_git_folder_is_skipped() {
    let tmp = TempDir::new().unwrap();
    let [repo, _] = twins(&tmp);

    wik_add(&repo, &[".git"]).unwrap();

    let index = Index::read(&repo.join(".git/index"), &Sha1Crate).unwrap();
    assert_eq!(index.entries().count(), 0);
}
