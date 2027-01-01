//! Drawing the panel: the toolbar, the filter box and one row per visible item.

use crate::ui::ui_text_field::ui_search_field;
use super::tree_drag_drop::TreeDrag;
use super::tree_drop_rules::Zone;
use super::tree_filter::{Row, visible_rows};
use super::tree_history::method_color;
use super::tree_row_frame::{folder_icon, tree_row_frame};
use super::{SideView, TreeEvent, TreePanel};
use crate::app_commands::{CommandId, TREE_FILTER_CONTEXT, with_shortcut};
use crate::design_tokens::{TAB_BAR_H, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, ui_icon_button};
use crate::ui::ui_layout::underline_tab;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::git_status_markers::GitMark;
use req_core::item_path::ItemPath;


fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn hint(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div().p(space::LG).text_color(color).text_size(px(text_size::caption())).child(text.into()).into_any_element()
}

impl TreePanel {
    pub(super) fn rows(&self, cx: &App) -> Vec<Row> {
        visible_rows(&self.tree, &self.collapsed, &self.filter.read(cx).value())
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .flex_none()
            .h(px(TAB_BAR_H))
            .items_end()
            .px(space::MD)
            .border_b_1()
            .border_color(tokens(cx).border)
            .child(underline_tab("side-collections", "Collections", self.view == SideView::Collections, cx).on_click(cx.listener(|this, _, _, cx| {
                this.view = SideView::Collections;
                cx.notify();
            })))
            .child(underline_tab("side-history", "History", self.view == SideView::History, cx).on_click(cx.listener(|this, _, _, cx| {
                this.view = SideView::History;
                this.reload_history(cx);
            })))
            .child(underline_tab("side-search", "Search", self.view == SideView::Search, cx).on_click(cx.listener(|this, _, window, cx| this.show_search(window, cx))))
    }

    pub(super) fn render_collections(&self, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        let rows = self.rows(cx);
        let filtering = !self.filter.read(cx).value().trim().is_empty();
        let content: Vec<AnyElement> = if let Some(error) = &self.error {
            vec![hint(error.clone(), tk.danger)]
        } else if !self.loaded {
            vec![hint("Loading…", tk.text_secondary)]
        } else if rows.is_empty() && filtering {
            vec![hint("Nothing matches the filter.", tk.text_secondary)]
        } else if rows.is_empty() {
            vec![hint("No collections yet. Click the folder icon to create one, or ask the AI to do it.", tk.text_secondary)]
        } else {
            rows.iter()
                .flat_map(|row| {
                    let mut items = vec![self.render_row(row, cx).into_any_element()];
                    if !row.is_folder && self.active.as_ref() == Some(&row.path) {
                        items.extend(self.render_examples(row.depth, cx));
                    }
                    items
                })
                .collect()
        };
        let button = |id: &'static str, icon: &'static str, label: String, cx: &mut Context<Self>| ui_icon_button(id, icon, IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).tooltip(tip(label));
        let filter = h_flex()
            .flex_none()
            .items_center()
            .gap(space::XXS)
            .px(space::SM)
            .pt(space::SM)
            .child(div().flex_1().min_w_0().mr(space::XXS).key_context(TREE_FILTER_CONTEXT).child(ui_search_field(&self.filter, ButtonSize::Sm, cx)))
            .child(button("tree-new-request", "plus", with_shortcut("New request", CommandId::NewRequest), cx).on_click(cx.listener(|_, _, _, cx| cx.emit(TreeEvent::NewDraft))))
            .child(button("tree-new-collection", "folder-plus", "New collection".into(), cx).on_click(cx.listener(|_, _, _, cx| cx.emit(TreeEvent::NewFolder { parent: None }))))
            .child(button("tree-import", "import", "Import file or cURL".into(), cx).on_click(cx.listener(|_, _, _, cx| cx.emit(TreeEvent::Import))));
        // The space below the last row: drop to the end of the root, right-click for root actions.
        let rest = self.root_area(cx);
        v_flex()
            .flex_1()
            .min_h_0()
            .child(filter)
            .child(v_flex().id("tree-scroll").track_scroll(&self.scroll).flex_1().min_h_0().overflow_y_scroll().p(space::SM).gap(space::XXS).children(content).child(rest))
            .children(self.render_git_hint(cx))
            .into_any_element()
    }

    fn render_row(&self, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let (path, is_folder) = (row.path.clone(), row.is_folder);
        // A request and a folder may share a path: the kind is part of every id.
        let key = format!("{}:{path}", if is_folder { "folder" } else { "request" });
        let group = SharedString::from(format!("tree-row-{key}"));
        let selected = self.selected.as_ref().is_some_and(|(p, f)| *p == path && *f == is_folder);
        let active = !is_folder && self.active.as_ref() == Some(&path);
        let drop = self.drop_target.as_ref().filter(|t| cx.has_active_drag() && t.is_on(&path, is_folder)).map(|t| t.zone);
        let lead = if is_folder {
            // Open or closed says whether it is folded: no arrow beside it.
            folder_icon(row.expanded, self.colors.of(&path), cx)
        } else {
            div().flex_none().w(px(46.)).text_size(px(text_size::micro())).font_weight(FontWeight::BOLD).text_color(method_color(&row.method, cx)).child(row.method.clone())
        };
        let renaming = self.rename.as_ref().filter(|r| r.is_for(&path, is_folder));
        let name: AnyElement = match renaming {
            Some(rename) => self.render_rename(rename, cx),
            None => div().flex_1().min_w_0().truncate().when(is_folder, |d| d.font_weight(FontWeight::MEDIUM)).child(path.name().to_string()).into_any_element(),
        };
        let more = {
            let path = path.clone();
            ui_icon_button(SharedString::from(format!("tree-more-{key}")), "more", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.open_item_menu(path.clone(), is_folder, event.position(), window, cx);
            }))
        };
        // Collections (top-level folders) get a button to their settings.
        let settings = (is_folder && path.parent().is_none()).then(|| {
            let collection = path.clone();
            ui_icon_button(SharedString::from(format!("tree-settings-{key}")), "settings", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx)
                .tooltip(tip("Settings"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(TreeEvent::Settings(collection.clone(), None));
                }))
        });
        // Letters as in editors: U = not in git yet, M = changed since the last commit.
        let mark = self.git.of(path.as_str(), is_folder).map(|mark| {
            let (letter, color, text) = match mark {
                GitMark::Untracked => ("U", tk.success, "New: not in git yet"),
                GitMark::Modified => ("M", tk.warning, "Changed since the last commit"),
            };
            div().id(SharedString::from(format!("tree-git-{key}"))).flex_none().px(space::XS).text_size(px(text_size::micro())).font_weight(FontWeight::BOLD).text_color(color).child(letter).tooltip(tip(text))
        });
        let line = || div().absolute().left(px(6. + row.depth as f32 * 14.)).right_0().h(px(2.)).bg(tk.fb_blue);
        let drag = TreeDrag { path: path.clone(), is_folder };
        let (p_click, p_menu, p_move) = (path.clone(), path.clone(), path.clone());
        let expanded = row.expanded;
        // The keyboard cursor away from the open request has a neutral fill, so the two are told apart.
        let fill = if active || drop == Some(Zone::Into) { Some(tk.selected) } else { selected.then_some(tk.fill_pressed) };
        tree_row_frame(SharedString::from(format!("tree-{key}")), row.depth, fill, cx)
            .group(group.clone())
            .child(lead)
            .child(name)
            .children(mark)
            .when(renaming.is_none(), |d| d.child(h_flex().flex_none().invisible().group_hover(group, |s| s.visible()).children(settings).child(more)))
            .when(drop == Some(Zone::Before), |d| d.child(line().top(px(-2.))))
            .when(drop == Some(Zone::After), |d| d.child(line().bottom(px(-2.))))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !is_folder && event.click_count() > 1 {
                    cx.emit(TreeEvent::KeepRequest(p_click.clone()));
                } else {
                    this.click_row(p_click.clone(), is_folder, window, cx)
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_item_menu(p_menu.clone(), is_folder, event.position, window, cx);
            }))
            .when(renaming.is_none(), |d| d.on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone())))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<TreeDrag>, _, cx| this.drag_over_row(&p_move, is_folder, expanded, event, cx)))
            .on_drop(cx.listener(|this, drag: &TreeDrag, _, cx| this.finish_drop(drag, cx)))
    }

    fn click_row(&mut self, path: ItemPath, is_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.rename.as_ref().is_some_and(|r| r.is_for(&path, is_folder)) {
            return;
        }
        window.focus(&self.focus, cx);
        self.selected = Some((path.clone(), is_folder));
        if is_folder {
            self.toggle_folder(&path, cx);
        } else {
            cx.emit(TreeEvent::OpenRequest(path));
            cx.notify();
        }
    }
}

impl Render for TreePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let body = match self.view {
            SideView::Collections => self.render_collections(cx),
            SideView::History => self.render_history(cx),
            SideView::Search => div().flex_1().min_h_0().child(self.search.clone()).into_any_element(),
        };
        let panel = v_flex()
            .id("tree-panel")
            .track_focus(&self.focus)
            .size_full()
            .border_r_1()
            .border_color(tk.border)
            .bg(tk.surface)
            .child(self.render_toolbar(cx))
            .child(body)
            .children(self.menu.as_ref().map(|(menu, _)| menu.clone()));
        self.on_tree_actions(panel, cx)
    }
}
