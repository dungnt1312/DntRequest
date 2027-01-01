//! Assets embedded in the binary: the Lucide icons the app uses (`icons/app/*.svg`, filled by
//! `scripts/import-lucide-icons.py`; ISC licence beside them) and the logo. Anything else falls back to
//! gpui-kit's bundled assets (used internally by gpui-component widgets).

use crate::design_tokens::icon;
use gpui_kit::component::IconNamed;
use gpui_kit::*;
use std::borrow::Cow;

#[derive(rust_embed::RustEmbed)]
#[folder = "assets"]
#[include = "icons/app/*.svg"]
#[include = "logo/*.png"]
struct EmbeddedAssets;

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(file) = EmbeddedAssets::get(path) {
            return Ok(Some(file.data));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = gpui_kit::assets::Assets.list(path)?;
        items.extend(EmbeddedAssets::iter().filter(|p| p.starts_with(path)).map(|p| SharedString::from(p.to_string())));
        Ok(items)
    }
}

/// The logo of the app, `size` px wide and high; the files come from `scripts/make-app-icons.py`.
pub fn app_logo(size: f32) -> Img {
    img(if size <= icon::LOGO { "logo/logo-48.png" } else { "logo/logo-128.png" }).flex_none().size(px(size))
}

/// An icon by what it means in the app (`"refresh"`, `"chevron-down"`): `icons/app/<name>.svg`.
#[derive(Clone, Copy)]
pub struct AppIcon(pub &'static str);

impl IconNamed for AppIcon {
    fn path(self) -> SharedString {
        format!("icons/app/{}.svg", self.0).into()
    }
}

#[cfg(test)]
mod tests {
    use super::EmbeddedAssets;

    #[test]
    fn embeds_icons() {
        assert!(EmbeddedAssets::get("icons/app/window-close.svg").is_some());
        assert!(EmbeddedAssets::get("icons/app/refresh.svg").is_some());
        assert!(EmbeddedAssets::get("icons/app/search.svg").is_some());
        assert!(EmbeddedAssets::get("logo/logo-48.png").is_some() && EmbeddedAssets::get("logo/logo-128.png").is_some());
    }
}
