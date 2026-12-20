//! Revision names: ways to name commit on the command line.
//!
//! - full id: `1a2b…` (40 hex characters)
//! - ref: `HEAD`, `main`, `heads/main`, `refs/heads/main`, tag,
//!   remote like `origin/main`, `origin` for `refs/remotes/origin/HEAD`
//! - then any number of steps read from left to right:
//!   - `~n`: the first parent, `n` times (`~` alone is `~1`)
//!   - `^n`: the `n`-th parent (`^` alone is `^1`, `^0` is commit)
//!
//! `HEAD~2` is the grandparent and `HEAD^2` the second parent of a
//! merge.

use std::path::Path;

use crate::refs::is_safe_ref_name;
use crate::{Database, Error, ObjectId, Refs, Result};

/// Where Git looks for short ref name in order. `{}` is the name.
/// First that exists wins so tag wins over branch with the
/// same name.
const REF_RULES: [&str; 6] = [
    "{}",
    "refs/{}",
    "refs/tags/{}",
    "refs/heads/{}",
    "refs/remotes/{}",
    "refs/remotes/{}/HEAD",
];

/// Id that the revision `name` points to.
///
/// # Errors
///
/// Returns [`Error::UnknownRevision`] if the name or one of its steps
/// points to nothing (like `HEAD^3` on commit with two parents). Step
/// on an object that is not commit gives the errors of
/// [`Database::load_commit`].
pub fn resolve_revision(git_dir: &Path, database: &Database, name: &str) -> Result<ObjectId> {
    let unknown = || Error::UnknownRevision {
        name: name.to_string(),
    };

    // 1. Everything before the first `~` or `^`. Ref names
    //    cannot contain those characters
    let split = name.find(['~', '^']).unwrap_or(name.len());
    let (start, mut steps) = name.split_at(split);
    let Some(mut id) = start_id(git_dir, start)? else {
        return Err(unknown());
    };

    // 2. Steps from left to right
    while let Some(kind) = steps.chars().next() {
        let rest = &steps[kind.len_utf8()..];
        let digits = rest
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(rest.len());

        // No number means 1
        let n = match &rest[..digits] {
            "" => 1,
            number => number.parse().map_err(|_| unknown())?,
        };

        // Every step needs commit even `^0`
        let commit = database.load_commit(id)?;
        let next = match kind {
            '~' => first_parent_steps(database, id, n)?,
            '^' if n == 0 => Some(id),
            '^' => commit.parents.get(n - 1).copied(),
            // Something other than `~` or `^` after a number
            _ => None,
        };
        id = next.ok_or_else(unknown)?;
        steps = &rest[digits..];
    }
    Ok(id)
}

/// Id that the first part of a revision name points to like
/// `main` in `main~2`. `None` if nothing has that name.
fn start_id(git_dir: &Path, start: &str) -> Result<Option<ObjectId>> {
    // Full id is used as it is even if the object is
    // missing. Steps after it then fail when they read the commit.
    if let Ok(id) = start.parse() {
        return Ok(Some(id));
    }

    let refs = Refs::new(git_dir)?;
    for rule in REF_RULES {
        let candidate = rule.replace("{}", start);

        // Names outside `refs/` (other than `HEAD`) and names with `..`
        // or empty parts are never looked up
        if candidate != "HEAD" && !is_safe_ref_name(&candidate) {
            continue;
        }

        if let Some(id) = refs.resolve(&candidate)? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// Follows first parent `n` times from `id`. `None` if a commit on
/// the way has no parent.
fn first_parent_steps(database: &Database, mut id: ObjectId, n: usize) -> Result<Option<ObjectId>> {
    for _ in 0..n {
        match database.load_commit(id)?.parents.first() {
            Some(&parent) => id = parent,
            None => return Ok(None),
        }
    }
    Ok(Some(id))
}
