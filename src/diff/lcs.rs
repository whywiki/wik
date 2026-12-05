//! The simple diff: longest common subsequence (LCS) found with
//! dynamic programming.

use super::{DiffAlgorithm, Edit};

/// Diff by filling the full LCS table.
#[derive(Debug, Clone, Copy)]
pub struct Lcs;

impl DiffAlgorithm for Lcs {
    fn diff(&self, a: &[&[u8]], b: &[&[u8]]) -> Vec<Edit> {
        let (n, m) = (a.len(), b.len());

        // Part 1: count.
        // `table[i][j]` = how many lines can still be kept from `a[i..]`
        // and `b[j..]` (their LCS length).
        // Row `n` and column `m` mean "end of boths files" and stay 0.
        // Each cell needs the cells after it so fill from the back.
        let mut table = vec![vec![0; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                table[i][j] = if a[i] == b[j] {
                    // Same line: keep it then count the rest after it.
                    table[i + 1][j + 1] + 1
                } else {
                    // Different: skip a[i] or skip b[j] whichever keeps more.
                    table[i + 1][j].max(table[i][j + 1])
                };
            }
        }

        // Part 2: walk from the start following the table to the end
        let mut edits = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && a[i] == b[j] {
                // Same line: keep it
                edits.push(Edit::Keep { a: i, b: j });
                i += 1;
                j += 1;
            } else if i < n && (j == m || table[i + 1][j] >= table[i][j + 1]) {
                // `b` used up or deleting keeps at least as much
                // (ties delete first so "-" lines come before "+")
                edits.push(Edit::Delete { a: i });
                i += 1;
            } else {
                // `a` used up or inserting keeps more
                edits.push(Edit::Insert { b: j });
                j += 1;
            }
        }
        edits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::tests::{assert_valid, changes, chars};

    fn diff(a: &str, b: &str) -> Vec<Edit> {
        let (a, b) = (chars(a), chars(b));
        let edits = Lcs.diff(&a, &b);
        assert_valid(&a, &b, &edits);
        edits
    }

    #[test]
    fn empty_texts_have_no_edits() {
        assert!(diff("", "").is_empty());
    }

    #[test]
    fn equal_texts_keep_every_line() {
        let edits = diff("abc", "abc");

        assert_eq!(changes(&edits), 0);
        assert_eq!(edits.len(), 3);
    }

    #[test]
    fn changed_line_is_deleted_then_inserted() {
        assert_eq!(
            diff("x", "y"),
            [Edit::Delete { a: 0 }, Edit::Insert { b: 0 }]
        );
    }

    #[test]
    fn new_and_removed_lines() {
        assert_eq!(
            diff("", "ab"),
            [Edit::Insert { b: 0 }, Edit::Insert { b: 1 }]
        );
        assert_eq!(
            diff("ab", ""),
            [Edit::Delete { a: 0 }, Edit::Delete { a: 1 }]
        );
    }

    #[test]
    fn known_shortest_diffs() {
        // (old, new, deletions + insertions of the shortest diff)
        let cases = [
            ("abcd", "acbd", 2),
            ("abc", "cab", 2),
            ("kitten", "sitting", 5),
            ("aaa", "aa", 1),
            ("xaxbx", "abab", 5),
            ("a", "bba", 2),
        ];
        for (a, b, expected) in cases {
            assert_eq!(changes(&diff(a, b)), expected, "{a} -> {b}");
        }
    }

    #[test]
    fn example_from_myers_paper() {
        // The LCS of ABCABBA and CBABAC has 4 lines so 3 of the 7 lines
        // are deleted and 2 of the 6 are inserted: 5 changes
        assert_eq!(changes(&diff("ABCABBA", "CBABAC")), 5);
    }
}
