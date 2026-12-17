//! Integration tests for `wik::diff_unstaged`, `wik::diff_staged` and
//! `wik::patch` checked against `git diff` after random changes

use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use tempfile::TempDir;
use wik::{Database, DiffAlgorithm, Histogram, Lcs, Myers, Sha1Crate};

use crate::helpers::git;

/// `git diff` with the options that make it comparable with wik:
/// - `--no-renames`: wik does not look for renamed files
/// - `--minimal`: a shortest diff like wik
/// - `--no-indent-heuristic`: Git does not move changes to lines it
///   finds easier to read
const GIT_DIFF: [&str; 4] = ["diff", "--no-renames", "--minimal", "--no-indent-heuristic"];

/// Paths the random changes use. Chance decides what each one is: a
/// text file, an executable, a binary file, a link or nothing.
const PATHS: [&str; 8] = [
    "top.txt",
    // Git puts a tab after a name with a space in `---` and `+++` lines
    "with space.txt",
    // File next to a folder with almost the same name: `.` sorts
    // before `/` so `dir.txt` comes before `dir/...`
    "dir.txt",
    "dir/one.txt",
    "dir/sub/two.txt",
    "other",
    "another",
    // The only path that can also become a folder
    BECOMES_FOLDER,
];

/// Path that can become a folder with a file in it
const BECOMES_FOLDER: &str = "becomes-folder";

/// Makes random files. Every line it writes is new so there is only one
/// shortest diff and wik and Git must print the same text
struct Files {
    random: fastrand::Rng,
    /// Number of lines made so far
    lines: usize,
}

impl Files {
    /// Line never made before in one of four styles so some lines
    /// start with a letter (a hint for the hunk header) and some do not.
    fn new_line(&mut self) -> String {
        self.lines += 1;
        let n = self.lines;
        match self.random.usize(0..4) {
            0 => format!("line {n}"),
            1 => format!("    indented {n}"),
            2 => format!("{n} starts with a number"),
            _ => format!("_name_{n}"),
        }
    }

    /// Makes one random change to the file at `path` in `repo`
    fn change(&mut self, repo: &Path, path: &str) {
        let full_path = repo.join(path);
        match self.random.usize(0..7) {
            // Edit the text or write new text if it is not a text file
            0 | 1 => {
                let mut old = text_lines(&full_path);

                // New text file gets up to 30 lines so hunks can start
                // further down and get a hint
                if old.is_empty() {
                    for _ in 0..self.random.usize(0..30) {
                        old.push(self.new_line());
                    }
                }

                let new = self.edited(old);
                let text = self.text(&new);

                write(&full_path, text.as_bytes());
            }
            // Remove file
            2 => remove(&full_path),
            // Make it executable or not executable
            3 => {
                if let Ok(metadata) = fs::symlink_metadata(&full_path)
                    && metadata.is_file()
                {
                    let mode = metadata.permissions().mode() ^ 0o111;
                    fs::set_permissions(&full_path, fs::Permissions::from_mode(mode))
                        .expect("failed to change the mode");
                }
            }
            // Replace file with a symbolic link
            4 => {
                remove(&full_path);
                create_parent(&full_path);
                symlink(format!("target {}", self.new_line()), &full_path)
                    .expect("failed to make a link");
            }
            // Turn to binary
            5 => {
                let data = format!("binary\0{}\n", self.new_line());
                write(&full_path, data.as_bytes());
            }
            // path becomes a folder
            _ if path == BECOMES_FOLDER => {
                let line = self.new_line();
                write(&full_path.join("y"), line.as_bytes());
            }
            _ => {}
        }
    }

    /// `lines` after up to 5 random insertions, replacements and deletions.
    fn edited(&mut self, mut lines: Vec<String>) -> Vec<String> {
        for _ in 0..self.random.usize(0..6) {
            let new = self.new_line();
            if lines.is_empty() || self.random.bool() {
                let at = self.random.usize(0..=lines.len());
                lines.insert(at, new);
            } else {
                let at = self.random.usize(0..lines.len());
                if self.random.bool() {
                    lines[at] = new;
                } else {
                    lines.remove(at);
                }
            }
        }
        lines
    }

    /// The text of `lines`. About 1 in 5 has no `\n` after the last line.
    fn text(&mut self, lines: &[String]) -> String {
        let mut text = lines.join("\n");
        if !lines.is_empty() && self.random.usize(0..5) > 0 {
            text.push('\n');
        }
        text
    }
}

/// The lines of the text file at `path`. Empty if it is not a text file.
fn text_lines(path: &Path) -> Vec<String> {
    let is_file = fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file());
    if !is_file {
        return Vec::new();
    }
    match String::from_utf8(fs::read(path).expect("failed to read")) {
        Ok(text) if !text.contains('\0') => text.lines().map(String::from).collect(),
        _ => Vec::new(),
    }
}

/// Removes the file, link or folder at `path`, if there is one
fn remove(path: &Path) {
    let result = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) => Err(err),
    };

    // `NotADirectory`: a file is where a folder above `path` would be
    if let Err(err) = result {
        assert!(
            matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ),
            "failed to remove {}: {err}",
            path.display()
        );
    }
}

/// Creates the folders above `path`. Removes a file that is in the way.
fn create_parent(path: &Path) {
    let parent = path.parent().expect("the path has a folder above it");
    if fs::symlink_metadata(parent).is_ok_and(|metadata| !metadata.is_dir()) {
        remove(parent);
    }
    fs::create_dir_all(parent).expect("failed to create folders");
}

/// Writes a new file at `path` in place of whatever was there.
fn write(path: &Path, data: &[u8]) {
    remove(path);
    create_parent(path);
    fs::write(path, data).expect("failed to write");
}

/// Checks that wik prints exactly what `git diff` and
/// `git diff --cached` print in `repo` with both algorithms.
fn assert_same_as_git(repo: &Path, round: usize) {
    let git_dir = repo.join(".git");
    let database = Database::new(&git_dir, Box::new(Sha1Crate));
    // wik runs first so it reads the index before Git might refresh it
    let unstaged = wik::diff_unstaged(repo, &git_dir, &database).expect("wik diff failed");
    let staged = wik::diff_staged(&git_dir, &database).expect("wik diff --cached failed");

    let git_unstaged = git(repo, &GIT_DIFF);
    let git_staged = git(repo, &[&GIT_DIFF[..], &["--cached"]].concat());

    for algorithm in [&Myers as &dyn DiffAlgorithm, &Lcs, &Histogram] {
        let ours = String::from_utf8(wik::patch(&unstaged, algorithm)).expect("not UTF-8");
        assert_eq!(ours, git_unstaged, "git diff, round {round}");

        let ours = String::from_utf8(wik::patch(&staged, algorithm)).expect("not UTF-8");
        assert_eq!(ours, git_staged, "git diff --cached, round {round}");
    }
}

#[test]
fn diffs_match_git_diff() {
    let tmp = TempDir::new().unwrap();
    let mut files = Files {
        random: fastrand::Rng::with_seed(22),
        lines: 0,
    };

    for round in 0..100 {
        let name = format!("repo{round}");
        git(tmp.path(), &["init", "-q", "-b", "main", &name]);
        let repo = tmp.path().join(name);

        // 1. Random files. Most rounds commit them some stay before
        //    the first commit.
        for path in PATHS {
            files.change(&repo, path);
        }

        git(&repo, &["add", "-A"]);
        if files.random.usize(0..5) > 0 {
            git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
        }

        // 2. Changes that are added: `git diff --cached` shows them
        for path in PATHS {
            files.change(&repo, path);
        }

        git(&repo, &["add", "-A"]);

        // 3. Changes that are not added: `git diff` shows them.
        for path in PATHS {
            files.change(&repo, path);
        }

        assert_same_as_git(&repo, round);
    }
}
