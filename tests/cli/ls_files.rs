//! End-to-end tests for `wik ls-files`. Most of the index is tested in the
//! library tests `tests/cli/add.rs` checks ls-files on added files.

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
