//! End-to-end tests for `wik status`

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use crate::helpers::{stdout, wik};

/// A new repository in `tmp` with one file in it not added
fn repository(tmp: &TempDir) -> PathBuf {
    wik(tmp.path(), &["init", "repo"]);
    let repo = tmp.path().join("repo");
    fs::write(repo.join("a.txt"), "a\n").expect("failed to write");
    repo
}

#[test]
fn before_the_first_commit() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let output = wik(&repo, &["status"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout(&output),
        "On branch main\n\nNo commits yet\n\nUntracked files:\n\ta.txt\n"
    );
}

#[test]
fn staged_unstaged_and_untracked() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    fs::write(repo.join("b.txt"), "b\n").unwrap();
    wik(&repo, &["add", "."]);
    wik(&repo, &["commit", "-m", "first commit"]);
    fs::write(repo.join("a.txt"), "a changed\n").unwrap();
    wik(&repo, &["add", "a.txt"]);
    fs::remove_file(repo.join("b.txt")).unwrap();
    fs::write(repo.join("c.txt"), "c\n").unwrap();

    let long = stdout(&wik(&repo, &["status"]));
    let porcelain = stdout(&wik(&repo, &["status", "--porcelain"]));

    assert_eq!(
        long,
        "On branch main\n\
         \n\
         Changes to be committed:\n\
         \tmodified:   a.txt\n\
         \n\
         Changes not staged for commit:\n\
         \tdeleted:    b.txt\n\
         \n\
         Untracked files:\n\
         \tc.txt\n"
    );
    assert_eq!(porcelain, "M  a.txt\n D b.txt\n?? c.txt\n");
}

#[test]
fn clean_after_a_commit() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    wik(&repo, &["add", "."]);
    wik(&repo, &["commit", "-m", "first commit"]);

    assert_eq!(
        stdout(&wik(&repo, &["status"])),
        "On branch main\n\nnothing to commit, working tree clean\n"
    );
    assert_eq!(stdout(&wik(&repo, &["status", "--porcelain"])), "");
}
