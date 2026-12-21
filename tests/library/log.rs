//! Integration tests for `wik::log` and its formats checked against
//! `git log` on random histories

use std::collections::{HashMap, HashSet};
use std::path::Path;

use tempfile::TempDir;
use wik::{Database, ObjectId, Order, Sha1Crate, format_commit, format_oneline, log};

use crate::helpers::{commit_tree, git, random_history};

/// wik log of `main` in `order` as full ids
fn wik_log(repo: &Path, order: Order, limit: Option<usize>) -> Vec<String> {
    let database = Database::new(&repo.join(".git"), Box::new(Sha1Crate));
    let start = main_id(repo);
    let ids = log(&database, start, order, limit).expect("wik log failed");
    ids.iter().map(ObjectId::to_string).collect()
}

/// Id `main` points to
fn main_id(repo: &Path) -> ObjectId {
    git(repo, &["rev-parse", "main"])
        .trim_end()
        .parse()
        .expect("git printed an id")
}

/// `git log` of `main` with `options` as one id per line
fn git_log(repo: &Path, options: &[&str]) -> Vec<String> {
    let args = [&["log", "--format=%H"], options, &["main"]].concat();
    git(repo, &args).lines().map(str::to_string).collect()
}

/// wik log of `main` printed in full (`oneline` = `--oneline`)
fn wik_text(repo: &Path, oneline: bool) -> String {
    let database = Database::new(&repo.join(".git"), Box::new(Sha1Crate));
    let ids = log(&database, main_id(repo), Order::Date, None).expect("wik log failed");
    let mut text = String::new();
    for (number, id) in ids.into_iter().enumerate() {
        let commit = database.load_commit(id).expect("a commit");
        if oneline {
            text += &format_oneline(id, &commit);
        } else {
            if number > 0 {
                text += "\n";
            }
            text += &format_commit(id, &commit);
        }
    }
    text
}

/// Example history with committer dates (newest on the left):
///
/// ```text
/// M - E - C - B - A      Sat, Thu, Wed 10:00, Tue, Mon
///  \         /
///   F ---- D             Fri, Wed 14:00
/// ```
///
/// Returns the repository and the message of each commit by its id
fn example(tmp: &TempDir) -> (std::path::PathBuf, HashMap<String, String>) {
    git(tmp.path(), &["init", "-q", "-b", "main", "repo"]);
    let repo = tmp.path().join("repo");
    git(&repo, &["mktree"]);
    let day = |hours: u64| format!("{} +0000", 1_765_101_600 + hours * 3600);

    let mut names = HashMap::new();
    let mut make = |parents: &[&String], name: &str, hours: u64| {
        let parents: Vec<String> = parents.iter().map(|id| id.to_string()).collect();
        let id = commit_tree(&repo, &parents, name, &day(hours), &day(hours));
        names.insert(id.clone(), name.to_string());
        id
    };
    let a = make(&[], "A", 0);
    let b = make(&[&a], "B", 24);
    let c = make(&[&b], "C", 48);
    let d = make(&[&b], "D", 52);
    let e = make(&[&c], "E", 72);
    let f = make(&[&d], "F", 96);
    let m = make(&[&e, &f], "M", 120);
    git(&repo, &["update-ref", "refs/heads/main", &m]);
    (repo, names)
}

#[test]
fn four_orders_of_the_example() {
    let tmp = TempDir::new().unwrap();
    let (repo, names) = example(&tmp);
    let order = |order| -> String {
        let ids = wik_log(&repo, order, None);
        ids.iter().map(|id| names[id].as_str()).collect()
    };

    assert_eq!(order(Order::Date), "MFEDCBA");
    assert_eq!(order(Order::Topo), "MFDECBA");
    assert_eq!(order(Order::Dfs), "MECBAFD");
    assert_eq!(order(Order::Bfs), "MEFCDBA");
}

#[test]
fn date_and_topo_orders_match_git() {
    let tmp = TempDir::new().unwrap();
    let mut random = fastrand::Rng::with_seed(62);

    for round in 0..40 {
        let (repo, _) = random_history(tmp.path(), &format!("repo{round}"), &mut random, 40);

        assert_eq!(
            wik_log(&repo, Order::Date, None),
            git_log(&repo, &[]),
            "round {round}"
        );
        assert_eq!(
            wik_log(&repo, Order::Topo, None),
            git_log(&repo, &["--topo-order"]),
            "round {round}"
        );
        // Limit cuts the same order short
        assert_eq!(
            wik_log(&repo, Order::Date, Some(5)),
            git_log(&repo, &["-n", "5"]),
            "round {round}"
        );
        assert_eq!(
            wik_log(&repo, Order::Topo, Some(7)),
            git_log(&repo, &["--topo-order", "-n", "7"]),
            "round {round}"
        );
    }
}

#[test]
fn printed_logs_match_git() {
    let tmp = TempDir::new().unwrap();
    let mut random = fastrand::Rng::with_seed(63);

    for round in 0..10 {
        let (repo, _) = random_history(tmp.path(), &format!("repo{round}"), &mut random, 30);

        assert_eq!(
            wik_text(&repo, false),
            git(&repo, &["log", "main"]),
            "round {round}"
        );
        assert_eq!(
            wik_text(&repo, true),
            git(&repo, &["log", "--oneline", "main"]),
            "round {round}"
        );
    }
}

#[test]
fn dfs_and_bfs_visit_every_commit_once() {
    let tmp = TempDir::new().unwrap();
    let mut random = fastrand::Rng::with_seed(64);

    for round in 0..20 {
        let (repo, _) = random_history(tmp.path(), &format!("repo{round}"), &mut random, 40);
        let reachable: HashSet<String> = git(&repo, &["rev-list", "main"])
            .lines()
            .map(str::to_string)
            .collect();

        for order in [Order::Dfs, Order::Bfs] {
            let ids = wik_log(&repo, order, None);

            // Every reachable commit, each once, starting at `main`
            assert_eq!(ids.len(), reachable.len(), "round {round}");
            assert_eq!(ids.iter().cloned().collect::<HashSet<_>>(), reachable);
            assert_eq!(ids[0], main_id(&repo).to_string());
        }
    }
}
