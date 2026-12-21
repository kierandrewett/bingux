//! The state of an open menu and the rules of its keys: `MenuNavigator.qml` and the key handlers
//! of `TrayMenu.qml` and `DockAppMenu.qml`, as a pure machine the view draws and the tests drive.
//!
//! The pointer does not come through here: a row lights under the pointer from its own hover, as
//! `ItemDelegate.hovered` does, so the pointer and the keyboard can each light a row at once. What
//! the machine keeps is what the keyboard has reached ([`DeskNav::highlighted`]), whether it has
//! been used ([`DeskNav::keyboard`], `MenuNavigator.keyboardNavigation`), which page of the
//! submenus the card shows, and the page change that is sliding.

use super::{DeskMenu, DeskMenuItem, Kind, MenuLayout};

/// A key the menu answers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuKey {
    Down,
    Up,
    Left,
    Right,
    Enter,
    Escape,
    Tab,
    ShiftTab,
}

/// Where the keyboard is: a row, or one of the buttons at the end of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stop {
    pub(crate) row: usize,
    pub(crate) button: Option<usize>,
}

/// What a key did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Not the menu's key.
    Ignored,
    /// The menu used it; the state changed or not.
    Handled,
    /// Close the menu.
    Close,
    /// Run the action of the row at the end of `path`, then close.
    Activate(Vec<usize>),
    /// Run button `button` of row `row` of the page now shown.
    Button { row: usize, button: usize },
}

/// A page change under way: the page the card is sliding away from and the way it slides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PageChange {
    pub(crate) from: Vec<usize>,
    /// 1 into a submenu, -1 back out (`TrayMenu.qml:154,111`).
    pub(crate) direction: i8,
    /// Counts the changes, so a view can tell one from the next.
    pub(crate) generation: u64,
}

/// The keyboard's place in a menu and the page it shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeskNav {
    path: Vec<usize>,
    highlighted: Option<Stop>,
    keyboard: bool,
    change: Option<PageChange>,
    generations: u64,
}

impl DeskNav {
    /// The state a menu opens in: nothing lit, or the row it names as the current choice ([`DeskMenu::choice`]).
    pub(crate) fn opening(menu: &DeskMenu) -> Self {
        let mut nav = Self::default();
        if let Some(row) = menu
            .choice
            .filter(|row| menu.items.get(*row).is_some_and(DeskMenuItem::navigable))
        {
            nav.show(Vec::new(), Some(Stop { row, button: None }));
        }
        nav
    }

    /// The submenus entered: each index is a row of the page before it.
    pub(crate) fn path(&self) -> &[usize] {
        &self.path
    }

    /// Where the keyboard is, once it has been used.
    pub(crate) fn highlighted(&self) -> Option<Stop> {
        self.highlighted
    }

    /// Whether the keyboard has been used since the menu opened, a page landed or a row was
    /// clicked (`MenuNavigator.keyboardNavigation`): the highlight shows only then.
    pub(crate) fn keyboard(&self) -> bool {
        self.keyboard
    }

    /// The page change that is sliding.
    pub(crate) fn change(&self) -> Option<&PageChange> {
        self.change.as_ref()
    }

    /// `MenuNavigator.focusMenu`: nothing lit, the keyboard not yet used.
    fn focus_menu(&mut self) {
        self.keyboard = false;
        self.highlighted = None;
    }

    /// Shows the page entered through `path` with the keyboard on `stop`, as if it had been
    /// walked there and landed: what a specimen of a submenu or of the highlight starts from.
    pub(crate) fn show(&mut self, path: Vec<usize>, stop: Option<Stop>) {
        self.path = path;
        self.change = None;
        self.keyboard = stop.is_some();
        self.highlighted = stop;
    }

    /// A press of the pointer on a row (`pointerActivate`).
    pub(crate) fn pointer_activate(&mut self) {
        self.focus_menu();
    }

    /// The sliding page has landed.
    pub(crate) fn finish_page(&mut self) {
        if self.change.take().is_some() {
            self.focus_menu();
        }
    }

    /// Enters the submenu of row `row` of the page shown. Nothing when it has none.
    pub(crate) fn enter(&mut self, menu: &DeskMenu, row: usize) -> bool {
        let page = menu.page(&self.path);
        if page
            .get(row)
            .is_none_or(|item| item.submenu.is_none() || !item.enabled)
        {
            return false;
        }
        let from = std::mem::take(&mut self.path);
        self.path = [from.as_slice(), &[row]].concat();
        self.start_change(from, 1);
        true
    }

    /// Back one page. False from the first page.
    pub(crate) fn back(&mut self) -> bool {
        if self.path.is_empty() {
            return false;
        }
        let from = self.path.clone();
        self.path.pop();
        self.start_change(from, -1);
        true
    }

    fn start_change(&mut self, from: Vec<usize>, direction: i8) {
        self.generations += 1;
        self.change = Some(PageChange {
            from,
            direction,
            generation: self.generations,
        });
        self.focus_menu();
    }

    /// The stops of the page shown, in the order Tab walks them: a row, then its buttons.
    fn stops(&self, page: &[DeskMenuItem]) -> Vec<Stop> {
        let mut stops = Vec::new();
        for (row, item) in page.iter().enumerate() {
            if !item.navigable() {
                continue;
            }
            stops.push(Stop { row, button: None });
            for button in 0..item.buttons.len() {
                stops.push(Stop {
                    row,
                    button: Some(button),
                });
            }
        }
        stops
    }

    /// `MenuNavigator.move`: the next (or previous) row that can be chosen, wrapping; from no row
    /// the first going down and the last going up. Returns false when no row can be chosen.
    fn step(&mut self, page: &[DeskMenuItem], delta: i32) -> bool {
        let count = page.len() as i32;
        if count == 0 {
            return false;
        }
        self.keyboard = true;
        let current = self.highlighted.map(|stop| stop.row as i32);
        let mut index = match current {
            Some(index) => index,
            None if delta > 0 => -1,
            None => 0,
        };
        for _ in 0..count {
            index = (index + delta + count) % count;
            if page[index as usize].navigable() {
                self.highlighted = Some(Stop {
                    row: index as usize,
                    button: None,
                });
                return true;
            }
        }
        false
    }

    /// Tab and Shift+Tab: the next stop, a row's buttons included, not wrapping past the ends
    /// (focus then leaves the menu's rows, as `Tab` leaves a `ColumnLayout`).
    fn tab(&mut self, page: &[DeskMenuItem], delta: i32) -> bool {
        let stops = self.stops(page);
        if stops.is_empty() {
            return false;
        }
        self.keyboard = true;
        let at = self
            .highlighted
            .and_then(|stop| stops.iter().position(|other| *other == stop));
        let next = match (at, delta > 0) {
            (None, true) => Some(0),
            (None, false) => Some(stops.len() - 1),
            (Some(at), true) => (at + 1 < stops.len()).then_some(at + 1),
            (Some(at), false) => at.checked_sub(1),
        };
        match next {
            Some(next) => {
                self.highlighted = Some(stops[next]);
                true
            }
            None => false,
        }
    }

    /// A key pressed with the menu open. While a page slides the rows are disabled and the keys
    /// do nothing but Escape (`TrayMenu.qml:222`).
    pub(crate) fn key(&mut self, menu: &DeskMenu, key: MenuKey) -> Outcome {
        if key == MenuKey::Escape {
            return Outcome::Close;
        }
        if self.change.is_some() {
            return Outcome::Handled;
        }
        let page = menu.page(&self.path);
        let list = menu.layout == MenuLayout::List;
        match key {
            MenuKey::Down | MenuKey::Up => {
                self.step(page, if key == MenuKey::Down { 1 } else { -1 });
                Outcome::Handled
            }
            MenuKey::Enter => self.activate(menu, page),
            // The list's own keys: the dock's column handles neither (`DockAppMenu.qml:107-127`).
            MenuKey::Left if list => {
                if self.back() {
                    Outcome::Handled
                } else {
                    Outcome::Close
                }
            }
            MenuKey::Right if list => match self.highlighted {
                Some(stop) if page.get(stop.row).is_some_and(|row| row.submenu.is_some()) => {
                    self.activate(menu, page)
                }
                _ => Outcome::Handled,
            },
            MenuKey::Left | MenuKey::Right => Outcome::Ignored,
            MenuKey::Tab | MenuKey::ShiftTab if !list => {
                let moved = self.tab(page, if key == MenuKey::Tab { 1 } else { -1 });
                if moved {
                    Outcome::Handled
                } else {
                    Outcome::Ignored
                }
            }
            MenuKey::Tab | MenuKey::ShiftTab => Outcome::Ignored,
            MenuKey::Escape => Outcome::Close,
        }
    }

    /// `MenuNavigator.activateCurrent`.
    fn activate(&mut self, menu: &DeskMenu, page: &[DeskMenuItem]) -> Outcome {
        let Some(stop) = self.highlighted else {
            return Outcome::Handled;
        };
        let Some(row) = page
            .get(stop.row)
            .filter(|row| row.kind == Kind::Action && row.enabled)
        else {
            return Outcome::Handled;
        };
        if let Some(button) = stop.button {
            return Outcome::Button {
                row: stop.row,
                button,
            };
        }
        if row.submenu.is_some() {
            self.enter(menu, stop.row);
            return Outcome::Handled;
        }
        Outcome::Activate([self.path.as_slice(), &[stop.row]].concat())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::menu::*;

    fn menu() -> DeskMenu {
        desk_menu(vec![
            desk_menu_item("One", |_| {}),
            desk_menu_separator(),
            desk_menu_item("Two", |_| {}).disabled(),
            desk_submenu(
                "Three",
                vec![
                    desk_menu_item("Inner", |_| {}),
                    desk_menu_item("Other", |_| {}),
                ],
            ),
            desk_menu_item("Four", |_| {}),
        ])
    }

    fn highlighted_row(nav: &DeskNav) -> Option<usize> {
        nav.highlighted().map(|stop| stop.row)
    }

    #[test]
    fn down_from_nothing_starts_at_the_first_row_and_skips_what_cannot_be_chosen() {
        let menu = menu();
        let mut nav = DeskNav::default();
        assert!(!nav.keyboard(), "opening lights nothing");
        assert_eq!(nav.key(&menu, MenuKey::Down), Outcome::Handled);
        assert!(nav.keyboard(), "the first arrow turns the highlight on");
        assert_eq!(highlighted_row(&nav), Some(0));
        // The separator and the disabled row are skipped.
        nav.key(&menu, MenuKey::Down);
        assert_eq!(highlighted_row(&nav), Some(3));
        nav.key(&menu, MenuKey::Down);
        assert_eq!(highlighted_row(&nav), Some(4));
        // And it wraps from the last to the first.
        nav.key(&menu, MenuKey::Down);
        assert_eq!(highlighted_row(&nav), Some(0));
    }

    #[test]
    fn up_from_nothing_starts_at_the_last_row_and_wraps_the_other_way() {
        let menu = menu();
        let mut nav = DeskNav::default();
        nav.key(&menu, MenuKey::Up);
        assert_eq!(highlighted_row(&nav), Some(4));
        nav.key(&menu, MenuKey::Up);
        assert_eq!(highlighted_row(&nav), Some(3));
        nav.key(&menu, MenuKey::Up);
        assert_eq!(highlighted_row(&nav), Some(0));
        nav.key(&menu, MenuKey::Up);
        assert_eq!(highlighted_row(&nav), Some(4));
    }

    #[test]
    fn enter_on_a_plain_row_asks_for_its_action_and_on_nothing_does_nothing() {
        let menu = menu();
        let mut nav = DeskNav::default();
        assert_eq!(nav.key(&menu, MenuKey::Enter), Outcome::Handled);
        nav.key(&menu, MenuKey::Down);
        assert_eq!(nav.key(&menu, MenuKey::Enter), Outcome::Activate(vec![0]));
    }

    #[test]
    fn a_row_with_a_submenu_opens_its_page_on_enter_and_on_right() {
        let menu = menu();
        let mut nav = DeskNav::default();
        nav.key(&menu, MenuKey::Up);
        nav.key(&menu, MenuKey::Up);
        assert_eq!(nav.key(&menu, MenuKey::Right), Outcome::Handled);
        assert_eq!(nav.path(), &[3]);
        let change = nav.change().expect("the page slides");
        assert_eq!((change.direction, change.from.as_slice()), (1, &[][..]));
        assert!(!nav.keyboard(), "a landed page clears the highlight");
        assert_eq!(highlighted_row(&nav), None);
        // Keys wait for the slide: the rows are disabled meanwhile.
        assert_eq!(nav.key(&menu, MenuKey::Down), Outcome::Handled);
        assert_eq!(highlighted_row(&nav), None);
        nav.finish_page();
        nav.key(&menu, MenuKey::Down);
        assert_eq!(
            nav.key(&menu, MenuKey::Enter),
            Outcome::Activate(vec![3, 0])
        );
    }

    #[test]
    fn right_on_a_row_without_children_does_nothing() {
        let menu = menu();
        let mut nav = DeskNav::default();
        nav.key(&menu, MenuKey::Down);
        assert_eq!(nav.key(&menu, MenuKey::Right), Outcome::Handled);
        assert!(nav.path().is_empty());
    }

    #[test]
    fn left_goes_back_a_page_and_closes_from_the_first() {
        let menu = menu();
        let mut nav = DeskNav::default();
        nav.key(&menu, MenuKey::Up);
        nav.key(&menu, MenuKey::Up);
        nav.key(&menu, MenuKey::Enter);
        nav.finish_page();
        assert_eq!(nav.key(&menu, MenuKey::Left), Outcome::Handled);
        assert!(nav.path().is_empty());
        assert_eq!(nav.change().map(|change| change.direction), Some(-1));
        nav.finish_page();
        assert_eq!(nav.key(&menu, MenuKey::Left), Outcome::Close);
    }

    #[test]
    fn escape_closes_the_menu_even_from_a_submenu_and_mid_slide() {
        let menu = menu();
        let mut nav = DeskNav::default();
        nav.key(&menu, MenuKey::Up);
        nav.key(&menu, MenuKey::Up);
        nav.key(&menu, MenuKey::Enter);
        assert_eq!(nav.key(&menu, MenuKey::Escape), Outcome::Close);
        nav.finish_page();
        assert_eq!(nav.key(&menu, MenuKey::Escape), Outcome::Close);
    }

    #[test]
    fn a_menu_with_a_current_choice_opens_with_that_row_lit_and_the_arrows_go_on_from_it() {
        let menu = menu().choice(4);
        let mut nav = DeskNav::opening(&menu);
        assert!(
            nav.keyboard(),
            "the current choice is lit as the menu opens"
        );
        assert_eq!(highlighted_row(&nav), Some(4));
        nav.key(&menu, MenuKey::Up);
        assert_eq!(highlighted_row(&nav), Some(3));
    }

    #[test]
    fn a_current_choice_that_cannot_be_chosen_lights_nothing() {
        // Row 2 is disabled and row 40 is not there.
        assert_eq!(highlighted_row(&DeskNav::opening(&menu().choice(2))), None);
        assert_eq!(highlighted_row(&DeskNav::opening(&menu().choice(40))), None);
    }

    #[test]
    fn a_click_clears_the_highlight() {
        let menu = menu();
        let mut nav = DeskNav::default();
        nav.key(&menu, MenuKey::Down);
        nav.pointer_activate();
        assert!(!nav.keyboard());
        assert_eq!(highlighted_row(&nav), None);
    }

    #[test]
    fn a_menu_of_nothing_choosable_lights_nothing() {
        let menu = desk_menu(vec![
            desk_menu_separator(),
            desk_menu_item("A", |_| {}).disabled(),
        ]);
        let mut nav = DeskNav::default();
        nav.key(&menu, MenuKey::Down);
        assert_eq!(highlighted_row(&nav), None);
    }

    fn stack() -> DeskMenu {
        desk_menu(vec![
            desk_menu_item("Pin", |_| {}),
            desk_menu_separator(),
            desk_menu_section("Windows"),
            desk_menu_item("A window", |_| {})
                .button(desk_row_button(RowGlyph::More, "Actions", |_| {}))
                .button(desk_row_button(RowGlyph::Close, "Close", |_| {})),
        ])
        .stack()
    }

    #[test]
    fn a_stack_has_no_left_or_right_and_tab_walks_the_buttons_too() {
        let menu = stack();
        let mut nav = DeskNav::default();
        assert_eq!(nav.key(&menu, MenuKey::Left), Outcome::Ignored);
        assert_eq!(nav.key(&menu, MenuKey::Right), Outcome::Ignored);
        nav.key(&menu, MenuKey::Down);
        nav.key(&menu, MenuKey::Down);
        assert_eq!(
            highlighted_row(&nav),
            Some(3),
            "sections and separators are skipped"
        );
        nav.key(&menu, MenuKey::Tab);
        assert_eq!(
            nav.highlighted(),
            Some(Stop {
                row: 3,
                button: Some(0)
            })
        );
        nav.key(&menu, MenuKey::Tab);
        assert_eq!(
            nav.highlighted(),
            Some(Stop {
                row: 3,
                button: Some(1)
            })
        );
        assert_eq!(
            nav.key(&menu, MenuKey::Tab),
            Outcome::Ignored,
            "past the last stop focus leaves"
        );
        assert_eq!(
            nav.key(&menu, MenuKey::Enter),
            Outcome::Button { row: 3, button: 1 }
        );
        nav.key(&menu, MenuKey::ShiftTab);
        nav.key(&menu, MenuKey::ShiftTab);
        assert_eq!(
            nav.highlighted(),
            Some(Stop {
                row: 3,
                button: None
            })
        );
    }
}
