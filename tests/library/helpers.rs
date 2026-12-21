//! Helpers for the library integration tests

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Runs real Git with `args` inside `dir`. It asserts that the command
/// succeeded and returns what it printed to stdout.
///
/// It ignores the user and system config and it never searches for a repo
/// above `dir` and it uses [`IDENTITY`] as author and committer.
pub fn git(dir: &Path, args: &[&str]) -> String {
    git_with_ceiling(dir, args, dir.parent().unwrap_or(dir))
}

/// Like [`git`], but Git may search for a repository upward from `dir`
/// until it reaches `ceiling` (it does not look in `ceiling` itself)
pub fn git_with_ceiling(dir: &Path, args: &[&str], ceiling: &Path) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        // git ignores user configs
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        // git will not search for repo above this dir
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        // the same author and committer as wik uses in the tests
        .envs(IDENTITY)
        .output()
        .expect("failed to start git. Is it installed?");

    assert!(
        output.status.success(),
        "git {args:?} failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8(output.stdout).expect("git printed invalid UTF-8")
}

/// Author and committer used by every test for both Git and wik.
pub const IDENTITY: [(&str, &str); 6] = [
    ("GIT_AUTHOR_NAME", "Wiki"),
    ("GIT_AUTHOR_EMAIL", "wiki@example.com"),
    ("GIT_AUTHOR_DATE", "1700000000 +0100"),
    ("GIT_COMMITTER_NAME", "Wiki"),
    ("GIT_COMMITTER_EMAIL", "wiki@example.com"),
    ("GIT_COMMITTER_DATE", "1700000000 +0100"),
];

/// Looks up `name` in [`IDENTITY`]. Pass it to `wik::author_and_committer`
/// so wik uses the same identity as Git in these tests.
pub fn identity_var(name: &str) -> Option<String> {
    for (variable, value) in IDENTITY {
        if variable == name {
            return Some(value.to_string());
        }
    }
    None
}

/// Makes commit with `git commit-tree`: empty tree, `parents`,
/// `message` as given, and the author and committer dates as
/// given (`"<seconds> <zone>"`). Returns its id.
pub fn commit_tree(
    repo: &Path,
    parents: &[String],
    message: &str,
    author_date: &str,
    committer_date: &str,
) -> String {
    // Id of the empty tree. `git mktree` with no input writes it
    const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

    let mut command = Command::new("git");
    command.args(["commit-tree", EMPTY_TREE]);
    for parent in parents {
        command.args(["-p", parent]);
    }
    let mut child = command
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .envs(IDENTITY)
        .env("GIT_AUTHOR_DATE", author_date)
        .env("GIT_COMMITTER_DATE", committer_date)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("failed to start git. Is it installed?");

    child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(message.as_bytes())
        .expect("failed to write the message");

    let output = child.wait_with_output().expect("git commit-tree failed");
    assert!(output.status.success(), "git commit-tree failed");
    String::from_utf8(output.stdout)
        .expect("git printed UTF-8")
        .trim_end()
        .to_string()
}

/// New repository `name` in `dir` with a random history of `size`
/// commits and `main` on the last one. Returns the repository and the
/// commit ids, oldest first.
///
/// Most commits have one parent, some two or three (merges) and a few
/// none (second root). Committer dates take only 30 values so ties
/// are common and they are random so a parent is often newer than its
/// child. Author time zones and messages vary to test how `log` prints
/// them.
pub fn random_history(
    dir: &Path,
    name: &str,
    random: &mut fastrand::Rng,
    size: usize,
) -> (PathBuf, Vec<String>) {
    git(dir, &["init", "-q", "-b", "main", name]);
    let repo = dir.join(name);
    git(&repo, &["mktree"]);

    let zones = ["+0000", "+0530", "-0800", "+0100"];
    let mut ids: Vec<String> = Vec::new();
    for i in 0..size {
        // Parents: mostly the newest commits so the history stays connected
        let mut parents = Vec::new();
        if i > 0 && random.usize(0..30) > 0 {
            let count = match random.usize(0..20) {
                0 => 3,
                1..=4 => 2,
                _ => 1,
            };
            for _ in 0..count.min(i) {
                let parent = if parents.is_empty() {
                    i - 1 - random.usize(0..i.min(4))
                } else {
                    random.usize(0..i)
                };
                if !parents.contains(&ids[parent]) {
                    parents.push(ids[parent].clone());
                }
            }
        }

        let message = match random.usize(0..6) {
            0 => format!("commit {i}\n"),
            1 => format!("subject {i}\nsecond line\n\nbody\n"),
            2 => format!("tab\there {i}\n\n  lead\tx\n"),
            3 => format!("trailing {i}  \n\n\n"),
            4 => format!("\n\nleading blank {i}\n"),
            _ => format!("no newline {i}"),
        };
        // Author dates are all different so no two commits are the same
        let author_date = format!("{} {}", 1_700_000_000 + i, zones[random.usize(0..4)]);
        let committer_date = format!("{} +0000", 1_700_000_000 + 3600 * random.usize(0..30));
        ids.push(commit_tree(
            &repo,
            &parents,
            &message,
            &author_date,
            &committer_date,
        ));
    }
    let last = ids.last().expect("at least one commit");
    git(&repo, &["update-ref", "refs/heads/main", last]);
    (repo, ids)
}
