//! End-to-end tests for `wik diff`

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

use crate::helpers::{stderr, stdout, wik};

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

/// Runs `git diff --no-index` in `dir` with `args`
fn git_no_index(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(["diff", "--no-index"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("failed to start git. Is it installed?")
}

/// A folder (not a repository) with files of every kind for `--no-index`
fn no_index_files() -> TempDir {
    let tmp = TempDir::new().expect("failed to create a folder");
    let dir = tmp.path();
    let write = |name: &str, data: &[u8]| fs::write(dir.join(name), data).expect("failed to write");

    write("old", b"a\n");
    write("new", b"b\n");
    write("same", b"a\n");
    write("executable", b"a\n");
    let executable = fs::Permissions::from_mode(0o755);
    fs::set_permissions(dir.join("executable"), executable).expect("failed to change the mode");
    write("binary", b"x\0\n");
    write("empty", b"");
    write("with space", b"a b\n");
    write("no newline", b"a");
    write("long1", b"fn top() {\n1\n2\n3\n4\n5\n6\n7\n8\n");
    write("long2", b"fn top() {\n1\n2\n3\n4\nfive\n6\n7\n8\n");
    symlink("old", dir.join("link")).expect("failed to make a link");
    fs::create_dir(dir.join("sub")).expect("failed to create a folder");
    tmp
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

#[test]
fn no_index_matches_git() {
    let tmp = no_index_files();
    let dir = tmp.path();
    let absolute = dir.join("old");
    let absolute = absolute.to_str().expect("the temporary path is UTF-8");

    let pairs = [
        ["old", "new"],
        ["old", "same"],
        ["old", "executable"],
        ["old", "binary"],
        ["empty", "old"],
        ["old", "with space"],
        ["old", "no newline"],
        ["long1", "long2"],
        ["old", "link"],
        ["link", "old"],
        ["/dev/null", "old"],
        ["old", "/dev/null"],
        ["/dev/null", "empty"],
        ["/dev/null", "/dev/null"],
        ["./old", "sub/../new"],
        [absolute, "new"],
    ];

    // wik algorithm and Git algorithm that must print the same. Git
    // has no LCS but these files have only one shortest diff
    let algorithms = [
        ("--diff-algorithm=myers", "--diff-algorithm=myers"),
        ("--diff-algorithm=lcs", "--diff-algorithm=myers"),
        ("--diff-algorithm=histogram", "--diff-algorithm=histogram"),
    ];

    for [old, new] in pairs {
        for (algorithm, git_algorithm) in algorithms {
            let git = git_no_index(dir, &[git_algorithm, old, new]);
            let ours = wik(dir, &["diff", "--no-index", algorithm, old, new]);

            assert_eq!(stdout(&ours), stdout(&git), "{old} {new} {algorithm}");
            // 1 if the files differ 0 if not
            assert_eq!(ours.status.code(), git.status.code(), "{old} {new}");
        }
    }
}

#[test]
fn no_index_refuses_folders_and_missing_files() {
    let tmp = no_index_files();

    let folder = wik(tmp.path(), &["diff", "--no-index", "old", "sub"]);
    let missing = wik(tmp.path(), &["diff", "--no-index", "old", "nope"]);

    assert_eq!(folder.status.code(), Some(128));
    assert!(stderr(&folder).contains("cannot compare sub: folders are not supported"));
    assert_eq!(missing.status.code(), Some(128));
    assert!(stderr(&missing).contains("nope"));
}

#[test]
fn no_index_needs_exactly_two_paths() {
    let tmp = no_index_files();

    let one = wik(tmp.path(), &["diff", "--no-index", "old"]);
    let three = wik(tmp.path(), &["diff", "--no-index", "old", "new", "same"]);
    let without_flag = wik(tmp.path(), &["diff", "old", "new"]);
    let with_cached = wik(
        tmp.path(),
        &["diff", "--no-index", "--cached", "old", "new"],
    );

    // clap rejects all of them before wik runs
    for output in [one, three, without_flag, with_cached] {
        assert_eq!(output.status.code(), Some(2));
    }
}
