//! What the header of Settings says about the last save: "Saved", why it failed, or nothing.

use super::{SettingsSection, SettingsView};
use gpui_kit::*;

/// `Ok` = "Saved". `None` = nothing was saved here yet, or a text is in its field that is not stored.
pub(super) type SaveNote = Option<Result<(), SharedString>>;

fn after_save(result: anyhow::Result<()>, refused_beside: bool) -> SaveNote {
    match result {
        Ok(()) => (!refused_beside).then_some(Ok(())),
        Err(err) => Some(Err(format!("Couldn't save: {err:#}").into())),
    }
}

/// "Saved" is no longer to be said. An error stays until something is stored.
fn without_saved(note: SaveNote) -> SaveNote {
    note.filter(Result::is_err)
}

impl SettingsView {
    /// The root view tells it for what it stores itself.
    pub fn note_saved(&mut self, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.saved = after_save(result, self.has_refused_text(cx));
        cx.notify();
    }

    pub(super) fn forget_saved(&mut self) {
        self.saved = without_saved(self.saved.take());
    }

    /// The error, once: for where the header is not on screen any more.
    pub fn take_error(&mut self) -> Option<SharedString> {
        self.saved.take_if(|note| note.is_err()).and_then(Result::err)
    }

    /// A text that is not stored stands in the section on screen.
    fn has_refused_text(&self, cx: &App) -> bool {
        match self.section {
            SettingsSection::AiChat => self.ai.is_refused(),
            SettingsSection::Storage => self.retention.is_refused(),
            SettingsSection::About => self.about.is_refused(),
            SettingsSection::McpServer => self.mcp.read(cx).port_refused(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{after_save, without_saved};

    #[test]
    fn saved_is_not_said_beside_a_refused_text() {
        assert_eq!(after_save(Ok(()), false), Some(Ok(())));
        assert_eq!(after_save(Ok(()), true), None);
    }

    #[test]
    fn an_error_outlives_a_switch_of_the_section_and_saved_does_not() {
        for refused in [false, true] {
            let error = after_save(Err(anyhow::anyhow!("disk full")), refused);
            assert_eq!(error, Some(Err("Couldn't save: disk full".into())));
            assert_eq!(without_saved(error.clone()), error);
        }
        assert_eq!(without_saved(Some(Ok(()))), None);
    }
}