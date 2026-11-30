///! End-to-end tests for wik ls-files. Listing added files is tested in add.rs
use tempfile::TempDir;

use crate::helpers::{stdout, wik};

#[test]
fn new_repository_lists_nothing() {
    let tmp = TempDir::new().unwrap();
    wik(tmp.path(), &["init", "repo"]);

    let output = wik(&tmp.path().join("repo"), &["ls-files", "-s"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), "");
}
