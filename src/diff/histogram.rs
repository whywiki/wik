//! Histogram diff (JGit (2010), in Git since 1.7.7): diff that chooses
//! which lines to keep by starting from rare lines, so it is easier to read.
//!
//! - Count how often each line appears in the old part (histogram).
//! - Find the anchor: block of equal lines whose rarest line is the
//!   rarest. Ties go to the longer block then to the one found first.
//! - Keep the anchor then do the same above it and below it.
//!
//! Lines like `}` or blank lines appear everywhere so they make poor
//! anchors. Line that appears once makes a good one. The result is often
//! easier to read than Myers but not always the shortest.
//!
//! Rules follow Git's `xdiff/xhistogram.c`.

use std::collections::HashMap;
use std::ops::Range;

use super::{DiffAlgorithm, Edit, Myers};

/// Lines that appear more than this many times in the old part are never
/// used as anchors. If every common line is that common Myers does the
/// part like in Git.
const MAX_COUNT: usize = 64;

/// Diff that keeps the rarest common lines first.
#[derive(Debug, Clone, Copy)]
pub struct Histogram;

impl DiffAlgorithm for Histogram {
    fn diff(&self, a: &[&[u8]], b: &[&[u8]]) -> Vec<Edit> {
        let mut edits = Vec::new();
        diff_part(a, b, 0..a.len(), 0..b.len(), &mut edits);
        edits
    }
}

/// Lines that appear one after another unchanged in both texts: `a[a_start..a_end]`
/// equals `b[b_start..b_end]`. On the Myers grid it is several diagonal moves in a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Block {
    a_start: usize,
    a_end: usize,
    b_start: usize,
    b_end: usize,
}

/// What `find_block` found in one part.
#[derive(Debug, PartialEq, Eq)]
enum Search {
    /// Anchor to keep
    Found(Block),
    /// No line of the new part is in the old part
    NothingInCommon,
    /// Lines in common exist but each appears more than `MAX_COUNT` times
    TooCommon,
}

/// Works out edits that turn the old lines `a[a_part]` into the new
/// lines `b[b_part]` and pushes them onto `edits`.
/// Part is a window into the texts: positions still count from the start
/// of the whole texts.
fn diff_part(
    a: &[&[u8]],
    b: &[&[u8]],
    mut a_part: Range<usize>,
    mut b_part: Range<usize>,
    edits: &mut Vec<Edit>,
) {
    // Each round finds one anchor. The part above it is solved by a new
    // call the part below it by the next round
    loop {
        // Side is empty so nothing can match
        if a_part.is_empty() || b_part.is_empty() {
            change_all(a_part, b_part, edits);
            return;
        }

        match find_block(a, b, a_part.clone(), b_part.clone()) {
            // Nothing to keep
            Search::NothingInCommon => {
                change_all(a_part, b_part, edits);
                return;
            }
            // No line is rare enough to anchor on so Myers keeps what it can
            Search::TooCommon => {
                let part_edits = Myers.diff(&a[a_part.clone()], &b[b_part.clone()]);
                for edit in part_edits {
                    edits.push(match edit {
                        Edit::Keep { a: x, b: y } => Edit::Keep {
                            a: a_part.start + x,
                            b: b_part.start + y,
                        },
                        Edit::Delete { a: x } => Edit::Delete {
                            a: a_part.start + x,
                        },
                        Edit::Insert { b: y } => Edit::Insert {
                            b: b_part.start + y,
                        },
                    });
                }
                return;
            }
            Search::Found(block) => {
                // 1. The part above the anchor
                diff_part(
                    a,
                    b,
                    a_part.start..block.a_start,
                    b_part.start..block.b_start,
                    edits,
                );
                // 2. The anchor itself
                for offset in 0..block.a_end - block.a_start {
                    edits.push(Edit::Keep {
                        a: block.a_start + offset,
                        b: block.b_start + offset,
                    });
                }
                // 3. The part below: the next round starting past the anchor
                a_part.start = block.a_end;
                b_part.start = block.b_end;
            }
        }
    }
}

/// Deletes every line of `a_part` then inserts every line of `b_part`.
fn change_all(a_part: Range<usize>, b_part: Range<usize>, edits: &mut Vec<Edit>) {
    for x in a_part {
        edits.push(Edit::Delete { a: x });
    }
    for y in b_part {
        edits.push(Edit::Insert { b: y });
    }
}

/// Finds the anchor of one part: block with the rarest line in it,
/// then the longest, then the one found first.
fn find_block(a: &[&[u8]], b: &[&[u8]], a_part: Range<usize>, b_part: Range<usize>) -> Search {
    // 1. The histogram: for each line its positions in the old part
    let mut positions: HashMap<&[u8], Vec<usize>> = HashMap::new();
    for x in a_part.clone() {
        positions.entry(a[x]).or_default().push(x);
    }
    // How often the line `a[x]` appears in old part
    let count = |x: usize| positions.get(a[x]).map_or(0, Vec::len);

    // 2. The best block so far. `best_rarest` starts one over the limit
    //    so any line up to the limit can be tried.
    let mut best: Option<Block> = None;
    let mut best_length = 0;
    let mut best_rarest = MAX_COUNT + 1;
    let mut any_common = false; // whether any line is in both parts

    // 3. Go through the new lines of this part `b[b_part]` from top to
    //    bottom and grow block from every match
    let mut y = b_part.start;
    while y < b_part.end {
        // Next new line to try
        let mut next_y = y + 1;

        // `matches`: the positions of this new line in the old part
        if let Some(matches) = positions.get(b[y]) {
            any_common = true;

            // Only line at most as common as the best can start a better
            // block. `<=` gives an equally rare longer block a chance
            if matches.len() <= best_rarest {
                let mut i = 0; // which match we are trying
                while i < matches.len() {
                    // A one-line block at the match
                    let x = matches[i];
                    let mut block = Block {
                        a_start: x,
                        a_end: x + 1,
                        b_start: y,
                        b_end: y + 1,
                    };
                    // How often the block rarest line appears
                    let mut rarest = matches.len();

                    // Grow up while the lines just above are equal
                    while block.a_start > a_part.start
                        && block.b_start > b_part.start
                        && a[block.a_start - 1] == b[block.b_start - 1]
                    {
                        block.a_start -= 1;
                        block.b_start -= 1;
                        rarest = rarest.min(count(block.a_start));
                    }
                    // Grow down while the lines just below are equal
                    while block.a_end < a_part.end
                        && block.b_end < b_part.end
                        && a[block.a_end] == b[block.b_end]
                    {
                        rarest = rarest.min(count(block.a_end));
                        block.a_end += 1;
                        block.b_end += 1;
                    }

                    // Skip the new lines inside the block like Git. It saves time but can
                    // miss a block that pairs them with other old lines
                    next_y = next_y.max(block.b_end);

                    // Longer or rarer wins. Check above keeps a block
                    // from being more common than the best so "longer"
                    // decides between equally rare blocks. One exception as
                    // in Git: once a match makes the best rarer a later
                    // match of the same line can still win by being longer
                    let length = block.a_end - block.a_start;
                    if best_length < length || rarest < best_rarest {
                        best = Some(block);
                        best_length = length;
                        best_rarest = rarest;
                    }

                    // Next match skipping those inside the block. Match there would
                    // pair the lines differently and could grow a better block but like Git
                    // we skip it to save time
                    i += 1;
                    while i < matches.len() && matches[i] < block.a_end {
                        i += 1;
                    }
                }
            }
        }
        y = next_y;
    }

    // 4. What was found. `any_common` tells "nothing in common" apart from
    //    "only lines that are too common"
    if any_common && best_rarest > MAX_COUNT {
        Search::TooCommon
    } else if let Some(block) = best {
        Search::Found(block)
    } else {
        Search::NothingInCommon
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::tests::{assert_valid, changes, chars};
    use crate::diff::{Lcs, lines};

    fn diff(a: &str, b: &str) -> Vec<Edit> {
        let (a, b) = (chars(a), chars(b));
        let edits = Histogram.diff(&a, &b);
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
    fn nothing_in_common_is_deleted_then_inserted() {
        assert_eq!(
            diff("ab", "xy"),
            [
                Edit::Delete { a: 0 },
                Edit::Delete { a: 1 },
                Edit::Insert { b: 0 },
                Edit::Insert { b: 1 },
            ]
        );
    }

    #[test]
    fn lines_up_whole_functions() {
        // `load` is added and `draw` removed. Myers can also keep two `}`
        // and a blank line which is just as short but harder to read
        let old = "fn save() {\n    write();\n}\n\nfn draw() {\n    clear();\n}\n";
        let new = "fn load() {\n    read();\n}\n\nfn save() {\n    write();\n}\n";
        let (a, b) = (lines(old.as_bytes()), lines(new.as_bytes()));

        let edits = Histogram.diff(&a, &b);

        assert_eq!(
            edits,
            [
                Edit::Insert { b: 0 },
                Edit::Insert { b: 1 },
                Edit::Insert { b: 2 },
                Edit::Insert { b: 3 },
                Edit::Keep { a: 0, b: 4 },
                Edit::Keep { a: 1, b: 5 },
                Edit::Keep { a: 2, b: 6 },
                Edit::Delete { a: 3 },
                Edit::Delete { a: 4 },
                Edit::Delete { a: 5 },
                Edit::Delete { a: 6 },
            ]
        );
    }

    #[test]
    fn not_always_the_shortest() {
        // Every line is equally rare so the first match wins: the first
        // `z` of the new text. Myers keeps `x` and `z` instead.
        let edits = diff("xyz", "zwxz");

        assert_eq!(
            edits,
            [
                Edit::Delete { a: 0 },
                Edit::Delete { a: 1 },
                Edit::Keep { a: 2, b: 0 },
                Edit::Insert { b: 1 },
                Edit::Insert { b: 2 },
                Edit::Insert { b: 3 },
            ]
        );
        assert_eq!(changes(&edits), 5);
        assert_eq!(changes(&Myers.diff(&chars("xyz"), &chars("zwxz"))), 3);
    }

    // The rule tests below are the smallest cases where breaking the rule
    // changes the result. Expected edits are what Git chooses

    #[test]
    fn rarer_beats_longer() {
        // `b` appears once and `a` twice. Keeping `b` wins over keeping
        // the longer `aa`
        assert_eq!(
            diff("aab", "baa"),
            [
                Edit::Delete { a: 0 },
                Edit::Delete { a: 1 },
                Edit::Keep { a: 2, b: 0 },
                Edit::Insert { b: 1 },
                Edit::Insert { b: 2 },
            ]
        );
    }

    #[test]
    fn rarer_beats_found_first() {
        // `a` is found first but `b` is rarer
        assert_eq!(
            diff("baa", "ab"),
            [
                Edit::Insert { b: 0 },
                Edit::Keep { a: 0, b: 1 },
                Edit::Delete { a: 1 },
                Edit::Delete { a: 2 },
            ]
        );
    }

    #[test]
    fn longer_wins_when_equally_rare() {
        // `a` alone is found first. `da` is just as rare and longer
        assert_eq!(
            diff("da", "ada"),
            [
                Edit::Insert { b: 0 },
                Edit::Keep { a: 0, b: 1 },
                Edit::Keep { a: 1, b: 2 },
            ]
        );
    }

    #[test]
    fn found_first_wins_a_tie() {
        assert_eq!(
            diff("bb", "b"),
            [Edit::Keep { a: 0, b: 0 }, Edit::Delete { a: 1 }]
        );
    }

    #[test]
    fn blocks_grow_upwards_too() {
        // Last `a` grows up over `b` into `ba` which is longer than
        // the first `a` found
        assert_eq!(
            diff("bba", "aba"),
            [
                Edit::Delete { a: 0 },
                Edit::Insert { b: 0 },
                Edit::Keep { a: 1, b: 1 },
                Edit::Keep { a: 2, b: 2 },
            ]
        );
    }

    #[test]
    fn growing_down_over_a_rare_line_makes_a_block_rarer() {
        // `ba` starts from the common `b` but contains the rare `a` so
        // the lone `a` found later is not rarer
        assert_eq!(
            diff("bab", "baa"),
            [
                Edit::Keep { a: 0, b: 0 },
                Edit::Keep { a: 1, b: 1 },
                Edit::Delete { a: 2 },
                Edit::Insert { b: 2 },
            ]
        );
    }

    #[test]
    fn growing_up_over_a_rare_line_makes_a_block_rarer() {
        // Found by a random search. Smaller cases do not show this rule
        // because a rare line above is usually reached first anyway.
        assert_eq!(
            diff("abacbcccb", "dccbabd"),
            [
                Edit::Insert { b: 0 },
                Edit::Insert { b: 1 },
                Edit::Insert { b: 2 },
                Edit::Insert { b: 3 },
                Edit::Keep { a: 0, b: 4 },
                Edit::Keep { a: 1, b: 5 },
                Edit::Delete { a: 2 },
                Edit::Delete { a: 3 },
                Edit::Delete { a: 4 },
                Edit::Delete { a: 5 },
                Edit::Delete { a: 6 },
                Edit::Delete { a: 7 },
                Edit::Delete { a: 8 },
                Edit::Insert { b: 6 },
            ]
        );
    }

    #[test]
    fn new_lines_inside_block_are_skipped_like_git() {
        // Found by a random search. Trying the third `b` again would pair
        // it with another old `b` and keep different lines than Git.
        assert_eq!(
            diff("bcbcbb", "bcbb"),
            [
                Edit::Keep { a: 0, b: 0 },
                Edit::Keep { a: 1, b: 1 },
                Edit::Keep { a: 2, b: 2 },
                Edit::Delete { a: 3 },
                Edit::Keep { a: 4, b: 3 },
                Edit::Delete { a: 5 },
            ]
        );
    }

    #[test]
    fn matches_inside_block_are_skipped_like_git() {
        // Found by a random search. Trying the old `b`s inside the first
        // block again would keep different lines than Git.
        assert_eq!(
            diff("dbbbbaaab", "aab"),
            [
                Edit::Delete { a: 0 },
                Edit::Delete { a: 1 },
                Edit::Delete { a: 2 },
                Edit::Delete { a: 3 },
                Edit::Delete { a: 4 },
                Edit::Keep { a: 5, b: 0 },
                Edit::Keep { a: 6, b: 1 },
                Edit::Delete { a: 7 },
                Edit::Keep { a: 8, b: 2 },
            ]
        );
    }

    #[test]
    fn lines_seen_more_than_64_times_are_left_to_myers() {
        // Old: 9 `}`, then `x`, then the other `}`. New: only `}`, 4 fewer
        let texts = |copies: usize| {
            let old = "}\n".repeat(9) + "x\n" + &"}\n".repeat(copies - 9);
            let new = "}\n".repeat(copies - 4);
            (old, new)
        };

        // 64 copies: histogram own answer longer than Myers like Git
        let (old, new) = texts(64);
        let (a, b) = (lines(old.as_bytes()), lines(new.as_bytes()));
        let edits = Histogram.diff(&a, &b);
        assert_valid(&a, &b, &edits);
        assert_eq!(changes(&edits), 15);

        // 65 copies: too common so Myers decides like Git
        let (old, new) = texts(65);
        let (a, b) = (lines(old.as_bytes()), lines(new.as_bytes()));
        assert_eq!(Histogram.diff(&a, &b), Myers.diff(&a, &b));

        // The same below a kept line: Myers positions must be moved to
        // where its part starts
        let old = format!("start\nold\n{old}");
        let new = format!("start\nnew\n{new}");
        let (a, b) = (lines(old.as_bytes()), lines(new.as_bytes()));
        let edits = Histogram.diff(&a, &b);
        assert_valid(&a, &b, &edits);
        assert_eq!(edits[0], Edit::Keep { a: 0, b: 0 });
        assert_eq!(changes(&edits), 7);
    }

    /// A text of 0 to 12 letters from "abc", so lines repeat a lot
    fn random_text(random: &mut fastrand::Rng) -> String {
        let mut text = String::new();
        for _ in 0..random.usize(..=12) {
            text.push(b"abc"[random.usize(..3)] as char);
        }
        text
    }

    #[test]
    fn valid_and_never_shorter_than_lcs_on_random_texts() {
        let mut random = fastrand::Rng::with_seed(75);
        for _ in 0..3000 {
            let a = random_text(&mut random);
            let b = random_text(&mut random);
            let (a, b) = (chars(&a), chars(&b));

            let edits = Histogram.diff(&a, &b);

            assert_valid(&a, &b, &edits);
            // LCS is the shortest. Histogram can be longer never shorter
            assert!(
                changes(&edits) >= changes(&Lcs.diff(&a, &b)),
                "{a:?} -> {b:?}"
            );
        }
    }
}
