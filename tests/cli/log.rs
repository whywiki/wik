//! End-to-end tests for `wik log`

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use crate::helpers::{stderr, stdout, wik};

/// `git commit -m "first commit"` of one file `a.txt` with "one\n" in it
/// made with the test identity
const FIRST_COMMIT: &str = "795b6dc249363aaffb0dfce0bf86422f29ad8975";

/// Repository in `tmp` with two commits: `first commit` and
/// `second commit`. Returns it and the id of the second commit.
fn repository(tmp: &TempDir) -> (PathBuf, String) {
    wik(tmp.path(), &["init", "repo"]);
    let repo = tmp.path().join("repo");
    fs::write(repo.join("a.txt"), "one\n").expect("failed to write");
    wik(&repo, &["add", "."]);
    wik(&repo, &["commit", "-m", "first commit"]);
    fs::write(repo.join("b.txt"), "two\n").expect("failed to write");
    wik(&repo, &["add", "."]);
    wik(&repo, &["commit", "-m", "second commit"]);
    let second = stdout(&wik(&repo, &["rev-parse", "HEAD"]));
    (repo, second.trim_end().to_string())
}

#[test]
fn prints_like_git_log() {
    let tmp = TempDir::new().unwrap();
    let (repo, second) = repository(&tmp);

    let output = wik(&repo, &["log"]);

    // The test identity date: 1700000000 +0100
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout(&output),
        format!(
            "commit {second}\n\
             Author: Wiki <wiki@example.com>\n\
             Date:   Tue Nov 14 23:13:20 2023 +0100\n\
             \n    second commit\n\
             \n\
             commit {FIRST_COMMIT}\n\
             Author: Wiki <wiki@example.com>\n\
             Date:   Tue Nov 14 23:13:20 2023 +0100\n\
             \n    first commit\n"
        )
    );
}

#[test]
fn oneline_limit_and_start() {
    let tmp = TempDir::new().unwrap();
    let (repo, second) = repository(&tmp);
    let short = |id: &str| id[..7].to_string();

    let oneline = wik(&repo, &["log", "--oneline"]);
    let limited = wik(&repo, &["log", "--oneline", "-n", "1"]);
    let from_parent = wik(&repo, &["log", "--oneline", "HEAD~1"]);

    assert_eq!(
        stdout(&oneline),
        format!(
            "{} second commit\n{} first commit\n",
            short(&second),
            short(FIRST_COMMIT)
        )
    );
    assert_eq!(
        stdout(&limited),
        format!("{} second commit\n", short(&second))
    );
    assert_eq!(
        stdout(&from_parent),
        format!("{} first commit\n", short(FIRST_COMMIT))
    );
}

#[test]
fn every_order_can_be_chosen() {
    let tmp = TempDir::new().unwrap();
    let (repo, _) = repository(&tmp);
    let expected = stdout(&wik(&repo, &["log", "--oneline"]));

    // One line of history: every order is the same
    for order in [
        "--order=date",
        "--order=topo",
        "--order=dfs",
        "--order=bfs",
        "--topo-order",
    ] {
        let output = wik(&repo, &["log", "--oneline", order]);
        assert_eq!(stdout(&output), expected, "{order}");
    }
}

#[test]
fn wrong_options_and_revisions_fail() {
    let tmp = TempDir::new().unwrap();
    let (repo, _) = repository(&tmp);

    let both = wik(&repo, &["log", "--order=dfs", "--topo-order"]);
    let unknown_order = wik(&repo, &["log", "--order=random"]);
    let unknown_revision = wik(&repo, &["log", "HEAD~5"]);

    // clap rejects the options before wik runs
    assert_eq!(both.status.code(), Some(2));
    assert_eq!(unknown_order.status.code(), Some(2));
    assert_eq!(unknown_revision.status.code(), Some(128));
    assert!(stderr(&unknown_revision).contains("unknown revision HEAD~5"));
}
