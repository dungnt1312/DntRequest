//! The parts of the settings of a collection or a folder: one tab each, and what every caller names when it opens them.

/// Whoever opens settings says which part it means; both kinds of settings know what to show for each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SettingsPart {
    /// A collection: its environments, each with its variables and cookies.
    Environments,
    /// Of the folder itself. In a collection they are "All environments".
    Variables,
    /// A collection: who may send, where to, and what was stopped.
    Access,
    Defaults,
    Hooks,
    Docs,
    /// A collection: the request log, git marks and its folder.
    General,
}

impl SettingsPart {
    pub(crate) const OF_COLLECTION: [(Self, &'static str); 6] =
        [(Self::Environments, "Environments"), (Self::Access, "Access"), (Self::Defaults, "Defaults"), (Self::Hooks, "Hooks"), (Self::Docs, "Docs"), (Self::General, "General")];
    pub(crate) const OF_FOLDER: [(Self, &'static str); 4] = [(Self::Defaults, "Defaults"), (Self::Variables, "Variables"), (Self::Hooks, "Hooks"), (Self::Docs, "Docs")];

    /// The tab of a collection that has it.
    pub(crate) fn in_collection(self) -> Self {
        if self == Self::Variables { Self::Environments } else { self }
    }

    /// The tab of a folder that has it, or the first one: a folder has no environments of its own.
    pub(crate) fn in_folder(self) -> Self {
        if Self::OF_FOLDER.iter().any(|(part, _)| *part == self) { self } else { Self::Defaults }
    }
}

#[cfg(test)]
mod tests {
    use super::SettingsPart;

    #[test]
    fn every_part_has_a_tab_in_both_kinds_of_settings() {
        for part in [SettingsPart::Environments, SettingsPart::Variables, SettingsPart::Access, SettingsPart::Defaults, SettingsPart::Hooks, SettingsPart::Docs, SettingsPart::General] {
            assert!(SettingsPart::OF_COLLECTION.iter().any(|(tab, _)| *tab == part.in_collection()), "{part:?}");
            assert!(SettingsPart::OF_FOLDER.iter().any(|(tab, _)| *tab == part.in_folder()), "{part:?}");
        }
        assert_eq!(SettingsPart::Variables.in_collection(), SettingsPart::Environments);
        assert_eq!((SettingsPart::Variables.in_folder(), SettingsPart::Access.in_folder()), (SettingsPart::Variables, SettingsPart::Defaults));
    }
}