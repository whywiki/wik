//! End-to-end tests for `wik cat-file`

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use crate::helpers::{stderr, stdout, wik};

/// The commit `wik commit -m "first commit"` made of one file `a.txt`
/// with "one\n" in it, with the test identity
const FIRST_COMMIT: &str = "795b6dc249363aaffb0dfce0bf86422f29ad8975";

/// The blob of "one\n"
const ONE: &str = "5626abf0f72e58d7a153368ba57db4c673c0e171";

/// Repository in `tmp` with `FIRST_COMMIT` in it
fn repository(tmp: &TempDir) -> PathBuf {
    wik(tmp.path(), &["init", "repo"]);
    let repo = tmp.path().join("repo");
    fs::write(repo.join("a.txt"), "one\n").expect("failed to write");
    wik(&repo, &["add", "."]);
    wik(&repo, &["commit", "-m", "first commit"]);
    repo
}

#[test]
fn shows_the_type_and_size() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    assert_eq!(
        stdout(&wik(&repo, &["cat-file", "-t", FIRST_COMMIT])),
        "commit\n"
    );
    assert_eq!(stdout(&wik(&repo, &["cat-file", "-t", ONE])), "blob\n");
    assert_eq!(stdout(&wik(&repo, &["cat-file", "-s", ONE])), "4\n");
}

#[test]
fn shows_the_content() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let commit = stdout(&wik(&repo, &["cat-file", "-p", FIRST_COMMIT]));
    let blob = stdout(&wik(&repo, &["cat-file", "-p", ONE]));

    // tree line first the message last
    assert!(commit.ends_with("\n\nfirst commit\n"), "{commit}");
    let tree = &commit["tree ".len().."tree ".len() + 40];
    assert_eq!(blob, "one\n");
    // A tree with one line per entry
    assert_eq!(
        stdout(&wik(&repo, &["cat-file", "-p", tree])),
        format!("100644 blob {ONE}\ta.txt\n")
    );
}

#[test]
fn missing_object_is_fatal() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let missing = "0123456789012345678901234567890123456789";

    let output = wik(&repo, &["cat-file", "-p", missing]);

    assert_eq!(output.status.code(), Some(128));
    assert_eq!(
        stderr(&output),
        format!("fatal: {missing} is not a valid object\n")
    );
}

#[test]
fn one_option_is_required() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let none = wik(&repo, &["cat-file", ONE]);
    let two = wik(&repo, &["cat-file", "-t", "-s", ONE]);

    assert_ne!(none.status.code(), Some(0));
    assert_ne!(two.status.code(), Some(0));
}
