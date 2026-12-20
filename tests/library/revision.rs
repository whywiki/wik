//! Integration tests for `wik::resolve_revision` checked against
//! `git rev-parse` in Git repository

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;
use wik::{Database, Error, Sha1Crate, resolve_revision};

use crate::helpers::{IDENTITY, git};

/// What `git rev-parse <name>` prints or `None` if it fails
fn git_rev_parse(repo: &Path, name: &str) -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", name])
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CEILING_DIRECTORIES", repo.parent().expect("parent"))
        .output()
        .expect("failed to start git. Is it installed?");
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).expect("git printed UTF-8");
    Some(text.trim_end().to_string())
}

/// What wik resolves `name` to or `None` if it fails
fn wik_rev_parse(repo: &Path, name: &str) -> Option<String> {
    let git_dir = repo.join(".git");
    let database = Database::new(&git_dir, Box::new(Sha1Crate));
    resolve_revision(&git_dir, &database, name)
        .ok()
        .map(|id| id.to_string())
}

/// Makes empty commit called `message` at `date` on the current branch
fn commit(repo: &Path, message: &str, date: &str) {
    let output = Command::new("git")
        .args(["commit", "-q", "--allow-empty", "-m", message])
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .envs(IDENTITY)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .expect("failed to start git. Is it installed?");
    assert!(output.status.success(), "git commit failed");
}

/// Repository in `tmp` with this history (newest on the left):
///
/// ```text
/// M - E - C - B - A      main
///  \         /
///   F ---- D             feature
/// ```
///
/// `M` merges `E` and `F`. Refs: branches `main` and `feature`,
/// tag `t1` on `B`, tag and branch both called `same` (on `B` and
/// `C`), `origin/main` on `E` with `origin/HEAD` pointing to it and
/// annotated tag `annotated` on `B`.
fn example(tmp: &TempDir) -> PathBuf {
    git(tmp.path(), &["init", "-q", "-b", "main", "repo"]);
    let repo = tmp.path().join("repo");
    commit(&repo, "A", "2026-12-07T10:00:00Z");
    commit(&repo, "B", "2026-12-08T10:00:00Z");
    git(&repo, &["switch", "-q", "-c", "feature"]);
    commit(&repo, "D", "2026-12-09T14:00:00Z");
    commit(&repo, "F", "2026-12-11T10:00:00Z");
    git(&repo, &["switch", "-q", "main"]);
    commit(&repo, "C", "2026-12-09T10:00:00Z");
    commit(&repo, "E", "2026-12-10T10:00:00Z");
    git(&repo, &["merge", "-q", "--no-ff", "-m", "M", "feature"]);

    git(&repo, &["tag", "t1", "main~3"]);
    git(&repo, &["tag", "same", "main~3"]);
    git(&repo, &["branch", "same", "main~2"]);
    git(&repo, &["update-ref", "refs/remotes/origin/main", "main~1"]);
    git(
        &repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    git(
        &repo,
        &["tag", "-a", "-m", "annotated", "annotated", "main~3"],
    );
    repo
}

/// Names checked by hand against Git
const NAMES: [&str; 34] = [
    "HEAD",
    "HEAD^0",
    "HEAD~0",
    "HEAD^",
    "HEAD~",
    "HEAD^^",
    "HEAD~~",
    "HEAD^2",
    "HEAD^3",
    "HEAD^1~2",
    "HEAD^2~1^1",
    "HEAD~01",
    "HEAD~9",
    "HEAD~1~",
    "HEAD~x",
    "HEAD~1é",
    "main",
    "heads/main",
    "refs/heads/main",
    "feature~1",
    "same",
    "t1",
    "origin",
    "origin/main",
    "annotated",
    "nosuch",
    "",
    "~1",
    "config",
    "refs/heads",
    "main/",
    "../main",
    "refs/heads/../heads/main",
    "0123456789012345678901234567890123456789",
];

/// Checks every name in `NAMES` and 500 random ones against Git
fn assert_same_as_git(repo: &Path) {
    for name in NAMES {
        assert_eq!(
            wik_rev_parse(repo, name),
            git_rev_parse(repo, name),
            "{name:?}"
        );
    }

    let merge = git(repo, &["rev-parse", "main"]).trim_end().to_string();
    let side = git(repo, &["rev-parse", "feature"])
        .trim_end()
        .to_uppercase();
    let starts = [
        "HEAD",
        "main",
        "feature",
        "heads/main",
        "refs/heads/feature",
        "same",
        "t1",
        "origin",
        "origin/main",
        &merge,
        &side,
        "nosuch",
    ];

    let mut random = fastrand::Rng::with_seed(58);
    for _ in 0..500 {
        let mut name = starts[random.usize(0..starts.len())].to_string();
        for _ in 0..random.usize(0..5) {
            name.push(if random.bool() { '~' } else { '^' });
            if random.bool() {
                name.push_str(&random.usize(0..4).to_string());
            }
        }
        assert_eq!(
            wik_rev_parse(repo, &name),
            git_rev_parse(repo, &name),
            "{name:?}"
        );
    }
}

#[test]
fn names_resolve_like_git() {
    let tmp = TempDir::new().unwrap();
    let repo = example(&tmp);

    assert_same_as_git(&repo);
}

#[test]
fn packed_refs_resolve_like_git() {
    let tmp = TempDir::new().unwrap();
    let repo = example(&tmp);
    git(&repo, &["pack-refs", "--all"]);

    assert_same_as_git(&repo);
}

#[test]
fn detached_head_resolves_like_git() {
    let tmp = TempDir::new().unwrap();
    let repo = example(&tmp);
    git(&repo, &["checkout", "-q", "--detach", "feature~1"]);

    assert_same_as_git(&repo);
}

#[test]
fn head_before_the_first_commit_is_unknown() {
    let tmp = TempDir::new().unwrap();
    git(tmp.path(), &["init", "-q", "-b", "main", "repo"]);
    let repo = tmp.path().join("repo");

    assert_eq!(git_rev_parse(&repo, "HEAD"), None);
    assert_eq!(wik_rev_parse(&repo, "HEAD"), None);
}

#[test]
fn loop_of_symbolic_refs_is_a_broken_ref() {
    let tmp = TempDir::new().unwrap();
    let repo = example(&tmp);
    let path = repo.join(".git/refs/heads/loop");
    fs::write(&path, "ref: refs/heads/loop\n").unwrap();
    let git_dir = repo.join(".git");
    let database = Database::new(&git_dir, Box::new(Sha1Crate));

    let result = resolve_revision(&git_dir, &database, "loop");

    assert!(matches!(result, Err(Error::BrokenRef { .. })), "{result:?}");
}

#[test]
fn step_on_a_missing_or_wrong_object_fails() {
    let tmp = TempDir::new().unwrap();
    let repo = example(&tmp);
    let git_dir = repo.join(".git");
    let database = Database::new(&git_dir, Box::new(Sha1Crate));
    let tree = git(&repo, &["rev-parse", "HEAD^{tree}"])
        .trim_end()
        .to_string();

    let missing = resolve_revision(&git_dir, &database, &format!("{}~1", "01".repeat(20)));
    let not_a_commit = resolve_revision(&git_dir, &database, &format!("{tree}^0"));

    assert!(
        matches!(missing, Err(Error::MissingObject { .. })),
        "{missing:?}"
    );
    assert!(
        matches!(not_a_commit, Err(Error::BadObject { .. })),
        "{not_a_commit:?}"
    );
}

#[test]
fn files_and_folders_that_are_not_refs_are_unknown() {
    let tmp = TempDir::new().unwrap();
    let repo = example(&tmp);
    let git_dir = repo.join(".git");
    let database = Database::new(&git_dir, Box::new(Sha1Crate));

    // `ORIG_HEAD` exists after the merge. Git reads it wik only reads
    // `HEAD` outside `refs/`.
    for name in ["config", "ORIG_HEAD", "refs/heads", "heads", "../main"] {
        let result = resolve_revision(&git_dir, &database, name);
        assert!(
            matches!(result, Err(Error::UnknownRevision { .. })),
            "{name}: {result:?}"
        );
    }
}
