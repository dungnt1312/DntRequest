//! Draws the panels: the tree of splits with a divider to drag between two neighbours, or, where they do not all fit,
//! only the focused panel under a row of chips. The layout itself stays as it is then.

use crate::app_root::AppRoot;
use crate::app_root_tab_moves::{TabDestination, panel_caption};
use crate::design_tokens::{CONTEXT_BAR_H, PICKER_MAX_W, space, text_size, tokens};
use crate::open_projects::label_of;
use crate::panel_area_fit::{PANEL_MIN, PanelAreaFit, chip_min_width, fit, longest_name};
use crate::saved_editor_panels::{mirror_focused, saved_panels_of};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, ui_button};
use crate::ui::ui_tab_overflow::text_width;
use crate::ui::ui_toolbar::tip;
use crate::workbench::TabDrag;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::{EditorPanelLayout, LayoutPart, PANEL_DIVIDER, SplitAxis, part_lengths};
use req_core::project_ref::ProjectKey;

/// How much of the space around a divider can be grabbed.
const GRAB: f32 = 7.;

/// The dragged divider: the one after part `index` of the split at this path. GPUI gives a drag to every split.
#[derive(Clone, PartialEq)]
pub(crate) struct EditorDividerDrag {
    split: Vec<usize>,
    index: usize,
}

impl AppRoot {
    /// `area`: the room for all panels.
    pub(crate) fn render_panels(&mut self, area: (f32, f32), cx: &mut Context<Self>) -> AnyElement {
        self.panels.area = area;
        if fit(&self.panels.layout, area) == PanelAreaFit::FocusedOnly {
            let panel = self.render_panel(self.panels.focused_id(), (area.0, area.1 - CONTEXT_BAR_H), cx);
            return v_flex().size_full().child(self.render_panel_chips(cx)).child(div().flex_1().min_h_0().child(panel)).into_any_element();
        }
        let layout = self.panels.layout.clone();
        self.render_node(&layout, area, &mut Vec::new(), cx)
    }

    fn render_node(&self, node: &EditorPanelLayout, size: (f32, f32), path: &mut Vec<usize>, cx: &mut Context<Self>) -> AnyElement {
        match node {
            EditorPanelLayout::Panel(id) => self.render_panel(*id, size, cx),
            EditorPanelLayout::Split { axis, parts } => self.render_split_node(*axis, parts, size, path, cx),
        }
    }

    fn render_panel(&self, id: EditorPanelId, size: (f32, f32), cx: &mut Context<Self>) -> AnyElement {
        let Some(panel) = self.panels.get(id) else { return div().into_any_element() };
        panel.workbench.update(cx, |workbench, _| workbench.set_size(size));
        // Cached: hovering or folding in the tree, or typing in another panel, does not redraw this one.
        let editor = AnyView::from(panel.workbench.clone()).cached(StyleRefinement::default().size_full());
        // The press goes on to what is under it: it only marks the panel, first.
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .capture_any_mouse_down(cx.listener(move |root, _, window, cx| root.focus_panel(id, window, cx)))
            .child(editor)
            .children(self.render_drop_layer(id, cx))
            .into_any_element()
    }

    fn render_split_node(&self, axis: SplitAxis, parts: &[LayoutPart], size: (f32, f32), path: &mut Vec<usize>, cx: &mut Context<Self>) -> AnyElement {
        let (row, line) = (axis == SplitAxis::Row, tokens(cx).border_strong);
        let total = if row { size.0 } else { size.1 };
        let lengths = part_lengths(axis, parts, total, PANEL_MIN);
        let split = path.clone();
        let mut container = div()
            .id(SharedString::from(format!("panel-split-{split:?}")))
            .relative()
            .flex()
            .size_full()
            .when(!row, |d| d.flex_col())
            .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<EditorDividerDrag>, _, cx| {
                let drag = event.drag(cx).clone();
                if drag.split != split {
                    return;
                }
                let (at, total) = if row { (event.event.position.x - event.bounds.left(), event.bounds.size.width) } else { (event.event.position.y - event.bounds.top(), event.bounds.size.height) };
                root.panels.layout.move_divider(&drag.split, drag.index, at.into(), total.into(), PANEL_MIN);
                cx.notify();
            }));
        for (index, (part, length)) in parts.iter().zip(&lengths).enumerate() {
            path.push(index);
            let content = self.render_node(&part.node, if row { (*length, size.1) } else { (size.0, *length) }, path, cx);
            path.pop();
            let mut pane = div().flex_basis(px(0.)).min_w_0().min_h_0().child(content);
            pane.style().flex_grow = Some(*length);
            pane.style().flex_shrink = Some(1.);
            container = container
                .when(index > 0, |d| d.child(div().flex_none().bg(line).when(row, |d| d.w(px(PANEL_DIVIDER)).h_full()).when(!row, |d| d.h(px(PANEL_DIVIDER)).w_full())))
                .child(pane.when(row, |d| d.h_full()).when(!row, |d| d.w_full()));
        }
        // Over the panels, so that the edges of both can be grabbed.
        let mut end = 0.;
        for (index, length) in lengths[..lengths.len() - 1].iter().enumerate() {
            end += length;
            container = container.child(self.panel_divider(EditorDividerDrag { split: path.clone(), index }, row, end + PANEL_DIVIDER * index as f32, total, cx));
        }
        container.into_any_element()
    }

    /// `at`: where the line is, of `total`.
    fn panel_divider(&self, drag: EditorDividerDrag, row: bool, at: f32, total: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let (place, back, clicked) = (relative(at / total.max(1.)), px((PANEL_DIVIDER - GRAB) / 2.), drag.clone());
        div()
            .id(SharedString::from(format!("panel-divider-{:?}-{}", drag.split, drag.index)))
            .absolute()
            .occlude()
            .when(row, |d| d.top_0().bottom_0().left(place).ml(back).w(px(GRAB)).cursor_col_resize())
            .when(!row, |d| d.left_0().right_0().top(place).mt(back).h(px(GRAB)).cursor_row_resize())
            .hover(|s| s.bg(tokens(cx).selected))
            .on_drag(drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_drop(cx.listener(|root, _: &EditorDividerDrag, _, _| root.remember_layout()))
            .on_click(cx.listener(move |root, event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    root.panels.layout.even_out(&clicked.split, clicked.index, total, PANEL_MIN);
                    root.remember_layout();
                    cx.notify();
                }
            }))
    }

    /// A divider may be let go anywhere in the window.
    pub(crate) fn on_panel_divider_drop(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_drop(cx.listener(|root, _: &EditorDividerDrag, _, _| root.remember_layout()))
    }

    fn remember_layout(&mut self) {
        let mut saved = saved_panels_of(&self.prefs);
        saved.layout = Some(self.panels.layout.clone());
        mirror_focused(&mut self.prefs, saved);
        self.save_prefs();
    }

    /// "1 shop · dev", "2 shop · staging". A tab dropped on one moves there.
    fn render_panel_chips(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let hidden = match self.panels.len() - 1 {
            1 => "1 panel hidden: not enough room".to_string(),
            more => format!("{more} panels hidden: not enough room"),
        };
        let shown = self.panels.layout.order().into_iter().enumerate().filter_map(|(index, id)| {
            let workbench = self.panels.get(id)?.workbench.read(cx);
            let project = workbench.workspace().map_or_else(|| "no project".to_string(), |ws| label_of(&ProjectKey::of(&ws), cx));
            Some((index, id, panel_caption(&project, workbench.shown_environment()), workbench.shows_production()))
        });
        let shown: Vec<_> = shown.collect();
        let scale = text_size::font_scale();
        // Rounded up, or a name that just fits would be cut off.
        let widths = shown.iter().map(|(_, _, caption, _)| text_width(caption, text_size::caption(), FontWeight::MEDIUM, cx).ceil().min(PICKER_MAX_W)).collect();
        let taken: f32 = shown.iter().map(|(_, _, _, production)| chip_min_width(*production, scale) + f32::from(space::XS)).sum();
        let longest = longest_name(widths, self.panels.area.0 - 2. * f32::from(space::MD) - taken).min(PICKER_MAX_W);
        let chips = shown.into_iter().map(|(index, id, caption, production)| {
            let help = format!("{} {caption}. {hidden}", index + 1);
            // Names are cut off, all of them where the row is full; never the number or the badge.
            let variant = if id == self.panels.focused_id() { ButtonVariant::Selected } else { ButtonVariant::Secondary };
            let chip = ui_button(("panel-chip", index), variant, ButtonSize::Sm, false, false, cx)
                .child(div().flex_none().child((index + 1).to_string()))
                .child(div().min_w_0().max_w(px(longest)).truncate().child(caption));
            let badge = production.then(|| ui_badge("PROD", Tone::Danger, cx));
            chip.flex_shrink(1.)
                .min_w(px(chip_min_width(production, scale)))
                .children(badge)
                .tooltip(tip(help))
                .drag_over::<TabDrag>(move |style, _, _, _| style.bg(tk.selected))
                .on_drop(cx.listener(move |root, drag: &TabDrag, window, cx| root.move_tab(drag.panel, drag.id, TabDestination::Panel { id, index: usize::MAX }, window, cx)))
                .on_click(cx.listener(move |root, _, window, cx| root.focus_panel(id, window, cx)))
        });
        h_flex().id("panel-chips").flex_none().w_full().h(px(CONTEXT_BAR_H)).px(space::MD).gap(space::XS).items_center().overflow_x_scroll().border_b_1().border_color(tk.border).bg(tk.surface).children(chips)
    }
}
