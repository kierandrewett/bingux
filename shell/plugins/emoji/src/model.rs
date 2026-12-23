//! The picker's state and the keys that drive it: `EmojiPicker.qml:15-35,196-224,309-345,361-368,503-750`.
//!
//! A model with no clock and no tree. It holds what the QML's root holds (the query, the category, the chosen index, the skin
//! tone, the recents, where the keyboard is) and answers a key with what the host does next ([`Verdict`]). The surface draws
//! [`Picker::view`] and sends the pointer's actions back to the methods here.

use std::rc::Rc;

use bingux_ui::desktop::{
    EMOJI_CATEGORIES, EMOJI_COLUMNS, EmojiCell, EmojiFocus, EmojiView, SKIN_TONES,
};

use crate::catalogue::{Catalogue, Found, remember};

/// What the footer says Enter does (`insertOnSelect` is true: `EmojiPicker.qml:743`).
const HINT: &str = "Enter to insert";
/// What the grid says when there is nothing in it, and no error to say instead (`:728`).
const EMPTY_RECENT: &str = "Your recent emoji will appear here";
const EMPTY: &str = "No matching emoji";
/// What the footer and the grid say when the catalogue could not be read (`:473`).
pub const LOAD_ERROR: &str = "Could not load emoji.";

/// What a key does to the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The picker did not take it: the tree's field gets it, as a typed key or an edit.
    Pass,
    /// The picker took it.
    Taken,
    /// The picker closes.
    Close,
    /// An emoji was chosen: it is in the recents, and the picker closes.
    Chose(String),
}

/// The modifier keys held with a key that the picker cares about: Shift turns Tab into Back-Tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    /// Shift.
    pub shift: bool,
}

/// The picker's state.
#[derive(Debug)]
pub struct Picker {
    catalogue: Option<Rc<Catalogue>>,
    recent: Vec<String>,
    tone: usize,
    query: String,
    category: &'static str,
    results: Rc<Vec<EmojiCell>>,
    selected: usize,
    focus: EmojiFocus,
    error: String,
    reveal: u64,
    reset: u64,
}

impl Picker {
    /// A picker over `catalogue`: `None` when the catalogue could not be read, which the grid and the footer say.
    pub fn new(catalogue: Option<Rc<Catalogue>>, recent: Vec<String>, tone: usize) -> Self {
        let mut picker = Self {
            error: if catalogue.is_none() {
                LOAD_ERROR.to_owned()
            } else {
                String::new()
            },
            catalogue,
            recent,
            tone: tone.min(SKIN_TONES.len() - 1),
            query: String::new(),
            category: "",
            results: Rc::new(Vec::new()),
            selected: 0,
            focus: EmojiFocus::Search,
            reveal: 0,
            reset: 0,
        };
        picker.recompute();
        picker
    }

    /// A picker whose catalogue is still being read on another thread: it shows no emoji and no error until
    /// [`set_catalogue`](Self::set_catalogue) says what became of it.
    pub fn loading(recent: Vec<String>, tone: usize) -> Self {
        let mut picker = Self::new(None, recent, tone);
        picker.error.clear();
        picker
    }

    /// The catalogue arrived (`Some`) or could not be read (`None`, which the grid and the footer say), and the results follow it.
    pub fn set_catalogue(&mut self, catalogue: Option<Rc<Catalogue>>) {
        self.error = if catalogue.is_none() {
            LOAD_ERROR.to_owned()
        } else {
            String::new()
        };
        self.catalogue = catalogue;
        self.recompute();
    }

    /// `showPicker`: an empty query, all emoji, the first chosen, the keyboard in the field.
    pub fn open(&mut self) {
        self.query.clear();
        self.category = "";
        if self.catalogue.is_some() {
            self.error.clear();
        }
        self.focus = EmojiFocus::Search;
        self.recompute();
    }

    /// The picker closed: the row of tones goes with it (`onVisibleChanged`).
    pub fn closed(&mut self) {
        if self.tone_open() {
            self.focus = EmojiFocus::Search;
        }
    }

    /// The results are new (the query, the category, the tone or the recents changed): the first is chosen and the grid is at its
    /// top (`onResultsChanged`).
    fn recompute(&mut self) {
        let found: Vec<Found> = match &self.catalogue {
            Some(catalogue) => {
                catalogue.search(&self.query, self.category, &self.recent, self.tone)
            }
            None => Vec::new(),
        };
        self.results = Rc::new(
            found
                .into_iter()
                .map(|found| EmojiCell {
                    emoji: found.emoji,
                    name: found.name,
                })
                .collect(),
        );
        self.selected = 0;
        self.reset += 1;
    }

    /// What the picker shows.
    pub fn view(&self) -> EmojiView {
        EmojiView {
            query: self.query.clone(),
            cells: Rc::clone(&self.results),
            selected: self.selected,
            category: self.category.to_owned(),
            tone: self.tone,
            tone_open: self.tone_open(),
            focus: self.focus,
            error: self.error.clone(),
            empty: if self.category == "recent" && self.query.trim().is_empty() {
                EMPTY_RECENT.to_owned()
            } else {
                EMPTY.to_owned()
            },
            hint: HINT.to_owned(),
            reveal: self.reveal,
            reset: self.reset,
        }
    }

    /// Says why a choice could not be inserted, in the footer (`insertionFailed`): the picker stays up.
    pub fn fail(&mut self, message: &str) {
        self.error = message.to_owned();
    }

    /// The query, for the status.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The chosen emoji's glyph.
    pub fn selected_emoji(&self) -> Option<&str> {
        self.results
            .get(self.selected)
            .map(|cell| cell.emoji.as_str())
    }

    /// How many results there are.
    pub fn count(&self) -> usize {
        self.results.len()
    }

    /// How many emoji the catalogue has.
    pub fn catalogue_len(&self) -> usize {
        self.catalogue
            .as_ref()
            .map_or(0, |catalogue| catalogue.len())
    }

    /// The error shown.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// The recents, newest first.
    pub fn recent(&self) -> &[String] {
        &self.recent
    }

    /// The skin tone, 0 to 5.
    pub fn tone(&self) -> usize {
        self.tone
    }

    /// Where the keyboard is.
    pub fn focus(&self) -> EmojiFocus {
        self.focus
    }

    /// Whether the row of tones is open: while it is, the keyboard is on one of its options.
    pub fn tone_open(&self) -> bool {
        matches!(self.focus, EmojiFocus::ToneOption(_))
    }

    /// The category's id.
    pub fn category(&self) -> &str {
        self.category
    }

    /// The text of the field changed (`onTextEdited`).
    pub fn set_query(&mut self, query: String) {
        if self.query != query {
            self.query = query;
            self.recompute();
        }
    }

    /// `moveSelection`.
    fn move_selection(&mut self, delta: isize) {
        let last = self.results.len().saturating_sub(1) as isize;
        self.selected = (self.selected as isize + delta).clamp(0, last.max(0)) as usize;
        self.reveal += 1;
    }

    /// `focusCategory`: the selected category's button has the keyboard, with its ring.
    fn focus_category(&mut self) {
        self.focus = EmojiFocus::Category;
    }

    /// `moveCategory`: the next category or the one before, wrapping; the keyboard follows.
    fn move_category(&mut self, delta: isize) {
        let count = EMOJI_CATEGORIES.len() as isize;
        let current = EMOJI_CATEGORIES
            .iter()
            .position(|category| category.id == self.category)
            .unwrap_or(0) as isize;
        let next = &EMOJI_CATEGORIES[((current + delta + count) % count) as usize];
        self.category = next.id;
        self.recompute();
        self.focus_category();
    }

    /// `enterGrid`: back to the field with the first emoji chosen and the grid at its top.
    fn enter_grid(&mut self) {
        self.selected = 0;
        self.reset += 1;
        self.focus = EmojiFocus::Search;
    }

    fn focus_field(&mut self) {
        self.focus = EmojiFocus::Search;
    }

    /// The pointer came over the emoji at `index`.
    pub fn hover(&mut self, index: usize) {
        if index < self.results.len() {
            self.selected = index;
        }
    }

    /// A category was pressed: it is chosen and the keyboard goes back to the field.
    pub fn pick_category(&mut self, id: &str) {
        if let Some(category) = EMOJI_CATEGORIES.iter().find(|category| category.id == id) {
            self.category = category.id;
            self.recompute();
        }
        self.focus_field();
    }

    /// The tone button was pressed or activated: the row opens (a press on it while it is open leaves it open: the QML's
    /// press outside closes the popup and the click opens it again) and the chosen tone has the keyboard.
    pub fn open_tones(&mut self) {
        self.focus = EmojiFocus::ToneOption(self.tone);
    }

    /// The row of tones closes and the keyboard goes back to the field (`onClosed`).
    pub fn close_tones(&mut self) {
        if self.tone_open() {
            self.focus_field();
        }
    }

    /// A tone was chosen: the grid shows it and is at its top.
    pub fn pick_tone(&mut self, index: usize) -> bool {
        let index = index.min(SKIN_TONES.len() - 1);
        let changed = self.tone != index;
        self.tone = index;
        self.focus_field();
        // The results are a new list whatever the tone was before.
        self.recompute();
        changed
    }

    /// `choose`: the chosen emoji goes to the front of the recents, and the picker closes with it.
    pub fn choose(&mut self) -> Verdict {
        let Some(emoji) = self.selected_emoji().map(str::to_owned) else {
            return Verdict::Taken;
        };
        self.recent = remember(&self.recent, &emoji);
        Verdict::Chose(emoji)
    }

    /// The emoji at `index` was pressed.
    pub fn press(&mut self, index: usize) -> Verdict {
        if index >= self.results.len() {
            return Verdict::Taken;
        }
        self.selected = index;
        self.choose()
    }

    /// A key went down. `key` is the keysym name (`Left`, `Return`, `ISO_Left_Tab`, `space`).
    pub fn key(&mut self, key: &str, held: Held) -> Verdict {
        let enter = matches!(key, "Return" | "KP_Enter");
        let back_tab = key == "ISO_Left_Tab" || (key == "Tab" && held.shift);
        let tab = key == "Tab" && !held.shift;
        match self.focus {
            EmojiFocus::Search => match key {
                "Left" => self.move_selection(-1),
                "Right" => self.move_selection(1),
                "Down" => self.move_selection(EMOJI_COLUMNS as isize),
                "Up" => {
                    if self.selected < EMOJI_COLUMNS {
                        self.focus_category();
                    } else {
                        self.move_selection(-(EMOJI_COLUMNS as isize));
                    }
                }
                "Escape" => return Verdict::Close,
                _ if enter => return self.choose(),
                _ if tab => {
                    self.focus = EmojiFocus::Tone;
                }
                // Shift+Tab leaves the first place of the chain for the last.
                _ if back_tab => self.focus_category(),
                // A typed key, an edit or a chord of the field's.
                _ => return Verdict::Pass,
            },
            EmojiFocus::Tone => match key {
                "Escape" => return Verdict::Close,
                "space" => self.open_tones(),
                _ if enter => self.open_tones(),
                _ if tab => self.focus_category(),
                _ if back_tab => self.focus_field(),
                _ => {}
            },
            EmojiFocus::Category => match key {
                "Left" => self.move_category(-1),
                "Right" => self.move_category(1),
                "Down" => self.enter_grid(),
                "Up" => self.focus_field(),
                "Escape" => return Verdict::Close,
                // A button is activated by Space as well: it chooses the category and returns to the field.
                "space" => {
                    let id = self.category;
                    self.pick_category(id);
                }
                _ if enter || tab => self.enter_grid(),
                _ if back_tab => self.focus_field(),
                _ => {}
            },
            EmojiFocus::ToneOption(at) => match key {
                "Left" => self.focus = EmojiFocus::ToneOption((at + 5) % 6),
                "Right" => self.focus = EmojiFocus::ToneOption((at + 1) % 6),
                // The popup's own Escape closes it, and the picker stays.
                "Escape" => self.close_tones(),
                "space" => {
                    self.pick_tone(at);
                }
                _ if enter => {
                    self.pick_tone(at);
                }
                _ => {}
            },
        }
        Verdict::Taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker() -> Picker {
        let catalogue = Catalogue::bundled().expect("the catalogue loads");
        let mut picker = Picker::new(Some(Rc::new(catalogue)), Vec::new(), 0);
        picker.open();
        picker
    }

    fn press(picker: &mut Picker, keys: &[&str]) {
        for key in keys {
            picker.key(key, Held::default());
        }
    }

    #[test]
    fn it_opens_on_all_emoji_with_the_first_chosen_and_the_keyboard_in_the_field() {
        let picker = picker();
        let view = picker.view();
        assert_eq!(view.cells.len(), 1914);
        assert_eq!(view.selected, 0);
        assert_eq!(view.category, "");
        assert_eq!(view.focus, EmojiFocus::Search);
        assert_eq!(view.chosen().unwrap().name, "grinning face");
        assert_eq!(view.hint, "Enter to insert");
    }

    #[test]
    fn left_right_down_and_up_move_the_selection_and_stop_at_the_ends() {
        let mut picker = picker();
        press(&mut picker, &["Right", "Right", "Down"]);
        assert_eq!(picker.view().selected, 10);
        press(&mut picker, &["Left"]);
        assert_eq!(picker.view().selected, 9);
        press(&mut picker, &["Up"]);
        assert_eq!(picker.view().selected, 1);
        // Up from the first row goes to the category strip, which keeps the selection.
        press(&mut picker, &["Up"]);
        assert_eq!(picker.view().focus, EmojiFocus::Category);
        assert_eq!(picker.view().selected, 1);
        let mut picker = picker_with_query("smile");
        press(&mut picker, &["Down", "Right"]);
        assert_eq!(
            picker.view().selected,
            0,
            "one result: the end is the start"
        );
    }

    fn picker_with_query(query: &str) -> Picker {
        let mut picker = picker();
        picker.set_query(query.to_owned());
        picker
    }

    #[test]
    fn every_keyboard_move_asks_the_grid_to_bring_the_row_into_view_and_a_hover_does_not() {
        let mut picker = picker();
        let before = picker.view().reveal;
        picker.hover(5);
        assert_eq!(picker.view().reveal, before);
        assert_eq!(picker.view().selected, 5);
        press(&mut picker, &["Down"]);
        assert_eq!(picker.view().reveal, before + 1);
    }

    #[test]
    fn a_new_result_list_chooses_the_first_and_goes_to_the_top() {
        let mut picker = picker();
        press(&mut picker, &["Down", "Down"]);
        let reset = picker.view().reset;
        picker.set_query("cat".to_owned());
        let view = picker.view();
        assert_eq!(view.selected, 0);
        assert_eq!(view.reset, reset + 1);
        assert!(view.cells.len() < 1914);
        picker.set_query("cat".to_owned());
        assert_eq!(
            picker.view().reset,
            reset + 1,
            "the same text is not a new list"
        );
    }

    #[test]
    fn tab_walks_field_tone_button_categories_and_back_to_the_field() {
        let mut picker = picker();
        press(&mut picker, &["Tab"]);
        assert_eq!(picker.focus(), EmojiFocus::Tone);
        press(&mut picker, &["Tab"]);
        assert_eq!(picker.focus(), EmojiFocus::Category);
        press(&mut picker, &["Tab"]);
        assert_eq!(picker.focus(), EmojiFocus::Search);
        press(&mut picker, &["Tab", "ISO_Left_Tab"]);
        assert_eq!(picker.focus(), EmojiFocus::Search);
        picker.key("Tab", Held { shift: true });
        assert_eq!(
            picker.focus(),
            EmojiFocus::Category,
            "Shift+Tab from the field wraps"
        );
    }

    #[test]
    fn left_and_right_on_a_category_choose_the_next_and_wrap() {
        let mut picker = picker();
        press(&mut picker, &["Up", "Left"]);
        assert_eq!(
            picker.category(),
            "Flags",
            "from all emoji, Left wraps to the last"
        );
        press(&mut picker, &["Right"]);
        assert_eq!(picker.category(), "");
        press(&mut picker, &["Right"]);
        assert_eq!(picker.category(), "recent");
        assert_eq!(picker.focus(), EmojiFocus::Category);
        assert_eq!(picker.view().empty, "Your recent emoji will appear here");
        assert_eq!(picker.count(), 0);
        press(&mut picker, &["Down"]);
        assert_eq!(picker.focus(), EmojiFocus::Search);
        assert_eq!(picker.view().selected, 0);
    }

    #[test]
    fn the_tone_row_opens_on_the_chosen_tone_cycles_and_picks() {
        let mut picker = picker();
        press(&mut picker, &["Tab", "Return"]);
        assert!(picker.tone_open());
        assert_eq!(picker.focus(), EmojiFocus::ToneOption(0));
        press(&mut picker, &["Left"]);
        assert_eq!(picker.focus(), EmojiFocus::ToneOption(5), "it wraps");
        press(&mut picker, &["Right", "Right", "Right"]);
        assert_eq!(picker.focus(), EmojiFocus::ToneOption(2));
        press(&mut picker, &["Return"]);
        assert!(!picker.tone_open());
        assert_eq!(picker.tone(), 2);
        assert_eq!(picker.focus(), EmojiFocus::Search);
        let hands = picker_with_tone(3).search_for("thumbs up");
        assert_eq!(hands, "👍🏽");
    }

    fn picker_with_tone(tone: usize) -> Picker {
        let catalogue = Catalogue::bundled().unwrap();
        let mut picker = Picker::new(Some(Rc::new(catalogue)), Vec::new(), tone);
        picker.open();
        picker
    }

    impl Picker {
        fn search_for(mut self, query: &str) -> String {
            self.set_query(query.to_owned());
            self.selected_emoji().unwrap().to_owned()
        }
    }

    #[test]
    fn escape_in_the_tone_row_closes_only_the_row() {
        let mut picker = picker();
        press(&mut picker, &["Tab", "Return"]);
        assert_eq!(picker.key("Escape", Held::default()), Verdict::Taken);
        assert!(!picker.tone_open());
        assert_eq!(picker.focus(), EmojiFocus::Search);
        assert_eq!(picker.key("Escape", Held::default()), Verdict::Close);
    }

    #[test]
    fn enter_chooses_puts_the_emoji_first_in_the_recents_and_closes() {
        let mut picker = picker();
        press(&mut picker, &["Right"]);
        let verdict = picker.key("Return", Held::default());
        assert_eq!(verdict, Verdict::Chose("😃".to_owned()));
        assert_eq!(picker.recent(), ["😃"]);
        picker.open();
        let again = picker.press(0);
        assert_eq!(again, Verdict::Chose("😀".to_owned()));
        assert_eq!(picker.recent(), ["😀", "😃"]);
    }

    #[test]
    fn enter_with_no_result_does_nothing() {
        let mut picker = picker_with_query("notarealemojiword");
        assert_eq!(picker.count(), 0);
        assert_eq!(picker.key("Return", Held::default()), Verdict::Taken);
        assert!(picker.recent().is_empty());
    }

    #[test]
    fn typed_keys_and_edits_are_the_fields_while_the_keyboard_is_there_and_nobodys_elsewhere() {
        let mut picker = picker();
        assert_eq!(picker.key("a", Held::default()), Verdict::Pass);
        assert_eq!(picker.key("BackSpace", Held::default()), Verdict::Pass);
        press(&mut picker, &["Tab"]);
        assert_eq!(picker.key("a", Held::default()), Verdict::Taken);
    }

    #[test]
    fn a_missing_catalogue_says_so_in_the_grid_and_the_footer() {
        let mut picker = Picker::new(None, Vec::new(), 0);
        picker.open();
        let view = picker.view();
        assert!(view.cells.is_empty());
        assert_eq!(view.error, LOAD_ERROR);
    }

    #[test]
    fn a_catalogue_that_is_still_being_read_shows_nothing_and_then_what_arrived_or_the_error() {
        let mut picker = Picker::loading(Vec::new(), 0);
        picker.open();
        let view = picker.view();
        assert!(view.cells.is_empty());
        assert_eq!(view.error, "", "nothing is wrong yet");
        picker.set_catalogue(Some(Rc::new(Catalogue::bundled().unwrap())));
        assert!(picker.count() > 1000, "the emoji are there once it arrives");
        assert_eq!(picker.view().error, "");
        picker.set_catalogue(None);
        assert_eq!(picker.view().error, LOAD_ERROR);
        assert_eq!(picker.count(), 0);
    }

    #[test]
    fn a_category_press_chooses_it_and_returns_the_keyboard_to_the_field() {
        let mut picker = picker();
        press(&mut picker, &["Tab", "Tab"]);
        picker.pick_category("Flags");
        assert_eq!(picker.category(), "Flags");
        assert_eq!(picker.focus(), EmojiFocus::Search);
        assert!(picker.count() > 200);
    }
}
