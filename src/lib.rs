//! wik: git compatible Version Control System

mod add;
mod commit;
mod database;
mod diff;
mod error;
mod hash;
mod identity;
mod index;
mod lockfile;
mod log;
mod object;
mod patch;
mod refs;
mod repository;
mod revision;
mod status;
mod tree_builder;
mod workspace;

pub use add::{add, repo_path};
pub use commit::{CommitOutcome, commit};
pub use database::Database;
pub use diff::{DiffAlgorithm, Edit, Histogram, Lcs, Myers, lines, unified};
pub use error::{Error, Result};
pub use hash::{HashAlgorithm, Sha1Crate, Sha1Own};
pub use identity::{Time, author_and_committer, now, parse_date};
pub use index::{Index, IndexEntry, Stat};
pub use lockfile::Lockfile;
pub use log::{Order, format_commit, format_oneline, log};
pub use object::{Commit, Entry, Mode, Object, ObjectId, Signature, Tree, hash_file};
pub use patch::{FileChange, FileVersion, diff_no_index, diff_staged, diff_unstaged, patch};
pub use refs::{Head, Refs};
pub use repository::{InitOutcome, find_git_dir, init};
pub use revision::resolve_revision;
pub use status::{Change, FileStatus, Status, status};
pub use workspace::snapshot;
