//! `wik log`: list the commits you can reach from one commit.
//!
//! There are four orders:
//! - [`Order::Date`]: newest commit first. This is Git default order.
//! - [`Order::Topo`]: commit always comes before its parents. This is
//!   Git `--topo-order`.
//! - [`Order::Dfs`]: depth-first. Follow the first parent to the end
//!   then go back for the others.
//! - [`Order::Bfs`]: breadth-first. First the parents then the
//!   grandparents and so on.
//!
//! Git does not have DFS or BFS order. wik has them to compare with the
//! other two.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

use crate::{Commit, Database, ObjectId, Result};

/// Order of the commits in a log
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Newest first by committer date like `git log`
    Date,
    /// No parent before its children like `git log --topo-order`
    Topo,
    /// Depth-first: first parent all the way down then the others
    Dfs,
    /// Breadth-first: parents then grandparents and so on
    Bfs,
}

/// Commits reachable from `start` in `order` at most `limit` of
/// them (`None` = all). Each commit comes once.
///
/// # Errors
///
/// Returns the errors of [`Database::load_commit`].
pub fn log(
    database: &Database,
    start: ObjectId,
    order: Order,
    limit: Option<usize>,
) -> Result<Vec<ObjectId>> {
    let limit = limit.unwrap_or(usize::MAX);
    let mut commits = Commits::new(database);
    match order {
        Order::Date => date_order(&mut commits, start, limit),
        Order::Topo => topo_order(&mut commits, start, limit),
        Order::Dfs => dfs_order(&mut commits, start, limit),
        Order::Bfs => bfs_order(&mut commits, start, limit),
    }
}

/// Commits read from the database each only once
struct Commits<'a> {
    database: &'a Database,
    loaded: HashMap<ObjectId, Commit>,
}

impl<'a> Commits<'a> {
    fn new(database: &'a Database) -> Self {
        Commits {
            database,
            loaded: HashMap::new(),
        }
    }

    /// Reads commit `id`
    fn get(&mut self, id: ObjectId) -> Result<&Commit> {
        if !self.loaded.contains_key(&id) {
            let commit = self.database.load_commit(id)?;
            self.loaded.insert(id, commit);
        }
        Ok(&self.loaded[&id])
    }

    /// Parents of commit `id`
    fn parents(&mut self, id: ObjectId) -> Result<Vec<ObjectId>> {
        Ok(self.get(id)?.parents.clone())
    }

    /// When `id` was committed in seconds since 1970
    fn date(&mut self, id: ObjectId) -> Result<i64> {
        Ok(self.get(id)?.committer.time)
    }
}

/// Newest first. Priority queue holds every commit seen but not
/// printed yet. Commits with the same date come out in the order they
/// went in.
fn date_order(commits: &mut Commits, start: ObjectId, limit: usize) -> Result<Vec<ObjectId>> {
    let mut out = Vec::new();
    // Items are (date, Reverse(count), id). Heap pops the largest:
    // newest date first and on equal dates the one queued first.
    let mut queue = BinaryHeap::new();
    let mut seen = HashSet::new();
    let mut count: u64 = 0;

    seen.insert(start);
    queue.push((commits.date(start)?, Reverse(count), start));

    while let Some((_, _, id)) = queue.pop() {
        if out.len() == limit {
            break;
        }
        out.push(id);
        for parent in commits.parents(id)? {
            // Commit goes in the queue only once
            if seen.insert(parent) {
                count += 1;
                queue.push((commits.date(parent)?, Reverse(count), parent));
            }
        }
    }
    Ok(out)
}

/// Kahn algorithm. Commit is ready when all its children are
/// printed. Ready commits wait on a stack so the last one to become
/// ready comes next: branch commits stay together.
fn topo_order(commits: &mut Commits, start: ObjectId, limit: usize) -> Result<Vec<ObjectId>> {
    // 1. Every commit, and how many children each one has
    let all = date_order(commits, start, usize::MAX)?;
    let mut children: HashMap<ObjectId, usize> = HashMap::new();
    for &id in &all {
        children.entry(id).or_insert(0);
        for parent in commits.parents(id)? {
            *children.entry(parent).or_insert(0) += 1;
        }
    }

    // 2. Only `start` has no children so it is the first one ready
    let mut out = Vec::new();
    let mut ready = vec![start];
    while let Some(id) = ready.pop() {
        if out.len() == limit {
            break;
        }
        out.push(id);
        for parent in commits.parents(id)? {
            let waiting = children.entry(parent).or_insert(0);
            *waiting -= 1;
            if *waiting == 0 {
                ready.push(parent);
            }
        }
    }
    Ok(out)
}

/// Depth-first from stack. First parent goes on top so it is
/// followed first. Commit is printed the first time it comes off.
fn dfs_order(commits: &mut Commits, start: ObjectId, limit: usize) -> Result<Vec<ObjectId>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![start];

    while let Some(id) = stack.pop() {
        if out.len() == limit {
            break;
        }
        if !seen.insert(id) {
            continue;
        }
        out.push(id);
        // Pushed last parent first so the first parent comes off first
        for parent in commits.parents(id)?.into_iter().rev() {
            if !seen.contains(&parent) {
                stack.push(parent);
            }
        }
    }
    Ok(out)
}

/// Breadth-first from queue: all parents then all grandparents and
/// so on. Commit goes in the queue only once.
fn bfs_order(commits: &mut Commits, start: ObjectId, limit: usize) -> Result<Vec<ObjectId>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();

    seen.insert(start);
    queue.push_back(start);
    while let Some(id) = queue.pop_front() {
        if out.len() == limit {
            break;
        }
        out.push(id);
        for parent in commits.parents(id)? {
            if seen.insert(parent) {
                queue.push_back(parent);
            }
        }
    }
    Ok(out)
}

/// How `git log` prints commit by default:
///
/// ```text
/// commit <id>
/// Merge: <short id> <short id>      (only for a merge)
/// Author: <name> <<email>>
/// Date:   <date in the author's time zone>
///
///     <each line of the message after 4 spaces>
/// ```
pub fn format_commit(id: ObjectId, commit: &Commit) -> String {
    let mut text = format!("commit {id}\n");
    if commit.parents.len() > 1 {
        text += "Merge:";
        for parent in &commit.parents {
            text += " ";
            text += &parent.short();
        }
        text += "\n";
    }
    let author = &commit.author;
    text += &format!("Author: {} <{}>\n", author.name, author.email);
    text += &format!(
        "Date:   {}\n",
        format_date(author.time, author.offset_minutes)
    );

    let lines = message_lines(&commit.message);
    // An empty message: no blank line after the date either
    if !lines.is_empty() {
        text += "\n";
        for line in lines {
            text += "    ";
            text += &expand_tabs(line);
            text += "\n";
        }
    }
    text
}

/// How `git log --oneline` prints a commit: the short id and the subject.
/// The subject is the first paragraph of the message, on one line.
pub fn format_oneline(id: ObjectId, commit: &Commit) -> String {
    let mut subject = Vec::new();
    for line in message_lines(&commit.message) {
        if line.is_empty() {
            break;
        }
        subject.push(line);
    }
    format!("{} {}\n", id.short(), subject.join(" "))
}

/// Lines of a message without spaces at the end of each line and
/// without blank lines at the start or the end.
fn message_lines(message: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = message.lines().map(str::trim_end).collect();
    while lines.last() == Some(&"") {
        lines.pop();
    }
    let first = lines.iter().position(|line| !line.is_empty());
    match first {
        Some(first) => lines.split_off(first),
        None => Vec::new(),
    }
}

/// Git tab stops in `log`: every 8 columns
const TAB_WIDTH: usize = 8;

/// `line` with each tab replaced by spaces up to the next tab stop
fn expand_tabs(line: &str) -> String {
    let mut out = String::new();
    let mut column = 0;
    for character in line.chars() {
        if character == '\t' {
            let spaces = TAB_WIDTH - column % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            out.push(character);
            column += 1;
        }
    }
    out
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Date as `git log` prints it in its own time zone:
/// `Mon Dec 7 09:05:03 2026 +0530`
fn format_date(time: i64, offset_minutes: i32) -> String {
    let local = time + i64::from(offset_minutes) * 60;
    let days = local.div_euclid(86_400);
    let seconds = local.rem_euclid(86_400);
    let (year, month, day) = civil_date(days);
    // Day 0, 1 January 1970, was  Thursday
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];

    let sign = if offset_minutes < 0 { '-' } else { '+' };
    let zone = offset_minutes.abs();
    format!(
        "{weekday} {} {day} {:02}:{:02}:{:02} {year} {sign}{:02}{:02}",
        MONTHS[month as usize - 1],
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        zone / 60,
        zone % 60
    )
}

/// Year, month (1–12) and day (1–31) of a day counted from
/// 1 January 1970. Howard Hinnant `civil_from_days`: it counts in
/// 400-year cycles of the Gregorian calendar with years starting in
/// March so the leap day is the last day of the year.
fn civil_date(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468; // from 1 March of year 0
    let era = days.div_euclid(146_097); // 400-year cycles
    let day_of_era = days.rem_euclid(146_097); // 0 to 146096
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153; // 0 = March
    let day = (day_of_year - (153 * month_from_march + 2) / 5 + 1) as u32;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Signature;

    /// Commit by `Wiki` at `time` in time zone `offset_minutes` with
    /// `parents` and `message`
    fn commit(parents: Vec<ObjectId>, message: &str) -> Commit {
        let signature = Signature {
            name: "Wiki Test".to_string(),
            email: "w@e.com".to_string(),
            time: 1_796_614_503,
            offset_minutes: 330,
        };
        Commit {
            tree: id(0),
            parents,
            author: signature.clone(),
            committer: signature,
            message: message.to_string(),
        }
    }

    /// Id made of one repeated byte
    fn id(byte: u8) -> ObjectId {
        ObjectId::Sha1([byte; 20])
    }

    // Expected dates printed by `git log` for the same timestamps

    #[test]
    fn dates_are_printed_in_their_own_time_zone() {
        assert_eq!(
            format_date(1_796_614_503, 330),
            "Mon Dec 7 09:05:03 2026 +0530"
        );
        assert_eq!(
            format_date(1_769_932_799, -480),
            "Sat Jan 31 23:59:59 2026 -0800"
        );
        assert_eq!(
            format_date(1_700_000_000, 60),
            "Tue Nov 14 23:13:20 2023 +0100"
        );
    }

    #[test]
    fn calendar_edges() {
        assert_eq!(format_date(0, 0), "Thu Jan 1 00:00:00 1970 +0000");
        // Leap day and the day after it
        assert_eq!(
            format_date(1_709_164_800, 0),
            "Thu Feb 29 00:00:00 2024 +0000"
        );
        assert_eq!(
            format_date(1_709_251_200, 0),
            "Fri Mar 1 00:00:00 2024 +0000"
        );
        // 2000 was a leap year 2100 will not be
        assert_eq!(
            format_date(951_782_400, 0),
            "Tue Feb 29 00:00:00 2000 +0000"
        );
        assert_eq!(
            format_date(4_107_542_400, 0),
            "Mon Mar 1 00:00:00 2100 +0000"
        );
        // Time zone that moves the date back a day
        assert_eq!(format_date(0, -60), "Wed Dec 31 23:00:00 1969 -0100");
    }

    #[test]
    fn message_lines_are_indented_and_trimmed() {
        let message = "\n\nfirst line\nsecond  \n\n  indented\ttab\n\n\n";

        assert_eq!(
            format_commit(id(1), &commit(vec![id(2)], message)),
            format!(
                "commit {}\nAuthor: Wiki Test <w@e.com>\nDate:   Mon Dec 7 09:05:03 2026 +0530\n\n    first line\n    second\n    \n      indented      tab\n",
                id(1)
            )
        );
    }

    #[test]
    fn merge_lists_its_parents() {
        let text = format_commit(id(1), &commit(vec![id(2), id(3)], "merge\n"));

        assert!(text.starts_with(&format!(
            "commit {}\nMerge: 0202020 0303030\nAuthor:",
            id(1)
        )));
    }

    #[test]
    fn empty_message_has_no_blank_line() {
        assert!(format_commit(id(1), &commit(vec![], "")).ends_with("+0530\n"));
    }

    #[test]
    fn oneline_joins_the_first_paragraph() {
        let message = "first line\nsecond line\n\nbody\n";

        assert_eq!(
            format_oneline(id(1), &commit(vec![], message)),
            "0101010 first line second line\n"
        );
        // Tabs stay as they are and empty subject keeps the space
        assert_eq!(
            format_oneline(id(1), &commit(vec![], "a\tb")),
            "0101010 a\tb\n"
        );
        assert_eq!(format_oneline(id(1), &commit(vec![], "")), "0101010 \n");
    }

    #[test]
    fn tabs_go_to_the_next_stop_of_8() {
        assert_eq!(expand_tabs("tab\there"), "tab     here");
        assert_eq!(expand_tabs("  lead\tx"), "  lead  x");
        assert_eq!(expand_tabs("\t"), "        ");
        assert_eq!(expand_tabs("12345678\tx"), "12345678        x");
    }
}
