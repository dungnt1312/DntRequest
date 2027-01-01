//! How the panels (editor groups) of the window share its space: a tree of splits, to the right or downwards, with a
//! panel at every end. Pure arithmetic: the app draws it, drags its dividers and keeps it in the prefs.
//! Neighbours of the same direction lie in one split, and a split has at least two parts.

use crate::editor_panel_id::EditorPanelId;
use serde::{Deserialize, Serialize};

/// The line between two parts.
pub const PANEL_DIVIDER: f32 = 1.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitAxis {
    /// Side by side.
    Row,
    /// One below the other.
    Column,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditorPanelLayout {
    Panel(EditorPanelId),
    Split { axis: SplitAxis, parts: Vec<LayoutPart> },
}

/// The shares of a split add up to 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutPart {
    pub share: f32,
    pub node: EditorPanelLayout,
}

fn along((w, h): (f32, f32), axis: SplitAxis) -> f32 {
    match axis {
        SplitAxis::Row => w,
        SplitAxis::Column => h,
    }
}

/// The length of each part: by its share, but none below its minimum. With too little room for all of them the
/// minimums shrink alike.
pub fn part_lengths(axis: SplitAxis, parts: &[LayoutPart], total: f32, panel: (f32, f32)) -> Vec<f32> {
    let usable = (total - PANEL_DIVIDER * parts.len().saturating_sub(1) as f32).max(0.);
    let least: Vec<f32> = parts.iter().map(|part| along(part.node.min_size(panel), axis)).collect();
    let all: f32 = least.iter().sum();
    if all >= usable {
        return least.iter().map(|one| one / all.max(1.) * usable).collect();
    }
    let mut fixed = vec![false; parts.len()];
    loop {
        let sum = |of: &dyn Fn(usize) -> f32, state: bool| (0..parts.len()).filter(|&i| fixed[i] == state).map(of).sum::<f32>();
        let (room, shares) = (usable - sum(&|i| least[i], true), sum(&|i| parts[i].share, false));
        let lengths: Vec<f32> = (0..parts.len()).map(|i| if fixed[i] { least[i] } else { room * parts[i].share / shares }).collect();
        let short: Vec<usize> = (0..parts.len()).filter(|&i| !fixed[i] && lengths[i] < least[i]).collect();
        if short.is_empty() {
            return lengths;
        }
        short.into_iter().for_each(|i| fixed[i] = true);
    }
}

impl EditorPanelLayout {
    /// Halves the room of `at` for `new`. In a split of the same direction the new panel becomes one more part of it.
    pub fn split(&mut self, at: EditorPanelId, new: EditorPanelId, axis: SplitAxis, before: bool) -> bool {
        !self.order().contains(&new) && self.split_at(at, new, axis, before)
    }

    fn split_at(&mut self, at: EditorPanelId, new: EditorPanelId, axis: SplitAxis, before: bool) -> bool {
        match self {
            Self::Panel(id) if *id == at => {
                let mut parts = vec![LayoutPart { share: 0.5, node: Self::Panel(at) }, LayoutPart { share: 0.5, node: Self::Panel(new) }];
                if before {
                    parts.reverse();
                }
                *self = Self::Split { axis, parts };
                true
            }
            Self::Panel(_) => false,
            Self::Split { axis: own, parts } => {
                if let Some(index) = parts.iter().position(|part| *own == axis && part.node == Self::Panel(at)) {
                    parts[index].share /= 2.;
                    let part = LayoutPart { share: parts[index].share, node: Self::Panel(new) };
                    parts.insert(if before { index } else { index + 1 }, part);
                    return true;
                }
                parts.iter_mut().any(|part| part.node.split_at(at, new, axis, before))
            }
        }
    }

    /// The part before it, or else the one after it, gets the room. Returns the panel next to it, for the focus; `None` =
    /// nothing was removed (it is not here, or the only one).
    pub fn remove(&mut self, id: EditorPanelId) -> Option<EditorPanelId> {
        let next = self.remove_at(id)?;
        self.tidy();
        Some(next)
    }

    fn remove_at(&mut self, id: EditorPanelId) -> Option<EditorPanelId> {
        let Self::Split { parts, .. } = self else { return None };
        let Some(index) = parts.iter().position(|part| part.node == Self::Panel(id)).filter(|_| parts.len() > 1) else {
            return parts.iter_mut().find_map(|part| part.node.remove_at(id));
        };
        let gone = parts.remove(index);
        let heir = &mut parts[index.saturating_sub(1)];
        heir.share += gone.share;
        let order = heir.node.order();
        if index > 0 { order.last().copied() } else { order.first().copied() }
    }

    /// The divider after part `index` of the split at the path `split` is dragged to `at`, counted from the start of that
    /// split, which is `total` long. Only its two neighbours change, down to their minimums.
    pub fn move_divider(&mut self, split: &[usize], index: usize, at: f32, total: f32, panel: (f32, f32)) {
        self.divide(split, index, total, panel, |start, _| at - start);
    }

    /// The two neighbours of the divider become equal, as far as their minimums allow.
    pub fn even_out(&mut self, split: &[usize], index: usize, total: f32, panel: (f32, f32)) {
        self.divide(split, index, total, panel, |_, both| both / 2.);
    }

    /// `first`: the wanted length of the first neighbour, from where it starts and how long both are.
    fn divide(&mut self, split: &[usize], index: usize, total: f32, panel: (f32, f32), first: impl Fn(f32, f32) -> f32) {
        let Some(Self::Split { axis, parts }) = self.node_at(split) else { return };
        if index + 1 >= parts.len() {
            return;
        }
        let mut lengths = part_lengths(*axis, parts, total, panel);
        let start = lengths[..index].iter().sum::<f32>() + PANEL_DIVIDER * index as f32;
        let both = lengths[index] + lengths[index + 1];
        let [least, least_next] = [index, index + 1].map(|i| along(parts[i].node.min_size(panel), *axis));
        let wanted = first(start, both);
        if both < least + least_next || !wanted.is_finite() {
            return;
        }
        lengths[index] = wanted.clamp(least, both - least_next);
        lengths[index + 1] = both - lengths[index];
        let usable: f32 = lengths.iter().sum();
        parts.iter_mut().zip(lengths).for_each(|(part, length)| part.share = length / usable);
    }

    fn node_at(&mut self, path: &[usize]) -> Option<&mut Self> {
        let Some((first, rest)) = path.split_first() else { return Some(self) };
        let Self::Split { parts, .. } = self else { return None };
        parts.get_mut(*first)?.node.node_at(rest)
    }

    /// From left to right and from top to bottom: panel 1, 2, 3.
    pub fn order(&self) -> Vec<EditorPanelId> {
        match self {
            Self::Panel(id) => vec![*id],
            Self::Split { parts, .. } => parts.iter().flat_map(|part| part.node.order()).collect(),
        }
    }

    /// (width, height) that all of it needs when `panel` is the least for one.
    pub fn min_size(&self, panel: (f32, f32)) -> (f32, f32) {
        let Self::Split { axis, parts } = self else { return panel };
        let lines = PANEL_DIVIDER * parts.len().saturating_sub(1) as f32;
        let sizes = parts.iter().map(|part| part.node.min_size(panel));
        match axis {
            SplitAxis::Row => sizes.fold((lines, 0.), |(w, h), one| (w + one.0, h.max(one.1))),
            SplitAxis::Column => sizes.fold((0., lines), |(w, h), one| (w.max(one.0), h + one.1)),
        }
    }

    /// A layout read from a file, made to hold exactly the panels of `known` (at least one), each once: those it does not
    /// have go to the right end. Shares that are none become equal.
    pub fn repaired(self, known: &[EditorPanelId]) -> Self {
        let mut seen = Vec::new();
        let mut layout = self.only(known, &mut seen);
        for id in known {
            if seen.contains(id) {
                continue;
            }
            seen.push(*id);
            layout = Some(match layout {
                None => Self::Panel(*id),
                Some(layout) => {
                    let count = seen.len() as f32;
                    let parts = vec![LayoutPart { share: (count - 1.) / count, node: layout }, LayoutPart { share: 1. / count, node: Self::Panel(*id) }];
                    Self::Split { axis: SplitAxis::Row, parts }
                }
            });
        }
        let mut layout = layout.unwrap_or(Self::Panel(EditorPanelId::default()));
        layout.tidy();
        layout
    }

    fn only(self, known: &[EditorPanelId], seen: &mut Vec<EditorPanelId>) -> Option<Self> {
        match self {
            Self::Panel(id) => (known.contains(&id) && !seen.contains(&id)).then(|| {
                seen.push(id);
                Self::Panel(id)
            }),
            Self::Split { axis, parts } => {
                let mut parts: Vec<LayoutPart> = parts.into_iter().filter_map(|part| Some(LayoutPart { share: part.share, node: part.node.only(known, seen)? })).collect();
                let sum: f32 = parts.iter().map(|part| part.share).sum();
                let sound = sum.is_finite() && parts.iter().all(|part| part.share > 0.);
                let equal = 1. / parts.len().max(1) as f32;
                parts.iter_mut().for_each(|part| part.share = if sound { part.share / sum } else { equal });
                (!parts.is_empty()).then_some(Self::Split { axis, parts })
            }
        }
    }

    /// A split with one part becomes that part, and one inside another of the same direction becomes parts of it.
    fn tidy(&mut self) {
        let Self::Split { axis, parts } = self else { return };
        for part in std::mem::take(parts) {
            let LayoutPart { share, mut node } = part;
            node.tidy();
            match node {
                Self::Split { axis: inner, parts: inside } if inner == *axis => parts.extend(inside.into_iter().map(|one| LayoutPart { share: one.share * share, ..one })),
                node => parts.push(LayoutPart { share, node }),
            }
        }
        if parts.len() == 1
            && let Some(only) = parts.pop()
        {
            *self = only.node;
        }
    }
}
