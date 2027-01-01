//! Line diff of two texts (longest common subsequence), for comparing responses. Both `\n` and
//! `\r\n` end a line. Very large inputs only get their common start and end matched.

/// Above this many lines on either side the quadratic table is skipped.
const MAX_LCS_LINES: usize = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Same,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiffStats {
    pub same: usize,
    pub added: usize,
    pub removed: usize,
}

fn line(kind: DiffKind, text: &str) -> DiffLine {
    DiffLine { kind, text: text.to_string() }
}

pub fn diff_lines(old: &str, new: &str) -> Vec<DiffLine> {
    diff_of(&old.lines().collect::<Vec<_>>(), &new.lines().collect::<Vec<_>>())
}

/// The same for texts that are split into lines already.
pub(crate) fn diff_of(old: &[&str], new: &[&str]) -> Vec<DiffLine> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old[prefix..old.len() - suffix], &new[prefix..new.len() - suffix]);

    let mut diff: Vec<DiffLine> = old[..prefix].iter().map(|t| line(DiffKind::Same, t)).collect();
    if old.len() > MAX_LCS_LINES || new.len() > MAX_LCS_LINES {
        diff.extend(a.iter().map(|t| line(DiffKind::Removed, t)));
        diff.extend(b.iter().map(|t| line(DiffKind::Added, t)));
    } else {
        lcs_diff(a, b, &mut diff);
    }
    diff.extend(old[old.len() - suffix..].iter().map(|t| line(DiffKind::Same, t)));
    diff
}

/// Unchanged lines kept around a changed one.
const CONTEXT: usize = 2;

/// Long unchanged stretches become one `…`.
pub fn fold_unchanged(diff: Vec<DiffLine>) -> Vec<DiffLine> {
    let near = |at: usize| diff[at.saturating_sub(CONTEXT)..(at + CONTEXT + 1).min(diff.len())].iter().any(|l| l.kind != DiffKind::Same);
    let mut out: Vec<DiffLine> = Vec::new();
    let mut folded = false;
    for (at, unchanged) in diff.iter().enumerate() {
        if near(at) {
            out.push(unchanged.clone());
            folded = false;
        } else if !folded {
            out.push(line(DiffKind::Same, "…"));
            folded = true;
        }
    }
    out
}

/// Removed lines come before added ones inside a changed block.
fn lcs_diff(a: &[&str], b: &[&str], out: &mut Vec<DiffLine>) {
    let width = b.len() + 1;
    // `table[i * width + j]` = common lines of `a[i..]` and `b[j..]`; at most MAX_LCS_LINES.
    let mut table = vec![0u16; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i * width + j] = if a[i] == b[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push(line(DiffKind::Same, a[i]));
            (i, j) = (i + 1, j + 1);
        } else if i < a.len() && (j == b.len() || table[(i + 1) * width + j] >= table[i * width + j + 1]) {
            out.push(line(DiffKind::Removed, a[i]));
            i += 1;
        } else {
            out.push(line(DiffKind::Added, b[j]));
            j += 1;
        }
    }
}

pub fn diff_stats(diff: &[DiffLine]) -> DiffStats {
    diff.iter().fold(DiffStats::default(), |mut stats, line| {
        match line.kind {
            DiffKind::Same => stats.same += 1,
            DiffKind::Added => stats.added += 1,
            DiffKind::Removed => stats.removed += 1,
        }
        stats
    })
}
