//! End-to-end tests for `wik add` checked with `wik ls-files`

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use crate::helpers::{stderr, stdout, wik};

/// New repository in `tmp` with a file and folder in it.
fn repository(tmp: &TempDir) -> PathBuf {
    wik(tmp.path(), &["init", "repo"]);
    let repo = tmp.path().join("repo");
    fs::write(repo.join("a.txt"), "a\n").expect("failed to write");
    fs::create_dir(repo.join("src")).expect("failed to create src");
    fs::write(repo.join("src/main.rs"), "fn main() {}\n").expect("failed to write");
    repo
}

#[test]
fn added_files_are_listed() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let output = wik(&repo, &["add", "."]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), "");
    assert_eq!(
        stdout(&wik(&repo, &["ls-files", "-s"])),
        "100644 78981922613b2afb6025042ff6bd878ac1994e85 0\ta.txt\n\
         100644 f328e4d9d04c31d0d70d16d21a07d1613be9d577 0\tsrc/main.rs\n"
    );
}

#[test]
fn paths_are_relative_to_the_current_folder() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let output = wik(&repo.join("src"), &["add", "main.rs", "../a.txt"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&wik(&repo, &["ls-files"])), "a.txt\nsrc/main.rs\n");
}

#[test]
fn wrong_path_is_fatal() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let output = wik(&repo, &["add", "a.txt", "nothere"]);

    assert_eq!(output.status.code(), Some(128));
    assert_eq!(
        stderr(&output),
        "fatal: pathspec 'nothere' did not match any files\n"
    );
    assert_eq!(stdout(&wik(&repo, &["ls-files"])), "");
}

#[test]
fn path_outside_is_fatal() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let output = wik(&repo, &["add", "../elsewhere.txt"]);

    assert_eq!(output.status.code(), Some(128));
    assert_eq!(
        stderr(&output),
        "fatal: '../elsewhere.txt' is outside the repository\n"
    );
}
