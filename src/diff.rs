//! Diff: steps that turn one list of lines into another.
//!
//! Diff is a list of edits: keep a line, delete a line from the old text
//! or insert a line from the new text. A good diff keeps as many lines as
//! possible.

mod histogram;
mod lcs;
mod myers;
mod unified;

pub use histogram::Histogram;
pub use lcs::Lcs;
pub use myers::Myers;
pub use unified::unified;

/// One step of a diff. `a` and `b` are line positions counted from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Line `a` of old text is line `b` of new text
    Keep {
        /// Line in the old text
        a: usize,
        /// Line in the new text
        b: usize,
    },
    /// Line `a` of old text is removed
    Delete {
        /// Line in the old text
        a: usize,
    },
    /// Line `b` of new text is added
    Insert {
        /// Line in the new text
        b: usize,
    },
}

/// Way to compute a diff like LCS or Myers.
pub trait DiffAlgorithm {
    /// Edits that turn `a` into `b` in order: every line of `a` is
    /// kept or deleted once every line of `b` is kept or inserted once.
    fn diff(&self, a: &[&[u8]], b: &[&[u8]]) -> Vec<Edit>;
}

/// Splits `text` into lines. Each line keeps its `\n`, so a last line
/// without one is different from the same line with one, like in Git.
pub fn lines(text: &[u8]) -> Vec<&[u8]> {
    text.split_inclusive(|&byte| byte == b'\n').collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Lines from a short string one character per line
    pub(crate) fn chars(text: &str) -> Vec<&[u8]> {
        text.as_bytes().chunks(1).collect()
    }

    /// Checks that `edits` really turn `a` into `b`: every line of `a` is
    /// kept or deleted in order every line of `b` is kept or inserted in
    /// order and kept lines are equal.
    pub(crate) fn assert_valid(a: &[&[u8]], b: &[&[u8]], edits: &[Edit]) {
        let (mut i, mut j) = (0, 0);
        for &edit in edits {
            match edit {
                Edit::Keep { a: x, b: y } => {
                    assert_eq!((x, y), (i, j), "a kept line is out of order");
                    assert_eq!(a[x], b[y], "a kept line is not equal");
                    i += 1;
                    j += 1;
                }
                Edit::Delete { a: x } => {
                    assert_eq!(x, i, "a deleted line is out of order");
                    i += 1;
                }
                Edit::Insert { b: y } => {
                    assert_eq!(y, j, "an inserted line is out of order");
                    j += 1;
                }
            }
        }
        assert_eq!((i, j), (a.len(), b.len()), "not every line was used");
    }

    /// The number of deletions and insertions
    pub(crate) fn changes(edits: &[Edit]) -> usize {
        let mut count = 0;
        for edit in edits {
            if !matches!(edit, Edit::Keep { .. }) {
                count += 1;
            }
        }
        count
    }

    #[test]
    fn lines_keep_their_newline() {
        assert_eq!(lines(b"a\nb\n"), [&b"a\n"[..], b"b\n"]);
        assert_eq!(lines(b"a\nb"), [&b"a\n"[..], b"b"]);
        assert_eq!(lines(b"\n\n"), [&b"\n"[..], b"\n"]);
        assert!(lines(b"").is_empty());
    }
}
