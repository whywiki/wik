//! Integration tests for `wik::unified` checked against
//! `git diff --no-index` on random pairs of files

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;
use wik::{DiffAlgorithm, Histogram, Lcs, Myers, lines, unified};

/// The hunks `git diff --no-index` prints for two files: its output
/// without the four header lines (`diff --git`, `index`, `---`, `+++`).
///
/// `--minimal` asks for a shortest diff and `--no-indent-heuristic` stops
/// Git from moving changes to lines it finds easier to read.
fn git_hunks(old: &Path, new: &Path) -> String {
    let output = Command::new("git")
        .args(["diff", "--no-index", "--minimal", "--no-indent-heuristic"])
        .arg(old)
        .arg(new)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("failed to start git. Is it installed?");
    // Exit code 1 means "the files differ" which is not an error here.
    assert!(
        matches!(output.status.code(), Some(0 | 1)),
        "git diff failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = String::from_utf8(output.stdout).expect("test files are UTF-8");
    match text.find("\n@@ ") {
        Some(start) => text[start + 1..].to_string(),
        None => String::new(),
    }
}

/// Random file: unique lines in different styles so some lines start
/// with a letter (a hint for the hunk header) and some do not.
fn random_file(random: &mut fastrand::Rng) -> Vec<String> {
    let mut file = Vec::new();
    for i in 0..random.usize(0..40) {
        let line = match random.usize(0..4) {
            0 => format!("line {i}"),
            1 => format!("    indented {i}"),
            2 => format!("{i} starts with a number"),
            _ => format!("_name_{i}"),
        };
        file.push(line);
    }
    file
}

/// File after a few random changes. New lines are unique too so the
/// shortest diff is the same for wik and Git and the text can be compared.
fn changed(random: &mut fastrand::Rng, file: &[String], round: usize) -> Vec<String> {
    let mut file = file.to_vec();
    for change in 0..random.usize(0..6) {
        let new = format!("new {round}.{change}");
        if file.is_empty() || random.bool() {
            let at = random.usize(0..=file.len());
            file.insert(at, new);
        } else {
            let at = random.usize(0..file.len());
            if random.bool() {
                file[at] = new;
            } else {
                file.remove(at);
            }
        }
    }
    file
}

/// The text of a file with or without `\n` after the last line.
fn text(file: &[String], last_newline: bool) -> String {
    let mut text = file.join("\n");
    if last_newline && !file.is_empty() {
        text.push('\n');
    }
    text
}

#[test]
fn hunks_match_git_diff() {
    let tmp = TempDir::new().unwrap();
    let (old_path, new_path) = (tmp.path().join("old"), tmp.path().join("new"));
    let mut random = fastrand::Rng::with_seed(58);

    for round in 0..300 {
        let old_file = random_file(&mut random);
        let new_file = changed(&mut random, &old_file, round);
        let old = text(&old_file, random.usize(0..5) > 0);
        let new = text(&new_file, random.usize(0..5) > 0);
        fs::write(&old_path, &old).unwrap();
        fs::write(&new_path, &new).unwrap();

        let expected = git_hunks(&old_path, &new_path);
        let (a, b) = (lines(old.as_bytes()), lines(new.as_bytes()));
        for algorithm in [&Myers as &dyn DiffAlgorithm, &Lcs, &Histogram] {
            let ours = unified(&a, &b, &algorithm.diff(&a, &b));
            assert_eq!(
                String::from_utf8(ours).unwrap(),
                expected,
                "round {round}\nold:\n{old}\nnew:\n{new}"
            );
        }
    }
}
