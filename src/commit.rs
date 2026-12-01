//! Making a commit of the index.
//!
//! It joins the pieces from the earlier steps:
//! 1. The index gives the tree
//! 2. `Refs` tells which commit `HEAD` is on
//! 3. `store_commit` stores the new commit
//! 4. `update_ref` moves the branch to it

use std::path::Path;

use crate::tree_builder::store_tree;
use crate::{Commit, Database, Error, Head, Index, ObjectId, Refs, Result, Signature};

/// What [`commit`] did
#[derive(Debug)]
pub struct CommitOutcome {
    /// New commit
    pub id: ObjectId,
    /// What `HEAD` pointed to
    pub head: Head,
    /// Is this is a root commit: the first one with no parent
    pub root: bool,
}

/// Commits the files in the index of the repository in `git_dir`. Parent
/// is the commit that `HEAD` is on and the branch (or a detached `HEAD`)
/// moves to the new commit.
///
/// The message is stored as it is so the caller adds the newline at the
/// end.
///
/// # Errors
///
/// Returns [`Error::EmptyMessage`] if the message is only whitespace
/// [`Error::RefChanged`] if someone else moved the branch while we were
/// working, the errors of [`Index`] and [`Refs`] and
/// [`Error::NothingToCommit`] for a first commit with an empty index.
pub fn commit(
    git_dir: &Path,
    database: &Database,
    author: Signature,
    committer: Signature,
    message: String,
) -> Result<CommitOutcome> {
    if message.trim().is_empty() {
        return Err(Error::EmptyMessage);
    }

    // Read where we are before storing anything. This stops early in
    // a repository with reftable or when `HEAD` is broken.
    let refs = Refs::new(git_dir)?;
    let head = refs.read_head()?;
    let parent = refs.read_ref(head.ref_name())?;

    // The tree is made from the index
    let index = Index::read(&git_dir.join("index"), database.hasher())?;

    // First commit with nothing in it is refused
    if parent.is_none() && index.entries().next().is_none() {
        return Err(Error::NothingToCommit);
    }

    // Get files from the index
    let mut files = Vec::new();
    for entry in index.entries() {
        files.push((entry.path.clone(), entry.mode, entry.id));
    }
    // Store the tree for new files
    let tree = store_tree(files, database)?;

    // Commit that changes nothing is refused
    if let Some(parent) = parent
        && database.load_commit(parent)?.tree == tree
    {
        return Err(Error::NoChanges);
    }

    let parents = match parent {
        Some(id) => vec![id],
        None => Vec::new(),
    };

    let id = database.store_commit(Commit {
        tree,
        parents,
        author,
        committer,
        message,
    })?;

    // Moves the branch only if it is still at `parent` (see `update_ref`)
    refs.update_ref(head.ref_name(), id, parent)?;

    Ok(CommitOutcome {
        id,
        head,
        root: parent.is_none(),
    })
}
