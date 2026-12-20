//! End-to-end tests for `wik rev-parse`

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use crate::helpers::{stderr, stdout, wik};

/// `git commit -m "first commit"` of one file `a.txt` with "one\n" in it
/// made with the test identity
const FIRST_COMMIT: &str = "795b6dc249363aaffb0dfce0bf86422f29ad8975";

/// Repository in `tmp` with two commits: `first commit` (with `a.txt`)
/// and `second commit` (with `b.txt` added)
fn repository(tmp: &TempDir) -> PathBuf {
    wik(tmp.path(), &["init", "repo"]);
    let repo = tmp.path().join("repo");
    fs::write(repo.join("a.txt"), "one\n").expect("failed to write");
    wik(&repo, &["add", "."]);
    wik(&repo, &["commit", "-m", "first commit"]);
    fs::write(repo.join("b.txt"), "two\n").expect("failed to write");
    wik(&repo, &["add", "."]);
    wik(&repo, &["commit", "-m", "second commit"]);
    repo
}

#[test]
fn prints_one_id_per_revision() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let head = stdout(&wik(&repo, &["rev-parse", "HEAD"]));

    let output = wik(&repo, &["rev-parse", "HEAD~1", "main"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), format!("{FIRST_COMMIT}\n{head}"));
    assert_ne!(head.trim_end(), FIRST_COMMIT);
}

#[test]
fn unknown_revision_fails_and_prints_no_ids() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let output = wik(&repo, &["rev-parse", "HEAD", "HEAD~2"]);

    assert_eq!(output.status.code(), Some(128));
    assert_eq!(stdout(&output), "");
    assert!(stderr(&output).contains("unknown revision HEAD~2"));
}

#[test]
fn revision_is_required() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    // clap rejects it before wik runs
    assert_eq!(wik(&repo, &["rev-parse"]).status.code(), Some(2));
}
