//! The six panels the sidebar switches between (`allContentTypes`, `TerminalSidebar.qml:66-97`).

/// A panel of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Panel {
    Terminal,
    Notes,
    Monitor,
    Calendar,
    Media,
    Tasks,
}

impl Panel {
    /// Every panel, in the default order (`DesktopLayout.js:126`).
    pub const ALL: [Panel; 6] = [
        Panel::Terminal,
        Panel::Notes,
        Panel::Monitor,
        Panel::Calendar,
        Panel::Media,
        Panel::Tasks,
    ];

    /// The id the preferences, `sidebar.ini` and `sidebar::select` use.
    pub fn id(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Notes => "notes",
            Self::Monitor => "monitor",
            Self::Calendar => "calendar",
            Self::Media => "media",
            Self::Tasks => "tasks",
        }
    }

    /// The panel an id names.
    pub fn named(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|panel| panel.id() == id)
    }

    /// The label of the picker and of its rows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Notes => "Notes",
            Self::Monitor => "System",
            Self::Calendar => "Calendar",
            Self::Media => "Media",
            Self::Tasks => "Tasks",
        }
    }

    /// The symbolic icon next to the label.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Terminal => "utilities-terminal-symbolic",
            Self::Notes => "accessories-text-editor-symbolic",
            Self::Monitor => "computer-symbolic",
            Self::Calendar => "x-office-calendar-symbolic",
            Self::Media => "applications-multimedia-symbolic",
            Self::Tasks => "view-list-symbolic",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_panel_is_found_by_its_id() {
        for panel in Panel::ALL {
            assert_eq!(Panel::named(panel.id()), Some(panel));
        }
        assert_eq!(Panel::named("nope"), None);
    }

    #[test]
    fn the_labels_are_the_pickers() {
        let labels: Vec<_> = Panel::ALL.iter().map(|panel| panel.label()).collect();
        assert_eq!(
            labels,
            ["Terminal", "Notes", "System", "Calendar", "Media", "Tasks"]
        );
    }
}
