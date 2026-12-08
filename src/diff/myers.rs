//! Myers diff (1986): the shortest diff found by trying 0 edits then 1
//! then 2 until one reaches the end.
//!
//! Grid: old lines left to right, new lines up to down. Point `(x, y)` means the first
//! `x` old and `y` new lines are done. Right deletes `a[x]`, down inserts
//! `b[y]`, diagonal keeps a line (free and only where `a[x] == b[y]`).
//!
//! - Round `d` makes one edit then slides along diagonals as far as it can.
//! - Diagonals are numbered `k = x - y`. Round `d` reaches `k = -d, -d + 2, ..., d`.
//! - Each diagonal keeps only its furthest point stored as just `x`.
//!
//! Work grows with N x D not N x M like LCS.

use super::{DiffAlgorithm, Edit};

/// Diff by Myers greedy search.
#[derive(Debug, Clone, Copy)]
pub struct Myers;

impl DiffAlgorithm for Myers {
    fn diff(&self, a: &[&[u8]], b: &[&[u8]]) -> Vec<Edit> {
        let trace = search(a, b);
        backtrack(a.len(), b.len(), &trace)
    }
}

/// One round table: the furthest `x` on each diagonal `k` (`y = x - k`).
/// `k` can be negative so it is stored at `k + offset`.
#[derive(Debug, Clone)]
struct Furthest {
    x: Vec<usize>,
    offset: isize,
}

impl Furthest {
    /// Diagonals `-max` to `max`. `max = n + m` is the most edits possible.
    fn new(max: usize) -> Self {
        Self {
            x: vec![0; 2 * max + 1],
            offset: max as isize,
        }
    }

    fn get(&self, k: isize) -> usize {
        self.x[(k + self.offset) as usize]
    }

    fn set(&mut self, k: isize, x: usize) {
        self.x[(k + self.offset) as usize] = x;
    }

    /// Move onto diagonal `k` in round `d` that lands furthest.
    /// On the edges only one move is possible. If both land on the same
    /// point down wins so the deletion comes first like in Git.
    fn best_move(&self, k: isize, d: isize) -> Move {
        if k == -d || (k != d && self.get(k - 1) < self.get(k + 1)) {
            Move::Down
        } else {
            Move::Right
        }
    }
}

/// One edit round makes.
#[derive(Debug, Clone, Copy)]
enum Move {
    /// From diagonal `k + 1` so `x` stays. Inserts a new line.
    Down,
    /// From diagonal `k - 1` so `x` + 1. Deletes an old line.
    Right,
}

/// Runs the rounds until one reaches the corner. Returns the table as it
/// was before each round so `backtrack` can replay the moves.
fn search(a: &[&[u8]], b: &[&[u8]]) -> Vec<Furthest> {
    let (n, m) = (a.len(), b.len());
    let max = n + m; // most edits any diff can need
    let mut furthest = Furthest::new(max);
    let mut trace = Vec::new();

    for d in 0..=max as isize {
        // Snapshot before round `d` changes anything
        trace.push(furthest.clone());

        // Every diagonal round `d` can reach
        for k in (-d..=d).step_by(2) {
            // Round 0 starts at (0, 0). Later rounds make one edit
            let mut x = if d == 0 {
                0
            } else {
                match furthest.best_move(k, d) {
                    Move::Down => furthest.get(k + 1),
                    Move::Right => furthest.get(k - 1) + 1,
                }
            };
            let mut y = (x as isize - k) as usize; // y = x - k

            // Slide while the lines are equal. Outer diagonals may step off
            // the grid - those points never reach the corner first
            while x < n && y < m && a[x] == b[y] {
                x += 1;
                y += 1;
            }
            furthest.set(k, x); // how far diagonal `k` got

            // At (or past) the corner means done
            if x >= n && y >= m {
                return trace;
            }
        }
    }
    trace
}

/// Walks back from the corner round by round and returns the edits in
/// order. Each round: find its start, undo the slide, undo the edit.
fn backtrack(n: usize, m: usize, trace: &[Furthest]) -> Vec<Edit> {
    let mut edits = Vec::new();
    let (mut x, mut y) = (n, m); // start at the corner

    // Rounds 1 and up last first. `furthest` is the table round `d` used
    for (d, furthest) in trace.iter().enumerate().skip(1).rev() {
        let d = d as isize;
        let k = x as isize - y as isize; // the diagonal we are on

        // Same question, same table: the same move the search made
        let step = furthest.best_move(k, d);
        let start_k = match step {
            Move::Down => k + 1,
            Move::Right => k - 1,
        };
        let start_x = furthest.get(start_k);
        let start_y = (start_x as isize - start_k) as usize; // y = x - k

        // Undo the slide. Stops right after the edit
        while x > start_x && y > start_y {
            x -= 1;
            y -= 1;
            edits.push(Edit::Keep { a: x, b: y });
        }

        // Undo the edit
        match step {
            Move::Down => edits.push(Edit::Insert { b: y - 1 }),
            Move::Right => edits.push(Edit::Delete { a: x - 1 }),
        }

        (x, y) = (start_x, start_y); // the end of the previous round
    }

    // Round 0 only slid from (0, 0)
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        edits.push(Edit::Keep { a: x, b: y });
    }

    edits.reverse(); // they were found from the corner backwards
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::Lcs;
    use crate::diff::tests::{assert_valid, changes, chars};

    fn diff(a: &str, b: &str) -> Vec<Edit> {
        let (a, b) = (chars(a), chars(b));
        let edits = Myers.diff(&a, &b);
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
    fn easy_example() {
        // Delete A, keep B, keep C, insert D
        assert_eq!(
            diff("ABC", "BCD"),
            [
                Edit::Delete { a: 0 },
                Edit::Keep { a: 1, b: 0 },
                Edit::Keep { a: 2, b: 1 },
                Edit::Insert { b: 2 },
            ]
        );
    }

    #[test]
    fn example_from_myers_paper() {
        assert_eq!(changes(&diff("ABCABBA", "CBABAC")), 5);
    }

    /// A text of 0 to 12 letters from "abc". With so few letters lines
    /// repeat a lot which is the hard case for a diff
    fn random_text(random: &mut fastrand::Rng) -> String {
        let mut text = String::new();
        for _ in 0..random.usize(..=12) {
            text.push(b"abc"[random.usize(..3)] as char);
        }
        text
    }

    #[test]
    fn as_short_as_lcs_on_random_texts() {
        // The same seed gives the same texts on every run so a failure
        // can be repeated. Myers must find a valid diff exactly as short
        // as LCS does.
        let mut random = fastrand::Rng::with_seed(58);
        for _ in 0..3000 {
            let a = random_text(&mut random);
            let b = random_text(&mut random);
            let (a, b) = (chars(&a), chars(&b));

            let myers = Myers.diff(&a, &b);
            let lcs = Lcs.diff(&a, &b);

            assert_valid(&a, &b, &myers);
            assert_eq!(changes(&myers), changes(&lcs), "{a:?} -> {b:?}");
        }
    }

    #[test]
    fn long_text_with_few_changes() {
        // 20000 lines with 3 changes. LCS would need 400 million cells.
        let a: Vec<String> = (0..20_000).map(|i| format!("line {i}\n")).collect();
        let mut b = a.clone();
        b[10] = "changed\n".to_string();
        b.remove(5_000);
        b.insert(15_000, "new\n".to_string());
        let a: Vec<&[u8]> = a.iter().map(|line| line.as_bytes()).collect();
        let b: Vec<&[u8]> = b.iter().map(|line| line.as_bytes()).collect();

        let edits = Myers.diff(&a, &b);

        assert_valid(&a, &b, &edits);
        assert_eq!(changes(&edits), 4);
    }
}
