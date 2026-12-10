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
    // The v of each round, to walk the path back.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    'search: for d in 0..=max as isize {
        trace.push(v.clone());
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
                break 'search;
            }
            k += 2;
        }
    }

    // Walk back from the end, round by round.
    let mut steps = Vec::new();
    let (mut x, mut y) = (n, m);
    for (d, v) in trace.iter().enumerate().rev() {
        let d = d as isize;
        let k = x - y;
        let at = |k: isize| v[(k + offset) as usize];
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
