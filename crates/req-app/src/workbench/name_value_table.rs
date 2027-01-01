//! The grid of a table of names and values: check mark, name, type (environments), value, delete. In a narrow panel the
//! value goes below its name.

use super::settings_page::{CHECK_W, Col, LINE_H, TOOL_W, TYPE_W, cell, table_head};
use crate::design_tokens::space;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

#[derive(Clone, Copy)]
pub(super) struct NameValueTable {
    pub narrow: bool,
    pub has_type: bool,
    /// How name and value share what the others leave.
    pub shares: (f32, f32),
}

pub(super) struct NameValueCells {
    pub check: Option<AnyElement>,
    pub name: AnyElement,
    pub kind: Option<AnyElement>,
    pub value: AnyElement,
    pub delete: Option<AnyElement>,
}

impl NameValueTable {
    pub const ENVIRONMENT: Self = Self { narrow: false, has_type: true, shares: (30., 49.) };
    pub const VARIABLES: Self = Self { narrow: false, has_type: false, shares: (37., 56.) };
    pub const HEADERS: Self = Self { narrow: false, has_type: false, shares: (44., 49.) };

    pub fn narrow(self, narrow: bool) -> Self {
        Self { narrow, ..self }
    }

    /// `None` where names and values are below each other.
    pub fn head(&self, cx: &App) -> Option<Div> {
        let (name, value) = self.shares;
        let kind = self.has_type.then(|| ("TYPE".into(), Col::Fixed(TYPE_W)));
        let columns = [("".into(), Col::Fixed(CHECK_W)), ("NAME".into(), Col::Share(name))].into_iter().chain(kind).chain([("VALUE".into(), Col::Share(value)), ("".into(), Col::Fixed(TOOL_W))]);
        (!self.narrow).then(|| table_head(columns.collect(), cx))
    }

    pub fn row(&self, cells: NameValueCells) -> Div {
        let NameValueCells { check, name, kind, value, delete } = cells;
        let (check, delete) = (cell(Col::Fixed(CHECK_W)).children(check), cell(Col::Fixed(TOOL_W)).children(delete));
        if self.narrow {
            let first = h_flex().w_full().gap(space::MD).items_center().child(check).child(div().flex_1().min_w_0().child(name)).children(kind.map(|kind| cell(Col::Fixed(TYPE_W)).child(kind))).child(delete);
            return v_flex().w_full().gap(space::XS).py(space::XS).child(first).child(div().pl(self.indent()).pr(px(TOOL_W) + space::MD).child(value));
        }
        let kind = self.has_type.then(|| cell(Col::Fixed(TYPE_W)).children(kind));
        h_flex().w_full().min_h(px(LINE_H)).gap(space::LG).items_center().child(check).child(cell(Col::Share(self.shares.0)).child(name)).children(kind).child(cell(Col::Share(self.shares.1)).child(value)).child(delete)
    }

    /// Where the names begin: what is said about a row stands under them.
    pub fn indent(&self) -> Pixels {
        px(CHECK_W) + if self.narrow { space::MD } else { space::LG }
    }
}