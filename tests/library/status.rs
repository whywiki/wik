//! Integration tests for `wik::status`, checked against `git status` in
//! twin repositories that get the same changes

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tempfile::TempDir;
use wik::{Database, Sha1Crate};

use crate::helpers::{git, identity_var};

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

fn database(repo: &Path) -> Database {
    Database::new(&repo.join(".git"), Box::new(Sha1Crate))
}

/// `add` in both repositories with `path` from the top folder
fn add_both(repos: &[PathBuf; 2], path: &str) {
    let [wik_repo, git_repo] = repos;
    let repo_path = wik::repo_path(wik_repo, wik_repo, Path::new(path)).expect("bad path");
    wik::add(
        wik_repo,
        &wik_repo.join(".git"),
        &database(wik_repo),
        &[repo_path],
    )
    .expect("wik add failed");
    git(git_repo, &["add", path]);
}

/// `commit` in both repositories
fn commit_both(repos: &[PathBuf; 2]) {
    let [wik_repo, git_repo] = repos;
    let (author, committer) =
        wik::author_and_committer(identity_var, wik::now()).expect("the test identity is complete");
    let git_dir = wik_repo.join(".git");
    wik::commit(
        &git_dir,
        &database(wik_repo),
        author,
        committer,
        "a commit\n".to_string(),
    )
    .expect("wik commit failed");
    git(git_repo, &["commit", "-q", "-m", "a commit"]);
}

/// Checks that `wik status` gives what `git status --porcelain` gives
fn assert_same_status(repos: &[PathBuf; 2]) {
    let [wik_repo, git_repo] = repos;
    let status = wik::status(wik_repo, &wik_repo.join(".git"), &database(wik_repo))
        .expect("wik status failed");
    assert_eq!(
        String::from_utf8(status.porcelain()).expect("test paths are UTF-8"),
        git(git_repo, &["status", "--porcelain"])
    );
}

#[test]
fn untracked_files_and_folders() {
    let tmp = TempDir::new().unwrap();
    let repos = twins(&tmp);
    write_both(&repos, "a.txt", "a\n");
    write_both(&repos, "src/main.rs", "fn main() {}\n");
    write_both(&repos, "src/deep/more.rs", "more\n");
    assert_same_status(&repos);

    // Once `src/main.rs` is tracked `src/` is not shown as one folder.
    add_both(&repos, "src/main.rs");
    assert_same_status(&repos);
}

#[test]
fn staged_and_unstaged_changes() {
    let tmp = TempDir::new().unwrap();
    let repos = twins(&tmp);
    write_both(&repos, "a.txt", "a\n");
    write_both(&repos, "b.txt", "b\n");
    add_both(&repos, ".");
    assert_same_status(&repos);
    commit_both(&repos);
    assert_same_status(&repos);

    write_both(&repos, "a.txt", "a changed\n");
    assert_same_status(&repos);
    add_both(&repos, "a.txt");
    assert_same_status(&repos);
    // Changed again after `add`: staged and unstaged at once
    write_both(&repos, "a.txt", "a changed again\n");
    assert_same_status(&repos);
}

#[test]
fn deleted_and_replaced_files() {
    let tmp = TempDir::new().unwrap();
    let repos = twins(&tmp);
    write_both(&repos, "a.txt", "a\n");
    write_both(&repos, "run.sh", "echo hi\n");
    write_both(&repos, "docs/readme.md", "read me\n");
    write_both(&repos, "gone.txt", "gone\n");
    add_both(&repos, ".");
    commit_both(&repos);

    remove_both(&repos, "gone.txt");
    for repo in &repos {
        fs::set_permissions(repo.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    // File becomes a folder and a folder becomes a file
    remove_both(&repos, "a.txt");
    write_both(&repos, "a.txt/inside.txt", "inside\n");
    remove_both(&repos, "docs");
    write_both(&repos, "docs", "now a file\n");
    assert_same_status(&repos);

    add_both(&repos, ".");
    assert_same_status(&repos);
}

#[test]
fn touched_file_is_unchanged() {
    let tmp = TempDir::new().unwrap();
    let repos = twins(&tmp);
    write_both(&repos, "a.txt", "a\n");
    add_both(&repos, ".");
    commit_both(&repos);

    // New modification time but the same content
    let later = SystemTime::now() + Duration::from_secs(5);
    for repo in &repos {
        let file = fs::File::options()
            .write(true)
            .open(repo.join("a.txt"))
            .unwrap();
        file.set_modified(later).unwrap();
    }

    assert_same_status(&repos);
}
