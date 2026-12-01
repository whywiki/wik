//! Integration tests for reading objects back checked against the
//! objects real Git writes

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use wik::{Commit, Database, Error, Mode, Object, ObjectId, Sha1Crate, Signature};

use crate::helpers::git;

/// A wik repository in `tmp` with one commit made by Git
fn repository(tmp: &TempDir) -> PathBuf {
    let repo = tmp.path().join("repo");
    wik::init(&repo).expect("failed to init");
    fs::create_dir(repo.join("src")).expect("failed to create src");
    fs::write(repo.join("README.md"), "read me\n").expect("failed to write");
    fs::write(repo.join("src/main.rs"), "fn main() {}\n").expect("failed to write");
    fs::write(repo.join("run.sh"), "echo hi\n").expect("failed to write");
    fs::set_permissions(repo.join("run.sh"), fs::Permissions::from_mode(0o755))
        .expect("failed to chmod");
    symlink("README.md", repo.join("link")).expect("failed to create link");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "first commit"]);
    repo
}

fn database(repo: &Path) -> Database {
    Database::new(&repo.join(".git"), Box::new(Sha1Crate))
}

/// The id Git gives for `name` like `HEAD` or `HEAD:README.md`
fn rev_parse(repo: &Path, name: &str) -> ObjectId {
    git(repo, &["rev-parse", name])
        .trim_end()
        .parse()
        .expect("Git prints a valid id")
}

#[test]
fn reads_blobs() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let id = rev_parse(&repo, "HEAD:README.md");

    let object = database(&repo).load(id).unwrap();

    assert_eq!(object, Object::Blob(b"read me\n".to_vec()));
}

#[test]
fn reads_trees() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let id = rev_parse(&repo, "HEAD^{tree}");

    let Object::Tree(tree) = database(&repo).load(id).unwrap() else {
        panic!("not a tree");
    };

    // The same lines as `git cat-file -p` prints
    let mut lines = String::new();
    for entry in tree.entries() {
        let kind = if entry.mode == Mode::Directory {
            "tree"
        } else {
            "blob"
        };
        let name = str::from_utf8(entry.name.as_bytes()).unwrap();
        lines += &format!("{:0>6} {kind} {}\t{name}\n", entry.mode.as_str(), entry.id);
    }
    assert_eq!(lines, git(&repo, &["cat-file", "-p", &id.to_string()]));
}

#[test]
fn reads_commits() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let id = rev_parse(&repo, "HEAD");

    let object = database(&repo).load(id).unwrap();

    // The identity comes from the test helpers
    let wiki = Signature {
        name: "Wiki".to_string(),
        email: "wiki@example.com".to_string(),
        time: 1_700_000_000,
        offset_minutes: 60,
    };
    let expected = Commit {
        tree: rev_parse(&repo, "HEAD^{tree}"),
        parents: Vec::new(),
        author: wiki.clone(),
        committer: wiki,
        message: "first commit\n".to_string(),
    };
    assert_eq!(object, Object::Commit(expected));
    assert_eq!(object.id(&Sha1Crate), id);
}

#[test]
fn skips_commit_headers_it_does_not_use() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let first = rev_parse(&repo, "HEAD");
    // A commit encoding other than UTF-8 adds `encoding` header
    git(
        &repo,
        &[
            "-c",
            "i18n.commitEncoding=ISO-8859-2",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "second commit",
        ],
    );

    let Object::Commit(commit) = database(&repo).load(rev_parse(&repo, "HEAD")).unwrap() else {
        panic!("not a commit");
    };

    assert_eq!(commit.parents, [first]);
    assert_eq!(commit.message, "second commit\n");
}

#[test]
fn missing_object_is_an_error() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let missing = Object::Blob(b"never stored\n".to_vec()).id(&Sha1Crate);

    let result = database(&repo).load(missing);

    assert!(matches!(result, Err(Error::MissingObject { id }) if id == missing));
}

#[test]
fn tags_are_refused() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    git(&repo, &["tag", "-a", "v1", "-m", "version 1"]);
    let tag = rev_parse(&repo, "v1");

    let result = database(&repo).load(tag);

    assert!(matches!(result, Err(Error::BadObject { .. })));
}

#[test]
fn broken_object_is_an_error() {
    let tmp = TempDir::new().unwrap();
    let repo = repository(&tmp);
    let id = rev_parse(&repo, "HEAD:README.md");
    let hex = id.to_string();
    let path = repo.join(".git/objects").join(&hex[..2]).join(&hex[2..]);

    fs::remove_file(&path).unwrap();
    fs::write(&path, "not zlib").unwrap();

    let result = database(&repo).load(id);

    assert!(matches!(result, Err(Error::BadObject { .. })));
}
