//! The tree of panels: splitting, closing, dividers, and what a damaged prefs file may hold.

use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::EditorPanelLayout::{self, Panel, Split};
use req_core::editor_panel_layout::SplitAxis::{Column, Row};
use req_core::editor_panel_layout::{LayoutPart, SplitAxis, part_lengths};

const MIN: (f32, f32) = (400., 260.);

fn id(n: u32) -> EditorPanelId {
    EditorPanelId(n)
}

fn split(axis: SplitAxis, parts: Vec<(f32, EditorPanelLayout)>) -> EditorPanelLayout {
    Split { axis, parts: parts.into_iter().map(|(share, node)| LayoutPart { share, node }).collect() }
}

/// 1 | 2 over 3.
fn two_on_top() -> EditorPanelLayout {
    let mut layout = Panel(id(1));
    assert!(layout.split(id(1), id(3), Column, false));
    assert!(layout.split(id(1), id(2), Row, false));
    layout
}

fn shares(layout: &EditorPanelLayout) -> Vec<f32> {
    let Split { parts, .. } = layout else { panic!("no split") };
    parts.iter().map(|part| part.share).collect()
}

fn near(a: &[f32], b: &[f32]) {
    assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.001), "{a:?} {b:?}");
}

fn ids(layout: &EditorPanelLayout) -> Vec<u32> {
    layout.order().into_iter().map(|id| id.0).collect()
}

#[test]
fn two_on_top_and_one_below() {
    let layout = two_on_top();
    let top = split(Row, vec![(0.5, Panel(id(1))), (0.5, Panel(id(2)))]);
    assert_eq!(layout, split(Column, vec![(0.5, top), (0.5, Panel(id(3)))]));
    assert_eq!(ids(&layout), [1, 2, 3]);
}

#[test]
fn a_split_of_the_same_direction_joins_the_parent() {
    let mut layout = Panel(id(1));
    layout.split(id(1), id(2), Row, false);
    assert!(layout.split(id(2), id(3), Row, true));
    assert_eq!(layout, split(Row, vec![(0.5, Panel(id(1))), (0.25, Panel(id(3))), (0.25, Panel(id(2)))]));
    // An unknown panel, or one that is there already: nothing changes.
    let before = layout.clone();
    assert!(!layout.split(id(9), id(4), Row, false) && !layout.split(id(1), id(2), Column, false));
    assert_eq!(layout, before);
}

#[test]
fn removing_collapses_and_names_the_neighbour() {
    let mut layout = two_on_top();
    assert_eq!(layout.remove(id(1)), Some(id(2)), "the first one: the one after it");
    assert_eq!(layout, split(Column, vec![(0.5, Panel(id(2))), (0.5, Panel(id(3)))]));
    assert_eq!(layout.remove(id(3)), Some(id(2)));
    assert_eq!((layout.remove(id(2)), layout.remove(id(7))), (None, None), "the only one stays");
    assert_eq!(layout, Panel(id(2)));

    // The part before a panel may be a split: the panel that was next to it gets the focus.
    let mut layout = two_on_top();
    assert_eq!(layout.remove(id(3)), Some(id(2)));
    assert_eq!(layout, split(Row, vec![(0.5, Panel(id(1))), (0.5, Panel(id(2)))]));

    // What is left of an inner split joins the outer one: no split inside another of the same direction.
    let inner = split(Column, vec![(0.5, Panel(id(2))), (0.5, split(Row, vec![(0.25, Panel(id(3))), (0.75, Panel(id(4)))]))]);
    let mut layout = split(Row, vec![(0.6, Panel(id(1))), (0.4, inner)]);
    assert_eq!(layout.remove(id(2)), Some(id(3)));
    assert_eq!(ids(&layout), [1, 3, 4]);
    near(&shares(&layout), &[0.6, 0.1, 0.3]);
}

#[test]
fn dividers_keep_the_minimums_and_the_sum() {
    let mut layout = split(Row, vec![(0.25, Panel(id(1))), (0.25, Panel(id(2))), (0.5, Panel(id(3)))]);
    let total = 2002.;
    layout.move_divider(&[], 1, 1201., total, MIN);
    near(&shares(&layout), &[0.25, 0.35, 0.4]);
    layout.move_divider(&[], 1, -50., total, MIN);
    near(&shares(&layout), &[0.25, 0.2, 0.55]);
    layout.move_divider(&[], 0, 5000., total, MIN);
    near(&shares(&layout), &[0.25, 0.2, 0.55]);
    layout.move_divider(&[], 1, 5000., total, MIN);
    near(&shares(&layout), &[0.25, 0.55, 0.2]);
    layout.even_out(&[], 1, total, MIN);
    near(&shares(&layout), &[0.25, 0.375, 0.375]);
    assert!((shares(&layout).iter().sum::<f32>() - 1.).abs() < 0.001);
    // Nobody's divider, and no number.
    let before = layout.clone();
    layout.move_divider(&[], 2, 100., total, MIN);
    layout.move_divider(&[1], 0, 100., total, MIN);
    layout.move_divider(&[], 0, f32::NAN, total, MIN);
    assert_eq!(layout, before);
}

#[test]
fn a_divider_of_an_inner_split_moves_only_that() {
    let mut layout = two_on_top();
    layout.move_divider(&[0], 0, 700., 1001., MIN);
    near(&shares(&layout), &[0.5, 0.5]);
    let Split { parts, .. } = &layout else { panic!() };
    near(&shares(&parts[0].node), &[0.6, 0.4]);
    // The two on top stay as wide as they need when the outer one is a row.
    let mut outer = split(Row, vec![(0.7, split(Column, vec![(0.5, split(Row, vec![(0.5, Panel(id(1))), (0.5, Panel(id(2)))])), (0.5, Panel(id(3)))])), (0.3, Panel(id(4)))]);
    outer.move_divider(&[], 0, 10., 2001., MIN);
    near(&shares(&outer), &[801. / 2000., 1199. / 2000.]);
}

#[test]
fn lengths_follow_the_shares_down_to_the_minimums() {
    let parts = |shares: [f32; 3]| (1..).zip(shares).map(|(n, share)| LayoutPart { share, node: Panel(id(n)) }).collect::<Vec<_>>();
    near(&part_lengths(Row, &parts([0.2, 0.3, 0.5]), 3002., MIN), &[600., 900., 1500.]);
    // The first one keeps 400, the others share what is left.
    near(&part_lengths(Row, &parts([0.1, 0.45, 0.45]), 2002., MIN), &[400., 800., 800.]);
    // 420 for the third by its share alone, but less than 400 once the first has its minimum.
    near(&part_lengths(Row, &parts([0.02, 0.77, 0.21]), 2002., MIN), &[400., 1200., 400.]);
    near(&part_lengths(Row, &parts([0.8, 0.1, 0.1]), 602., MIN), &[200., 200., 200.]);
    near(&part_lengths(Column, &parts([0.2, 0.3, 0.5]), 0., MIN), &[0., 0., 0.]);
}

#[test]
fn the_least_room_counts_panels_and_lines() {
    assert_eq!(Panel(id(1)).min_size(MIN), MIN);
    assert_eq!(two_on_top().min_size(MIN), (801., 521.));
    let mut layout = two_on_top();
    layout.split(id(3), id(4), Row, false);
    layout.split(id(4), id(5), Row, false);
    assert_eq!(layout.min_size(MIN), (1202., 521.));
}

#[test]
fn a_damaged_layout_holds_every_panel_once() {
    let known = [id(1), id(2), id(3)];
    // Unknown and double ones go, a missing one comes to the right end.
    let damaged = split(Row, vec![(0.2, Panel(id(9))), (0.4, split(Column, vec![(0.5, Panel(id(1))), (0.5, Panel(id(1)))])), (0.4, Panel(id(2)))]);
    let layout = damaged.repaired(&known);
    assert_eq!(ids(&layout), [1, 2, 3]);
    near(&shares(&layout), &[1. / 3.; 3]);

    for bad in [f32::NAN, f32::INFINITY, 0., -1.] {
        let layout = split(Column, vec![(bad, Panel(id(1))), (0.5, Panel(id(2))), (0.2, Panel(id(3)))]).repaired(&known);
        near(&shares(&layout), &[1. / 3.; 3]);
    }
    near(&shares(&split(Column, vec![(3., Panel(id(1))), (1., Panel(id(2)))]).repaired(&known[..2])), &[0.75, 0.25]);
    assert_eq!(split(Row, Vec::new()).repaired(&known[..1]), Panel(id(1)));
    assert_eq!(Panel(id(7)).repaired(&known[1..2]), Panel(id(2)));
    // A sound one stays as it is.
    assert_eq!(two_on_top().repaired(&known), two_on_top());
}

#[test]
fn it_is_read_back_as_it_was_written() {
    let mut layout = two_on_top();
    layout.move_divider(&[0], 0, 612.3, 1001., MIN);
    let text = serde_json::to_string(&layout).unwrap();
    assert_eq!(serde_json::from_str::<EditorPanelLayout>(&text).unwrap(), layout);
    assert!(text.starts_with(r#"{"split":{"axis":"column","parts":[{"share":0.5,"#), "{text}");
}
