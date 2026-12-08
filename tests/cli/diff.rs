//! End-to-end tests for `wik diff`

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use crate::helpers::{stdout, wik};

/// What `wik diff` prints after `a.txt` changes from `a` to `b`
const A_TO_B: &str = "diff --git a/a.txt b/a.txt\n\
                      index 7898192..6178079 100644\n\
                      --- a/a.txt\n\
                      +++ b/a.txt\n\
                      @@ -1 +1 @@\n\
                      -a\n\
                      +b\n";

/// Repository in `tmp` with one commit: `a.txt` with `a` in it. Then
/// `a.txt` changes to `b` but the change is not added.
fn repository(tmp: &TempDir) -> PathBuf {
    wik(tmp.path(), &["init", "repo"]);
    let repo = tmp.path().join("repo");
    fs::write(repo.join("a.txt"), "a\n").expect("failed to write");
    wik(&repo, &["add", "."]);
    wik(&repo, &["commit", "-m", "first commit"]);
    fs::write(repo.join("a.txt"), "b\n").expect("failed to write");
    repo
}

#[test]
fn shows_changes_not_added_yet() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let output = wik(&repo, &["diff"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), A_TO_B);
    assert_eq!(stdout(&wik(&repo, &["diff", "--cached"])), "");
}

#[test]
fn cached_shows_added_changes() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    wik(&repo, &["add", "a.txt"]);

    assert_eq!(stdout(&wik(&repo, &["diff"])), "");
    assert_eq!(stdout(&wik(&repo, &["diff", "--cached"])), A_TO_B);
    assert_eq!(stdout(&wik(&repo, &["diff", "--staged"])), A_TO_B);
}

#[test]
fn algorithm_can_be_chosen() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);

    let lcs = wik(&repo, &["diff", "--diff-algorithm=lcs"]);
    let myers = wik(&repo, &["diff", "--diff-algorithm", "myers"]);
    let unknown = wik(&repo, &["diff", "--diff-algorithm=patience"]);

    assert_eq!(stdout(&lcs), A_TO_B);
    assert_eq!(stdout(&myers), A_TO_B);
    // clap rejects the value before wik runs
    assert_eq!(unknown.status.code(), Some(2));
}
