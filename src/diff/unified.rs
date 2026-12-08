//! Unified diff output like `git diff` prints it.
//!
//! Only the changed parts are shown as "hunks": each change with up to 3
//! unchanged lines before and after it. Changes close enough for their
//! unchanged lines to touch share one hunk. Each line starts with ` `
//! (unchanged), `-` (only in the old text) or `+` (only in the new text).

use std::ops::Range;

use super::Edit;

/// Number of unchanged lines shown before and after each change.
const CONTEXT: usize = 3;

/// Longest hint after a hunk header in bytes, as in Git.
const FUNCTION_LINE_LENGTH: usize = 80;

/// The hunks of the diff from `a` to `b` in unified format. `edits` come
/// from a [`DiffAlgorithm`](super::DiffAlgorithm) run on `a` and `b`.
///
/// Only the hunks are written not the `---` and `+++` lines above them.
/// Two equal texts give no output.
pub fn unified(a: &[&[u8]], b: &[&[u8]], edits: &[Edit]) -> Vec<u8> {
    let mut out = Vec::new();
    for hunk in hunks(edits) {
        write_hunk(&mut out, a, b, &edits[hunk]);
    }
    out
}

/// Groups the changes in `edits` into hunks. Each hunk is a range of
/// `edits`: its changes plus up to `CONTEXT` kept lines on each side.
fn hunks(edits: &[Edit]) -> Vec<Range<usize>> {
    let mut hunks: Vec<Range<usize>> = Vec::new();

    for (index, edit) in edits.iter().enumerate() {
        if matches!(edit, Edit::Keep { .. }) {
            continue;
        }

        // stops at smallest value type can hold (for usize its 0)
        let start = index.saturating_sub(CONTEXT);
        let end = (index + 1 + CONTEXT).min(edits.len());

        // If this change context touches the last hunk they join. That
        // happens when at most 2 x CONTEXT kept lines are between them.
        match hunks.last_mut() {
            Some(last) if start <= last.end => last.end = end,
            _ => hunks.push(start..end),
        }
    }
    hunks
}

/// Writes one hunk: its `@@` header then its lines.
fn write_hunk(out: &mut Vec<u8>, a: &[&[u8]], b: &[&[u8]], hunk: &[Edit]) {
    // Where the hunk starts in each text counted from 0. A hunk starts
    // with a kept line unless it starts at the very top.
    let (a_start, b_start) = match hunk.first() {
        Some(&Edit::Keep { a, b }) => (a, b),
        _ => (0, 0),
    };

    let mut a_count = 0;
    let mut b_count = 0;
    for edit in hunk {
        match edit {
            Edit::Keep { .. } => {
                a_count += 1;
                b_count += 1;
            }
            Edit::Delete { .. } => a_count += 1,
            Edit::Insert { .. } => b_count += 1,
        }
    }

    out.extend_from_slice(b"@@ -");
    out.extend_from_slice(range(a_start, a_count).as_bytes());
    out.extend_from_slice(b" +");
    out.extend_from_slice(range(b_start, b_count).as_bytes());
    out.extend_from_slice(b" @@");
    if let Some(line) = function_line(a, a_start) {
        out.push(b' ');
        out.extend_from_slice(line);
    }
    out.push(b'\n');

    // Changes next to each other are written as all their deletions then
    // all their insertions, like in Git.
    let mut deleted = Vec::new();
    let mut inserted = Vec::new();
    for edit in hunk {
        match *edit {
            Edit::Delete { a: x } => deleted.push(a[x]),
            Edit::Insert { b: y } => inserted.push(b[y]),
            Edit::Keep { a: x, .. } => {
                write_changes(out, &mut deleted, &mut inserted);
                write_line(out, b' ', a[x]);
            }
        }
    }
    write_changes(out, &mut deleted, &mut inserted);
}

/// Range for a hunk header: first line counted from 1 and the
/// number of lines. The number is left out when it is 1. With no lines,
/// the line before the hunk is named so `0` means "before the first".
fn range(start: usize, count: usize) -> String {
    match count {
        0 => format!("{start},0"),
        1 => format!("{}", start + 1),
        _ => format!("{},{count}", start + 1),
    }
}

/// Hint Git writes after a hunk header: the nearest line above the
/// hunk in the old text that starts with a letter, `_` or `$`. In code
/// that is often the start of the function the hunk is in.
fn function_line<'a>(a: &[&'a [u8]], before: usize) -> Option<&'a [u8]> {
    for line in a[..before].iter().rev() {
        if let Some(&first) = line.first()
            && (first.is_ascii_alphabetic() || first == b'_' || first == b'$')
        {
            let cut = &line[..line.len().min(FUNCTION_LINE_LENGTH)];
            return Some(cut.trim_ascii_end());
        }
    }
    None
}

/// Writes the waiting deletions, then the waiting insertions, and empties
/// both lists.
fn write_changes(out: &mut Vec<u8>, deleted: &mut Vec<&[u8]>, inserted: &mut Vec<&[u8]>) {
    for line in deleted.drain(..) {
        write_line(out, b'-', line);
    }
    for line in inserted.drain(..) {
        write_line(out, b'+', line);
    }
}

/// Writes one line after its `prefix`. A line without `\n` is the last
/// line of a text that does not end with one, so Git marker follows it.
fn write_line(out: &mut Vec<u8>, prefix: u8, line: &[u8]) {
    out.push(prefix);
    out.extend_from_slice(line);
    if !line.ends_with(b"\n") {
        out.extend_from_slice(b"\n\\ No newline at end of file\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{DiffAlgorithm, Myers, lines};

    /// The unified diff of two texts as a string
    fn diff(a: &str, b: &str) -> String {
        let (a, b) = (lines(a.as_bytes()), lines(b.as_bytes()));
        let edits = Myers.diff(&a, &b);
        String::from_utf8(unified(&a, &b, &edits)).unwrap()
    }

    /// Lines `1` to `n` one number per line with the lines in `changed`
    /// (counted from 1) replaced by new text.
    fn numbers(n: usize, changed: &[(usize, &str)]) -> String {
        let mut text = String::new();
        for i in 1..=n {
            let mut line = i.to_string();
            for &(number, new) in changed {
                if number == i {
                    line = new.to_string();
                }
            }
            text += &line;
            text += "\n";
        }
        text
    }

    #[test]
    fn equal_texts_have_no_hunks() {
        assert_eq!(diff("a\nb\n", "a\nb\n"), "");
    }

    #[test]
    fn change_with_context_on_both_sides() {
        let old = numbers(9, &[]);
        let new = numbers(9, &[(5, "five")]);

        assert_eq!(
            diff(&old, &new),
            "@@ -2,7 +2,7 @@\n 2\n 3\n 4\n-5\n+five\n 6\n 7\n 8\n"
        );
    }

    #[test]
    fn changes_join_when_at_most_six_lines_apart() {
        let old = numbers(30, &[]);
        // Lines 5 and 12 change: 6 unchanged lines between them
        let near = numbers(30, &[(5, "X"), (12, "Y")]);
        // Lines 5 and 13 change: 7 unchanged lines between them
        let far = numbers(30, &[(5, "X"), (13, "Y")]);

        assert_eq!(diff(&old, &near).matches("@@ -").count(), 1);
        assert_eq!(diff(&old, &far).matches("@@ -").count(), 2);
    }

    #[test]
    fn counts_of_one_and_zero() {
        // One line each: the count is left out.
        assert_eq!(diff("a\n", "b\n"), "@@ -1 +1 @@\n-a\n+b\n");
        // New text: no old lines, so the old side is `0,0`.
        assert_eq!(diff("", "a\nb\n"), "@@ -0,0 +1,2 @@\n+a\n+b\n");
    }

    #[test]
    fn missing_newline_is_marked() {
        assert_eq!(
            diff("last", "last\n"),
            "@@ -1 +1 @@\n-last\n\\ No newline at end of file\n+last\n"
        );
    }

    #[test]
    fn hint_is_the_nearest_line_starting_with_a_letter() {
        let old = "fn first() {\n  1\n  2\n  3\n  4\n  5\n}\n";
        let new = old.replace("  5\n", "  five\n");

        assert_eq!(
            diff(old, &new),
            "@@ -3,5 +3,5 @@ fn first() {\n   2\n   3\n   4\n-  5\n+  five\n }\n"
        );
    }
}
