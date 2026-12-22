//! What an open folder's card does (`DockFolderPopup.qml`): its pages, the pointer over its apps and the drag of an app inside it
//! and out of it, the options, the name being renamed and the keys.
//!
//! The card is pure: the plugin hands it what the dock knows of the folder ([`CardData`]) and the pointer in the card's own pixels,
//! and reads back the [`Event`]s that the dock must act on and the [`FolderCardView`] to draw. Time is the caller's, so a test with a
//! made-up clock sees the frames a person would.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use bingux_shell_host::Curve;
use bingux_ui::desktop::{
    CardCell, CardGeometry, CardIcon, CardPage, CellPlate, FOLDER_COLUMNS, FOLDER_PAGE_SIZE,
    FolderCardView, Indicators as UiIndicators, OptionsTarget,
};

use crate::effects::Intent;
use crate::folders::{self, Step};
use crate::indicators::Indicators;
use crate::motion::{Animated, sooner};
use crate::windows::WindowId;

/// How far the pointer must move with the button down before a press on an app is a drag (`Math.hypot(...) < 8`).
const DRAG_THRESHOLD: f64 = 8.0;
/// How far from the card an app can be dragged and still be over it (`cardContains(x, y, 6)`).
const MARGIN: f64 = 6.0;
/// How near a side the pointer must be to turn the page while it carries an app, and how long it waits for each turn.
const EDGE: f64 = 34.0;
const PAGE_DELAY: Duration = Duration::from_millis(550);
/// A swipe across the grid of at least this far turns the page.
const SWIPE: f64 = 35.0;
const FLIGHT_MS: u64 = 260;
const PAGE_MS: u64 = 260;
const OPTIONS_MS: u64 = 190;

/// One app of the folder, as the dock knows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardApp {
    pub id: String,
    pub icon: String,
    pub name: String,
    /// The app has the focused window (`folderAppState().active`).
    pub active: bool,
    /// Its windows, and which has the focus.
    pub windows: Vec<(WindowId, bool)>,
}

/// What the dock knows of the folder and of the drag that may be over the card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardData {
    pub name: String,
    pub colour: String,
    pub apps: Vec<CardApp>,
    /// The dock's icon size.
    pub dock_icon: f64,
    /// The app a drag of the dock carries, as an icon, and where the pointer is in the card's pixels.
    pub dock_drag: Option<(String, (f64, f64), f64)>,
    /// Where an app of the dock would be dropped in this folder, as an index into its apps.
    pub drop_index: Option<usize>,
}

/// What the dock must do for the card.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Open or focus an app, and close the card.
    Activate(String),
    /// Take an app out of the folder, next to it.
    Remove(String),
    /// Move an app within the folder to an index.
    MoveTo(String, usize),
    Recolour(String),
    Ungroup,
    /// The name was changed to this text.
    Rename(String),
    /// An app of the card is carried out of it: where the pointer is in the card's pixels, or `None` once it is back over the card.
    MemberOver(Option<(f64, f64)>),
    /// An app was dropped outside the card, at a point in the card's pixels.
    MemberDropped(String, (f64, f64)),
    /// The card asks to be closed (Escape).
    Close,
    /// A press outside the name field while it is renamed: the field loses its focus and what it holds is kept
    /// (`onActiveFocusChanged: endRename(true)`).
    CommitRename,
}

/// What the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Over {
    Nothing,
    Name,
    Options,
    Cell(usize),
    Remove(usize),
    Dot(usize),
    Swatch(usize),
    Ungroup,
}

/// A press that has not ended.
#[derive(Clone, Copy, Debug)]
enum Press {
    /// On an app: a click, or the start of a drag when the pointer moves far enough.
    Cell { index: usize, start: (f64, f64) },
    /// On the grid but not on an app: a swipe.
    Swipe { start: (f64, f64) },
    /// On a button; it acts when the button goes up over it.
    Button(Over),
}

/// An app carried out of its place.
#[derive(Clone, Copy, Debug)]
struct Carry {
    /// Its index in the folder's apps.
    index: usize,
    at: (f64, f64),
    /// Where in the folder it would land, while it is over the card.
    drop: Option<usize>,
}

/// The icon of an app a card carries.
#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    pub icon: String,
    /// The icon's centre in the card's pixels.
    pub at: (f64, f64),
    pub size: f64,
    pub opacity: f64,
}

/// An open folder's card.
pub struct FolderCard {
    pub folder: String,
    reduced: bool,
    /// The page the card is on, the page it still shows while it slides, and how far it has slid.
    page: usize,
    shown: usize,
    travel: f64,
    slide: Animated,
    sliding: bool,
    /// Each app's window dots, kept so they can run their own motion.
    dots: BTreeMap<String, Indicators>,
    options: Animated,
    options_open: bool,
    renaming: bool,
    keyboard: bool,
    focus: usize,
    over: Over,
    press: Option<Press>,
    carry: Option<Carry>,
    /// The page turn a carried app waits for at a side of the card: its direction and when it falls due.
    turn: Option<(i32, Instant)>,
    flight: Animated,
    /// Where the apps fly from: top left corners and sizes, on the output.
    from: Vec<(f64, f64, f64)>,
    /// Where the card's top left corner is on the output.
    origin: (f64, f64),
    events: Vec<Event>,
}

impl FolderCard {
    pub fn new(
        folder: &str,
        intent: Intent,
        from: Vec<(f64, f64, f64)>,
        reduced: bool,
        now: Instant,
    ) -> Self {
        let mut card = Self {
            folder: folder.to_owned(),
            reduced,
            page: 0,
            shown: 0,
            travel: 0.0,
            slide: Animated::at(0.0, now),
            sliding: false,
            dots: BTreeMap::new(),
            options: Animated::at(0.0, now),
            options_open: false,
            renaming: false,
            keyboard: false,
            focus: 0,
            over: Over::Nothing,
            press: None,
            carry: None,
            turn: None,
            flight: Animated::at(if reduced { 1.0 } else { 0.0 }, now),
            from,
            origin: (0.0, 0.0),
            events: Vec::new(),
        };
        if !reduced && !card.from.is_empty() {
            card.flight.go(now, 1.0, FLIGHT_MS, Curve::OutCubic);
        } else {
            card.flight = Animated::at(1.0, now);
        }
        card.apply(intent, now);
        card
    }

    /// What the dock asked for when it opened the folder (`applyIntent`).
    pub fn apply(&mut self, intent: Intent, now: Instant) {
        match intent {
            Intent::Rename => self.renaming = true,
            Intent::Colour => self.set_options(true, now),
            Intent::Keyboard => self.keyboard = true,
            Intent::Plain => {}
        }
    }

    pub fn renaming(&self) -> bool {
        self.renaming
    }

    pub fn set_origin(&mut self, origin: (f64, f64)) {
        self.origin = origin;
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    fn ms(&self, ms: u64) -> u64 {
        if self.reduced { 0 } else { ms }
    }

    fn set_options(&mut self, open: bool, now: Instant) {
        self.options_open = open;
        self.options.go(
            now,
            if open { 1.0 } else { 0.0 },
            self.ms(OPTIONS_MS),
            Curve::OutCubic,
        );
    }

    // ---- geometry -------------------------------------------------------------------------------------------------------

    fn pages(data: &CardData) -> usize {
        folders::page_count(data.apps.len())
    }

    fn shown_on(&self, data: &CardData, page: usize) -> usize {
        data.apps
            .len()
            .saturating_sub(page * FOLDER_PAGE_SIZE)
            .min(FOLDER_PAGE_SIZE)
    }

    /// The card's geometry: the grid of the page that shows and the options as open as they are.
    pub fn geometry(&self, data: &CardData, now: Instant) -> CardGeometry {
        CardGeometry::new(
            data.dock_icon as f32,
            Self::pages(data),
            self.shown_on(data, self.page),
            self.options.value(now) as f32,
        )
    }

    pub fn size(&self, data: &CardData, now: Instant) -> (f64, f64) {
        let geometry = self.geometry(data, now);
        (f64::from(geometry.width()), f64::from(geometry.height()))
    }

    fn local(&self, global: (f64, f64)) -> (f64, f64) {
        (global.0 - self.origin.0, global.1 - self.origin.1)
    }

    fn at(&self, data: &CardData, x: f64, y: f64, now: Instant) -> Over {
        let geometry = self.geometry(data, now);
        let inside = |(left, top, width, height): bn::CardRect| {
            x >= f64::from(left)
                && x < f64::from(left + width)
                && y >= f64::from(top)
                && y < f64::from(top + height)
        };
        if inside(geometry.name()) {
            return Over::Name;
        }
        if inside(geometry.options_button()) {
            return Over::Options;
        }
        let grid = geometry.grid();
        if inside(grid) {
            let index = self.page_cell(&geometry, x, y);
            if let Some(index) = index
                && index < self.shown_on(data, self.page)
            {
                if inside(geometry.remove(index)) {
                    return Over::Remove(index);
                }
                return Over::Cell(index);
            }
        }
        if Self::pages(data) > 1 {
            for page in 0..Self::pages(data) {
                if inside(geometry.dot(page)) {
                    return Over::Dot(page);
                }
            }
        }
        if self.options.value(now) > 0.0 {
            for index in 0..bn::swatches().len() {
                if inside(geometry.swatch(index)) {
                    return Over::Swatch(index);
                }
            }
            if inside(geometry.ungroup()) {
                return Over::Ungroup;
            }
        }
        Over::Nothing
    }

    /// The cell of the shown page under a point, as its place in the page.
    fn page_cell(&self, geometry: &CardGeometry, x: f64, y: f64) -> Option<usize> {
        let (left, top, ..) = geometry.grid();
        let column = ((x - f64::from(left)) / f64::from(geometry.cell_width())).floor();
        let row = ((y - f64::from(top)) / f64::from(geometry.cell_height())).floor();
        if column < 0.0 || row < 0.0 || column >= FOLDER_COLUMNS as f64 {
            return None;
        }
        Some(row as usize * FOLDER_COLUMNS + column as usize)
    }

    // ---- pages ----------------------------------------------------------------------------------------------------------

    /// Shows another page, sliding to it (`onPageChanged`).
    pub fn go_to_page(&mut self, data: &CardData, page: usize, now: Instant) {
        let page = page.min(Self::pages(data) - 1);
        if page == self.page {
            return;
        }
        let width = f64::from(self.geometry(data, now).grid().2);
        if self.reduced || self.flight.running(now) {
            self.page = page;
            self.shown = page;
            self.sliding = false;
            self.slide = Animated::at(0.0, now);
            return;
        }
        self.travel = if page > self.shown { 1.0 } else { -1.0 };
        self.page = page;
        self.sliding = true;
        self.slide = Animated::at(0.0, now);
        self.slide
            .go(now, -self.travel * width, PAGE_MS, Curve::OutCubic);
    }

    fn turn_page(&mut self, data: &CardData, by: i32, now: Instant) {
        let next = (self.page as i32 + by).clamp(0, Self::pages(data) as i32 - 1);
        self.go_to_page(data, next as usize, now);
    }

    // ---- pointer --------------------------------------------------------------------------------------------------------

    pub fn pointer_move(&mut self, data: &CardData, x: f64, y: f64, now: Instant) {
        if let Some(press) = self.press {
            match press {
                Press::Cell { index, start } => {
                    if self.carry.is_none() && (x - start.0).hypot(y - start.1) >= DRAG_THRESHOLD {
                        self.carry = Some(Carry {
                            index: self.page * FOLDER_PAGE_SIZE + index,
                            at: (x, y),
                            drop: Some(self.page * FOLDER_PAGE_SIZE + index),
                        });
                        self.keyboard = false;
                    }
                    if self.carry.is_some() {
                        self.move_carry(data, x, y, now);
                    }
                }
                Press::Swipe { .. } | Press::Button(_) => {}
            }
            return;
        }
        self.over = self.at(data, x, y, now);
    }

    fn move_carry(&mut self, data: &CardData, x: f64, y: f64, now: Instant) {
        let geometry = self.geometry(data, now);
        let inside = geometry.contains(x as f32, y as f32, MARGIN as f32);
        let Some(carry) = &mut self.carry else {
            return;
        };
        carry.at = (x, y);
        if inside {
            carry.drop = Some(geometry.index_at(x as f32, y as f32, self.page, data.apps.len()));
            let width = f64::from(geometry.width());
            let direction = if x < EDGE {
                -1
            } else if x > width - EDGE {
                1
            } else {
                0
            };
            self.events.push(Event::MemberOver(None));
            self.set_turn(direction, now);
        } else {
            carry.drop = None;
            self.events.push(Event::MemberOver(Some((x, y))));
            self.set_turn(0, now);
        }
    }

    fn set_turn(&mut self, direction: i32, now: Instant) {
        if self.turn.map(|(direction, _)| direction) == Some(direction)
            || (direction == 0 && self.turn.is_none())
        {
            return;
        }
        self.turn = (direction != 0).then_some((direction, now + PAGE_DELAY));
    }

    pub fn pointer_leave(&mut self) {
        if self.press.is_none() {
            self.over = Over::Nothing;
        }
    }

    pub fn pointer_button(&mut self, data: &CardData, x: f64, y: f64, pressed: bool, now: Instant) {
        if pressed {
            if self.renaming {
                // A press outside the field ends the rename (the field loses its focus).
                if self.at(data, x, y, now) != Over::Name {
                    self.events.push(Event::CommitRename);
                }
            }
            let over = self.at(data, x, y, now);
            self.over = over;
            self.press = Some(match over {
                Over::Cell(index) if index < self.shown_on(data, self.page) => {
                    self.keyboard = false;
                    Press::Cell {
                        index,
                        start: (x, y),
                    }
                }
                Over::Nothing => {
                    let grid = self.geometry(data, now).grid();
                    let in_grid = x >= f64::from(grid.0)
                        && x < f64::from(grid.0 + grid.2)
                        && y >= f64::from(grid.1)
                        && y < f64::from(grid.1 + grid.3);
                    if in_grid {
                        Press::Swipe { start: (x, y) }
                    } else {
                        return self.press = None;
                    }
                }
                other => Press::Button(other),
            });
            return;
        }
        let Some(press) = self.press.take() else {
            return;
        };
        let over = self.at(data, x, y, now);
        self.over = over;
        match press {
            Press::Cell { index, .. } => {
                if let Some(carry) = self.carry.take() {
                    self.finish_carry(data, carry, (x, y), now);
                } else if over == Over::Cell(index) {
                    let app = self.page * FOLDER_PAGE_SIZE + index;
                    if let Some(app) = data.apps.get(app) {
                        self.events.push(Event::Activate(app.id.clone()));
                    }
                }
            }
            Press::Swipe { start } => {
                let travelled = x - start.0;
                if travelled.abs() > SWIPE {
                    self.turn_page(data, if travelled < 0.0 { 1 } else { -1 }, now);
                }
            }
            Press::Button(target) if over == target => self.click(data, target, now),
            Press::Button(_) => {}
        }
    }

    fn click(&mut self, data: &CardData, target: Over, now: Instant) {
        match target {
            Over::Name => self.renaming = true,
            Over::Options => self.set_options(!self.options_open, now),
            Over::Remove(index) => {
                if let Some(app) = data.apps.get(self.page * FOLDER_PAGE_SIZE + index) {
                    self.events.push(Event::Remove(app.id.clone()));
                }
            }
            Over::Dot(page) => self.go_to_page(data, page, now),
            Over::Swatch(index) => {
                if let Some(name) = bn::swatches().get(index) {
                    self.events.push(Event::Recolour((*name).to_owned()));
                }
            }
            Over::Ungroup => self.events.push(Event::Ungroup),
            Over::Cell(_) | Over::Nothing => {}
        }
    }

    /// The end of a carry: inside the card the app takes the place it is over; outside it goes where the dock says.
    fn finish_carry(&mut self, data: &CardData, carry: Carry, at: (f64, f64), now: Instant) {
        self.turn = None;
        let geometry = self.geometry(data, now);
        let Some(app) = data.apps.get(carry.index) else {
            return;
        };
        if geometry.contains(at.0 as f32, at.1 as f32, MARGIN as f32) {
            self.events.push(Event::MemberOver(None));
            if let Some(target) = carry.drop {
                self.events.push(Event::MoveTo(
                    app.id.clone(),
                    target.min(data.apps.len().saturating_sub(1)),
                ));
            }
        } else {
            self.events.push(Event::MemberDropped(app.id.clone(), at));
        }
    }

    /// The pointer left a held press without ending it (a cancel): the carry stops.
    pub fn cancel(&mut self) {
        self.press = None;
        if self.carry.take().is_some() {
            self.events.push(Event::MemberOver(None));
        }
        self.turn = None;
    }

    pub fn wheel(&mut self, data: &CardData, dx: f64, dy: f64, now: Instant) {
        let delta = if dx != 0.0 { dx } else { dy };
        if delta != 0.0 {
            self.turn_page(data, if delta < 0.0 { -1 } else { 1 }, now);
        }
    }

    // ---- keys -----------------------------------------------------------------------------------------------------------

    /// A key while no field is being typed in. `key` is the keysym's name.
    pub fn key(&mut self, data: &CardData, key: &str, control: bool, now: Instant) {
        let count = data.apps.len();
        let step = match key {
            "Left" => Some(Step::Left),
            "Right" => Some(Step::Right),
            "Up" => Some(Step::Up),
            "Down" => Some(Step::Down),
            "Home" => Some(Step::Home),
            "End" => Some(Step::End),
            _ => None,
        };
        if let Some(step) = step {
            if control && self.keyboard && count > 0 && !matches!(step, Step::Home | Step::End) {
                if let Some(target) = folders::step(self.focus, step, count)
                    && target != self.focus
                    && let Some(app) = data.apps.get(self.focus)
                {
                    self.events.push(Event::MoveTo(app.id.clone(), target));
                    self.focus = target;
                    self.go_to_page(data, folders::page_of(target), now);
                }
            } else if !self.keyboard {
                self.keyboard = true;
            } else if let Some(target) = folders::step(self.focus, step, count) {
                self.focus = target;
                self.go_to_page(data, folders::page_of(target), now);
            }
            return;
        }
        match key {
            "Return" | "KP_Enter" | "space" => {
                if !self.keyboard {
                    self.keyboard = true;
                } else if let Some(app) = data.apps.get(self.focus) {
                    self.events.push(Event::Activate(app.id.clone()));
                }
            }
            "Delete" | "BackSpace" => {
                if self.keyboard
                    && let Some(app) = data.apps.get(self.focus)
                {
                    self.events.push(Event::Remove(app.id.clone()));
                }
            }
            "F2" => self.renaming = true,
            "Escape" => self.events.push(Event::Close),
            "Page_Down" => self.turn_page(data, 1, now),
            "Page_Up" => self.turn_page(data, -1, now),
            _ => {}
        }
    }

    /// The field ended: with the text when it was entered or lost its focus, without it for Escape.
    pub fn end_rename_with(&mut self, text: Option<String>) {
        if !self.renaming {
            return;
        }
        self.renaming = false;
        if let Some(text) = text {
            self.events.push(Event::Rename(text));
        }
    }

    /// The apps of the folder changed: the focus and the page stay inside it.
    pub fn sync(&mut self, data: &CardData, now: Instant) {
        let pages = Self::pages(data);
        if self.page >= pages {
            self.go_to_page(data, pages - 1, now);
        }
        self.focus = self.focus.min(data.apps.len().saturating_sub(1));
        let live: Vec<&str> = data.apps.iter().map(|app| app.id.as_str()).collect();
        self.dots.retain(|id, _| live.contains(&id.as_str()));
        for app in &data.apps {
            let dots = self
                .dots
                .entry(app.id.clone())
                .or_insert_with(|| Indicators::new(now, self.reduced));
            dots.update(&app.windows, false, now);
        }
    }

    // ---- time -----------------------------------------------------------------------------------------------------------

    pub fn tick(&mut self, data: &CardData, now: Instant) {
        if self.sliding && !self.slide.running(now) {
            self.sliding = false;
            self.shown = self.page;
            self.slide = Animated::at(0.0, now);
        }
        if !self.sliding {
            self.shown = self.page;
        }
        if let Some((direction, due)) = self.turn
            && due <= now
        {
            self.turn = Some((direction, now + PAGE_DELAY));
            self.turn_page(data, direction, now);
        }
        for dots in self.dots.values_mut() {
            dots.tick(now);
        }
    }

    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        let mut due = self.turn.map(|(_, due)| due);
        if self.flight.running(now)
            || self.slide.running(now)
            || self.options.running(now)
            || self.sliding
        {
            due = sooner(due, Some(now));
        }
        for dots in self.dots.values() {
            if dots.running(now) {
                due = sooner(due, Some(now));
            }
        }
        due
    }

    // ---- the frame ------------------------------------------------------------------------------------------------------

    /// The frame at `now`. `rename` is the field's state, when there is one.
    pub fn view(
        &self,
        data: &CardData,
        rename: Option<bingux_ui::desktop::Rename>,
        now: Instant,
    ) -> FolderCardView {
        let geometry = self.geometry(data, now);
        let flight = self.flight.value(now) as f32;
        let carrying = self.carry.is_some();
        let dock_drop = data.dock_drag.is_some();
        let outside = self.carry.is_some_and(|carry| carry.drop.is_none());
        let layer = |page: usize, shift: f32| CardPage {
            shift,
            cells: self.cells(data, page, now, carrying),
        };
        let slide = self.slide.value(now) as f32;
        let width = geometry.grid().2;
        let pages = if self.sliding {
            vec![
                layer(self.shown, slide),
                layer(self.page, slide + self.travel as f32 * width),
            ]
        } else {
            vec![layer(self.page, 0.0)]
        };
        let hover_option = |over: Over| match over {
            Over::Swatch(index) => Some(OptionsTarget::Swatch(index)),
            Over::Ungroup => Some(OptionsTarget::Ungroup),
            _ => None,
        };
        let flying = if flight < 1.0 {
            self.flying(data, &geometry, f64::from(flight))
        } else {
            Vec::new()
        };
        // The icon of an app carried by this card is not here: it is a card of its own ([`FolderCard::carried`]), free to follow
        // the pointer across the output as `DockFolderPopup.qml:281-293` draws it on the whole output's layer.
        let mut carried = Vec::new();
        if let Some((icon, at, size)) = &data.dock_drag {
            carried.push(CardIcon {
                icon: icon.clone(),
                x: (at.0 - size / 2.0) as f32,
                y: (at.1 - size / 2.0) as f32,
                size: *size as f32,
                scale: 1.08,
                opacity: 1.0,
            });
        }
        let _ = dock_drop;
        FolderCardView {
            geometry,
            name: data.name.clone(),
            rename: rename.filter(|_| self.renaming),
            name_hover: self.over == Over::Name,
            count: if outside {
                bn::RELEASE_TO_TAKE_OUT.to_owned()
            } else {
                bn::apps_label(data.apps.len())
            },
            count_strong: outside,
            colour: data.colour.clone(),
            options_hover: self.over == Over::Options,
            pages,
            page: self.page,
            swatches: bn::swatches()
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            flight,
            flying,
            carried,
            options_target: hover_option(self.over),
            ungroup_label: bn::UNGROUP.to_owned(),
        }
    }

    fn cells(&self, data: &CardData, page: usize, now: Instant, carrying: bool) -> Vec<CardCell> {
        let first = page * FOLDER_PAGE_SIZE;
        let shown = self.shown_on(data, page);
        (0..shown)
            .filter_map(|index| {
                let app = data.apps.get(first + index)?;
                let at = first + index;
                let lifted = self.carry.is_some_and(|carry| carry.index == at);
                let drop = data.drop_index == Some(at)
                    || self
                        .carry
                        .is_some_and(|carry| carry.drop == Some(at) && carry.index != at);
                let hovered = matches!(self.over, Over::Cell(i) | Over::Remove(i) if i == index && page == self.page);
                let plate = if drop {
                    CellPlate::Drop
                } else if app.active {
                    CellPlate::Active
                } else if hovered && !carrying {
                    CellPlate::Hover
                } else {
                    CellPlate::Clear
                };
                let focused = self.keyboard && self.focus == at;
                let remove = ((hovered || focused) && !carrying && data.dock_drag.is_none())
                    .then(|| self.over == Over::Remove(index));
                Some(CardCell {
                    icon: app.icon.clone(),
                    name: app.name.clone(),
                    plate,
                    focused,
                    lifted,
                    indicators: self
                        .dots
                        .get(&app.id)
                        .map_or_else(UiIndicators::default, |dots| dots.view(now).into()),
                    remove,
                })
            })
            .collect()
    }

    /// The apps in flight between the dock's tile and the grid.
    fn flying(&self, data: &CardData, geometry: &CardGeometry, progress: f64) -> Vec<CardIcon> {
        let count = self.from.len().min(FOLDER_PAGE_SIZE).min(data.apps.len());
        (0..count)
            .map(|index| {
                let (from_x, from_y, from_size) = self.from[index];
                let from = self.local((from_x, from_y));
                let to = geometry.icon_rect(index);
                let size = from_size + (f64::from(geometry.icon) - from_size) * progress;
                CardIcon {
                    icon: data.apps[index].icon.clone(),
                    x: (from.0 + (f64::from(to.0) - from.0) * progress) as f32,
                    y: (from.1 + (f64::from(to.1) - from.1) * progress) as f32,
                    size: size as f32,
                    scale: 1.0,
                    opacity: 1.0,
                }
            })
            .collect()
    }

    /// Where the card's drop index is for a point of the card (what the dock's own drag asks).
    pub fn index_at(&self, data: &CardData, x: f64, y: f64, now: Instant) -> usize {
        self.geometry(data, now)
            .index_at(x as f32, y as f32, self.page, data.apps.len())
    }

    /// A drag of the dock is over the card at `x`: a side turns the page after a pause.
    pub fn dock_drag_over(&mut self, data: &CardData, x: Option<f64>, now: Instant) {
        let width = f64::from(self.geometry(data, now).width());
        let direction = match x {
            Some(x) if x < EDGE => -1,
            Some(x) if x > width - EDGE => 1,
            _ => 0,
        };
        self.set_turn(direction, now);
    }

    pub fn page(&self) -> usize {
        self.page
    }

    pub fn is_carrying(&self) -> bool {
        self.carry.is_some()
    }

    /// The icon of the app this card carries (`DockFolderPopup.qml:281-293`): its picture, its centre in the card's pixels, its
    /// side (the card's icon size, scaled by 1.08) and its opacity (0.8 once it is outside the card).
    pub fn carried(&self, data: &CardData, now: Instant) -> Option<Carried> {
        let carry = self.carry?;
        let app = data.apps.get(carry.index)?;
        let size = f64::from(self.geometry(data, now).icon) * 1.08;
        Some(Carried {
            icon: app.icon.clone(),
            at: carry.at,
            size,
            opacity: if carry.drop.is_none() { 0.8 } else { 1.0 },
        })
    }
}

/// The card's words and lists, kept together so a catalogue can replace them.
mod bn {
    pub use bingux_ui::desktop::CardRect;

    pub const RELEASE_TO_TAKE_OUT: &str = "Release to take out of the folder";
    pub const UNGROUP: &str = "Ungroup";

    pub fn apps_label(count: usize) -> String {
        format!("{count} apps")
    }

    /// The colours a folder can be (`DockFolders.COLOURS`).
    pub fn swatches() -> &'static [&'static str] {
        &[
            "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate",
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(count: usize) -> CardData {
        CardData {
            name: "Tools".into(),
            colour: "blue".into(),
            apps: (0..count)
                .map(|index| CardApp {
                    id: format!("app{index}"),
                    icon: "utilities-terminal".into(),
                    name: format!("App {index}"),
                    ..CardApp::default()
                })
                .collect(),
            dock_icon: 56.0,
            ..CardData::default()
        }
    }

    fn card(data: &CardData, now: Instant) -> FolderCard {
        FolderCard::new("folder:t", Intent::Plain, Vec::new(), false, now)
            .tap(|card| card.sync(data, now))
    }

    trait Tap: Sized {
        fn tap(mut self, run: impl FnOnce(&mut Self)) -> Self {
            run(&mut self);
            self
        }
    }
    impl Tap for FolderCard {}

    /// The middle of the app at `index` of the shown page, in the card's pixels.
    fn middle(card: &FolderCard, data: &CardData, index: usize, now: Instant) -> (f64, f64) {
        let geometry = card.geometry(data, now);
        let (x, y) = geometry.cell(index);
        (
            f64::from(x + geometry.cell_width() / 2.0),
            f64::from(y + geometry.cell_height() / 2.0),
        )
    }

    fn click(card: &mut FolderCard, data: &CardData, at: (f64, f64), now: Instant) {
        card.pointer_move(data, at.0, at.1, now);
        card.pointer_button(data, at.0, at.1, true, now);
        card.pointer_button(data, at.0, at.1, false, now);
    }

    #[test]
    fn a_click_on_an_app_opens_it() {
        let now = Instant::now();
        let data = data(4);
        let mut card = card(&data, now);
        let at = middle(&card, &data, 2, now);
        click(&mut card, &data, at, now);
        assert_eq!(card.take_events(), [Event::Activate("app2".into())]);
    }

    #[test]
    fn the_apps_fly_out_of_the_tile_over_260_ms_and_at_once_under_reduced_motion() {
        let now = Instant::now();
        let data = data(3);
        let from = vec![(10.0, 10.0, 12.0); 3];
        let card = FolderCard::new("folder:t", Intent::Plain, from.clone(), false, now);
        assert_eq!(card.view(&data, None, now).flight, 0.0);
        let half = card.view(&data, None, now + Duration::from_millis(130));
        assert!(half.flight > 0.0 && half.flight < 1.0, "{}", half.flight);
        assert_eq!(half.flying.len(), 3);
        let done = card.view(&data, None, now + Duration::from_millis(300));
        assert_eq!(done.flight, 1.0);
        assert!(done.flying.is_empty());
        let reduced = FolderCard::new("folder:t", Intent::Plain, from, true, now);
        assert_eq!(reduced.view(&data, None, now).flight, 1.0);
    }

    #[test]
    fn an_app_dragged_eight_pixels_is_carried_and_dropped_where_the_pointer_is() {
        let now = Instant::now();
        let data = data(6);
        let mut card = card(&data, now);
        let from = middle(&card, &data, 0, now);
        let to = middle(&card, &data, 4, now);
        card.pointer_move(&data, from.0, from.1, now);
        card.pointer_button(&data, from.0, from.1, true, now);
        card.pointer_move(&data, from.0 + 4.0, from.1, now);
        assert!(!card.is_carrying(), "four pixels are a click still");
        card.pointer_move(&data, from.0 + 9.0, from.1, now);
        assert!(card.is_carrying());
        card.pointer_move(&data, to.0, to.1, now);
        card.pointer_button(&data, to.0, to.1, false, now);
        let events = card.take_events();
        assert!(
            events.contains(&Event::MoveTo("app0".into(), 4)),
            "{events:?}"
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::Activate(_)))
        );
    }

    /// `DockFolderPopup.qml:281-293`: the carried icon is the card's icon size scaled by 1.08, centred on the pointer wherever it
    /// is, whole while it is over the card and at 0.8 once it is outside. It is the host's free card, so the card's own frame
    /// holds no icon of it.
    #[test]
    fn the_carried_icon_follows_the_pointer_in_and_out_of_the_card() {
        let now = Instant::now();
        let data = data(3);
        let mut card = card(&data, now);
        assert!(card.carried(&data, now).is_none());
        let from = middle(&card, &data, 1, now);
        card.pointer_move(&data, from.0, from.1, now);
        card.pointer_button(&data, from.0, from.1, true, now);
        card.pointer_move(&data, from.0 + 20.0, from.1, now);
        let over = card.carried(&data, now).expect("carried");
        assert_eq!(over.at, (from.0 + 20.0, from.1));
        assert_eq!(over.opacity, 1.0);
        assert_eq!(over.size, f64::from(card.geometry(&data, now).icon) * 1.08);
        assert!(card.view(&data, None, now).carried.is_empty());
        let outside = (-200.0, 400.0);
        card.pointer_move(&data, outside.0, outside.1, now);
        let out = card.carried(&data, now).expect("carried");
        assert_eq!(out.at, outside);
        assert_eq!(out.opacity, 0.8);
        card.pointer_button(&data, outside.0, outside.1, false, now);
        assert!(card.carried(&data, now).is_none());
    }

    #[test]
    fn an_app_dropped_outside_the_card_is_reported_with_the_point() {
        let now = Instant::now();
        let data = data(3);
        let mut card = card(&data, now);
        let from = middle(&card, &data, 1, now);
        card.pointer_move(&data, from.0, from.1, now);
        card.pointer_button(&data, from.0, from.1, true, now);
        card.pointer_move(&data, from.0 + 20.0, from.1, now);
        let outside = (-200.0, 400.0);
        card.pointer_move(&data, outside.0, outside.1, now);
        let view = card.view(&data, None, now);
        assert!(
            view.count_strong,
            "the line under the name says it will be taken out"
        );
        card.pointer_button(&data, outside.0, outside.1, false, now);
        let events = card.take_events();
        assert!(
            events.contains(&Event::MemberOver(Some(outside))),
            "{events:?}"
        );
        assert!(
            events.contains(&Event::MemberDropped("app1".into(), outside)),
            "{events:?}"
        );
    }

    #[test]
    fn a_carried_app_at_a_side_turns_the_page_after_550_ms() {
        let now = Instant::now();
        let data = data(12);
        let mut card = card(&data, now);
        let from = middle(&card, &data, 0, now);
        card.pointer_move(&data, from.0, from.1, now);
        card.pointer_button(&data, from.0, from.1, true, now);
        card.pointer_move(&data, from.0 + 12.0, from.1, now);
        let edge = f64::from(card.geometry(&data, now).width()) - 10.0;
        card.pointer_move(&data, edge, from.1, now);
        card.tick(&data, now + Duration::from_millis(500));
        assert_eq!(card.page(), 0, "the turn waits");
        card.tick(&data, now + Duration::from_millis(560));
        assert_eq!(card.page(), 1);
    }

    #[test]
    fn the_name_is_renamed_from_a_click_and_the_text_is_reported() {
        let now = Instant::now();
        let data = data(3);
        let mut card = card(&data, now);
        let name = card.geometry(&data, now).name();
        click(
            &mut card,
            &data,
            (f64::from(name.0 + 20.0), f64::from(name.1 + 10.0)),
            now,
        );
        assert!(card.renaming());
        card.end_rename_with(Some("Work".into()));
        assert!(!card.renaming());
        assert_eq!(card.take_events(), [Event::Rename("Work".into())]);
        click(
            &mut card,
            &data,
            (f64::from(name.0 + 20.0), f64::from(name.1 + 10.0)),
            now,
        );
        card.end_rename_with(None);
        assert!(card.take_events().is_empty(), "Escape keeps the name");
    }

    #[test]
    fn a_press_outside_the_name_while_it_is_renamed_keeps_what_was_typed() {
        let now = Instant::now();
        let data = data(3);
        let mut card = FolderCard::new("folder:t", Intent::Rename, Vec::new(), true, now);
        card.sync(&data, now);
        assert!(card.renaming());
        let at = middle(&card, &data, 0, now);
        card.pointer_button(&data, at.0, at.1, true, now);
        assert_eq!(card.take_events(), [Event::CommitRename]);
    }

    #[test]
    fn the_keys_walk_the_apps_open_one_move_one_and_close_the_card() {
        let now = Instant::now();
        let data = data(5);
        let mut card = card(&data, now);
        card.key(&data, "Right", false, now);
        assert!(
            card.take_events().is_empty(),
            "the first arrow only starts the keyboard"
        );
        card.key(&data, "Right", false, now);
        card.key(&data, "Return", false, now);
        assert_eq!(card.take_events(), [Event::Activate("app1".into())]);
        card.key(&data, "Right", true, now);
        assert_eq!(card.take_events(), [Event::MoveTo("app1".into(), 2)]);
        card.key(&data, "Delete", false, now);
        assert_eq!(card.take_events(), [Event::Remove("app2".into())]);
        card.key(&data, "Escape", false, now);
        assert_eq!(card.take_events(), [Event::Close]);
    }

    #[test]
    fn the_options_open_and_a_swatch_recolours_and_ungroup_ungroups() {
        let now = Instant::now();
        let data = data(3);
        let mut card = FolderCard::new("folder:t", Intent::Colour, Vec::new(), true, now);
        card.sync(&data, now);
        let geometry = card.geometry(&data, now);
        assert_eq!(geometry.options, 1.0);
        let swatch = geometry.swatch(2);
        click(
            &mut card,
            &data,
            (f64::from(swatch.0 + 5.0), f64::from(swatch.1 + 5.0)),
            now,
        );
        assert_eq!(card.take_events(), [Event::Recolour("green".into())]);
        let ungroup = geometry.ungroup();
        click(
            &mut card,
            &data,
            (f64::from(ungroup.0 + 10.0), f64::from(ungroup.1 + 10.0)),
            now,
        );
        assert_eq!(card.take_events(), [Event::Ungroup]);
    }

    #[test]
    fn a_swipe_across_the_grid_turns_the_page() {
        let now = Instant::now();
        let data = data(12);
        let mut card = FolderCard::new("folder:t", Intent::Plain, Vec::new(), true, now);
        card.sync(&data, now);
        card.go_to_page(&data, 1, now);
        // The second page holds three apps: its second row is bare grid.
        let geometry = card.geometry(&data, now);
        let grid = geometry.grid();
        let (x, y) = (
            f64::from(grid.0 + 20.0),
            f64::from(grid.1 + geometry.cell_height() + 20.0),
        );
        card.pointer_button(&data, x, y, true, now);
        card.pointer_button(&data, x + 60.0, y, false, now);
        assert_eq!(card.page(), 0, "a swipe to the right goes back");
        card.wheel(&data, 0.0, 1.0, now);
        assert_eq!(card.page(), 1);
    }
}
