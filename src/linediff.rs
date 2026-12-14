//! A line diff of two texts, for showing a proposed change (see
//! `app::review`). git compares files; a proposal is about a document's
//! text, which may not be saved, so the editor compares the lines itself.
//!
//! This is Myers' diff ("An O(ND) Difference Algorithm and Its
//! Variations", 1986): the shortest edit script, found by following the
//! furthest-reaching path for each number of differences. The lines both
//! texts start and end with are set aside first, so a small change to a
//! large file costs little.

/// One line of the diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// In both: its index in the old text and in the new one.
    Same(usize, usize),
    /// Only in the old text, at this index.
    Removed(usize),
    /// Only in the new text, at this index.
    Added(usize),
}

/// The diff of `old` and `new`, in order: for each line either in both, or
/// only in one. Removed lines come before the added lines that replace
/// them.
pub(crate) fn diff(old: &[&str], new: &[&str]) -> Vec<Line> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (a, b) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);

    let mut out: Vec<Line> = (0..head).map(|i| Line::Same(i, i)).collect();
    for step in middle(a, b) {
        out.push(match step {
            Line::Same(i, j) => Line::Same(head + i, head + j),
            Line::Removed(i) => Line::Removed(head + i),
            Line::Added(j) => Line::Added(head + j),
        });
    }
    out.extend((0..tail).map(|k| Line::Same(old.len() - tail + k, new.len() - tail + k)));
    out
}

/// The most lines that may differ for the shortest edit script to be
/// looked for. The search keeps what each round reached, to walk the path
/// back: memory that grows with the square of the differences (32 MB at
/// this many), and time with their number times the lines. Texts that
/// differ by more (another file under the same name, a file formatted
/// anew) are shown as one block removed and one added.
const MAX_DIFFERENCES: usize = 2000;

/// Myers' diff of `a` and `b`.
fn middle(a: &[&str], b: &[&str]) -> Vec<Line> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    if n == 0 {
        return (0..b.len()).map(Line::Added).collect();
    }
    if m == 0 {
        return (0..a.len()).map(Line::Removed).collect();
    }
    let max = (n + m) as usize;
    let offset = max as isize;
    // v[k + offset]: the furthest x reached on diagonal k (k = x - y).
    let mut v = vec![0isize; 2 * max + 2];
    // The v of each round, to walk the path back: of round d, the
    // diagonals -d..=d, which is all that round can have reached. (The
    // whole of v each round was gigabytes for some thousand changed
    // lines: 6 GB for 10,000.)
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = false;
    'search: for d in 0..=max.min(MAX_DIFFERENCES) as isize {
        trace.push(v[(offset - d) as usize..=(offset + d) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let at = (k + offset) as usize;
            let mut x = if k == -d || (k != d && v[at - 1] < v[at + 1]) {
                v[at + 1] // down: a line of b added
            } else {
                v[at - 1] + 1 // right: a line of a removed
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at] = x;
            if x >= n && y >= m {
                found = true;
                break 'search;
            }
            k += 2;
        }
    }

    if !found {
        let removed = (0..a.len()).map(Line::Removed);
        return removed.chain((0..b.len()).map(Line::Added)).collect();
    }

    // Walk back from the end, round by round.
    let mut steps = Vec::new();
    let (mut x, mut y) = (n, m);
    for (d, v) in trace.iter().enumerate().rev() {
        let d = d as isize;
        let k = x - y;
        // (Outside of them nothing was reached yet: the first round
        // starts from diagonal 1, at 0.)
        let at = |k: isize| v.get((k + d) as usize).copied().unwrap_or(0);
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            steps.push(Line::Same(x as usize, y as usize));
        }
        if d > 0 {
            if x == prev_x {
                steps.push(Line::Added(prev_y as usize));
            } else {
                steps.push(Line::Removed(prev_x as usize));
            }
        }
        (x, y) = (prev_x, prev_y);
    }
    steps.reverse();
    // Within a run of changes, removed lines first.
    let mut i = 0;
    while i < steps.len() {
        if matches!(steps[i], Line::Same(..)) {
            i += 1;
            continue;
        }
        let end = steps[i..]
            .iter()
            .position(|s| matches!(s, Line::Same(..)))
            .map_or(steps.len(), |p| i + p);
        steps[i..end].sort_by_key(|s| match *s {
            Line::Removed(x) => (0, x),
            Line::Added(y) => (1, y),
            Line::Same(..) => unreachable!(),
        });
        i = end;
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The diff as text: " a", "-b", "+c".
    fn show(old: &str, new: &str) -> Vec<String> {
        let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
        diff(&old, &new)
            .into_iter()
            .map(|line| match line {
                Line::Same(i, j) => {
                    assert_eq!(old[i], new[j]);
                    format!(" {}", old[i])
                }
                Line::Removed(i) => format!("-{}", old[i]),
                Line::Added(j) => format!("+{}", new[j]),
            })
            .collect()
    }

    #[test]
    fn a_changed_line_is_removed_and_added() {
        assert_eq!(show("a\nb\nc", "a\nB\nc"), [" a", "-b", "+B", " c"]);
    }

    #[test]
    fn lines_are_added_and_removed_anywhere() {
        assert_eq!(show("", "x\ny"), ["+x", "+y"]);
        assert_eq!(show("x\ny", ""), ["-x", "-y"]);
        assert_eq!(show("a\nb", "z\na\nb\nc"), ["+z", " a", " b", "+c"]);
        assert_eq!(show("a\nb\nc\nd", "a\nd"), [" a", "-b", "-c", " d"]);
    }

    /// Check that `lines` names every line of `old` and of `new`, in
    /// order, and return how many are not in both.
    fn changes_of(lines: &[Line], old: &[&str], new: &[&str]) -> usize {
        let (mut i, mut j, mut changes) = (0, 0, 0);
        for line in lines {
            match *line {
                Line::Same(a, b) => {
                    assert_eq!((a, b), (i, j));
                    assert_eq!(old[a], new[b]);
                    (i, j) = (i + 1, j + 1);
                }
                Line::Removed(a) => {
                    assert_eq!(a, i);
                    (i, changes) = (i + 1, changes + 1);
                }
                Line::Added(b) => {
                    assert_eq!(b, j);
                    (j, changes) = (j + 1, changes + 1);
                }
            }
        }
        assert_eq!((i, j), (old.len(), new.len()));
        changes
    }

    #[test]
    fn many_changes_take_little_and_too_many_are_one_block() {
        // Every tenth of 20,000 lines changed, 1000 lines in the middle
        // gone and 500 new at the end: 5500 lines, 5300 of them between
        // the first and the last that are the same... too many to look
        // for the shortest script, which is then one block.
        let old: Vec<String> = (0..20_000).map(|i| format!("line {i}")).collect();
        let mut new: Vec<String> = old
            .iter()
            .enumerate()
            .filter(|(i, _)| !(9000..10_000).contains(i))
            .map(|(i, line)| {
                if i % 10 == 5 {
                    format!("{line}!")
                } else {
                    line.clone()
                }
            })
            .collect();
        new.extend((0..500).map(|i| format!("new {i}")));
        let (old, new): (Vec<&str>, Vec<&str>) = (
            old.iter().map(String::as_str).collect(),
            new.iter().map(String::as_str).collect(),
        );
        let started = std::time::Instant::now();
        let lines = diff(&old, &new);
        // (It was 6 GB and most of a minute.)
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        assert!(changes_of(&lines, &old, &new) >= 5300);

        // Within the limit, the shortest script still: 300 lines changed
        // are 600 changes, among 3000 lines.
        let old: Vec<String> = (0..3000).map(|i| format!("line {i}")).collect();
        let new: Vec<String> = old
            .iter()
            .enumerate()
            .map(|(i, line)| {
                if i % 10 == 5 {
                    format!("{line}!")
                } else {
                    line.clone()
                }
            })
            .collect();
        let (old, new): (Vec<&str>, Vec<&str>) = (
            old.iter().map(String::as_str).collect(),
            new.iter().map(String::as_str).collect(),
        );
        assert_eq!(changes_of(&diff(&old, &new), &old, &new), 600);

        // Two texts with nothing in common.
        let (a, b) = (vec!["a"; 5000], vec!["b"; 5000]);
        assert_eq!(changes_of(&diff(&a, &b), &a, &b), 10_000);
    }

    #[test]
    fn the_diff_is_the_shortest() {
        // Myers' own example: five changes, not more.
        let lines = show("a\nb\nc\na\nb\nb\na", "c\nb\na\nb\na\nc");
        let changes = lines.iter().filter(|l| !l.starts_with(' ')).count();
        assert_eq!(changes, 5);
        // Every old line in order, and every new one.
        let old: Vec<_> = lines
            .iter()
            .filter(|l| !l.starts_with('+'))
            .map(|l| &l[1..])
            .collect();
        let new: Vec<_> = lines
            .iter()
            .filter(|l| !l.starts_with('-'))
            .map(|l| &l[1..])
            .collect();
        assert_eq!(old, ["a", "b", "c", "a", "b", "b", "a"]);
        assert_eq!(new, ["c", "b", "a", "b", "a", "c"]);
    }
}
