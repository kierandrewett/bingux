//! Borderless window chrome: a header bar that drags the window and the
//! minimise, maximise and close controls drawn as quiet circles.

use freya::prelude::*;

use crate::component::ComponentName;
use crate::controls::press::hit_area;
use crate::controls::{SpinnerSize, hover_tip, spinner};
use crate::icons::{self, Icon};
use crate::motion::Focusable;
use crate::shell::boundary::{BottomBarHost, ChromeItem, SwitcherRail, ViewSwitcher};
use crate::shell::pane_toggle::{PaneToggle, PanelSide};
use crate::style::*;
use crate::surface::{is_activation_key, use_tokens};
use crate::typography::{EMPHASIS, Ink};

/// Run `callback` with the winit window of the current Freya window.
#[cfg(feature = "winit")]
pub fn with_window(callback: impl FnOnce(&mut freya::winit::window::Window) + 'static) {
    use freya_winit::WinitPlatformExt as _;
    Platform::get().with_window(crate::host::window_id(), callback);
}

/// Starts a compositor move when the primary mouse button goes down on a
/// header bar. Controls inside the bar stop propagation first.
pub fn drag_on_pointer_down(event: Event<PointerEventData>) {
    if matches!(event.data(), PointerEventData::Mouse(_)) && event.data().is_primary() {
        crate::host::request(crate::host::WindowRequest::DragMove);
    }
}

/// Two presses of the primary button on a header bar this close together in time are a double click, if they are also within
/// [`TITLEBAR_DOUBLE_CLICK_REACH`] of each other.
pub const TITLEBAR_DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// How far apart, in logical pixels, two presses can be and still make a double click on a header bar: the distance at which a
/// press held and moved becomes a drag.
pub const TITLEBAR_DOUBLE_CLICK_REACH: f32 = 4.0;

/// The last press of the primary button on a header bar: when and where, in the window's logical pixels.
type Press = Option<(std::time::Instant, (f32, f32))>;

/// A press on a header bar, away from its controls. The primary button starts a compositor move
/// ([`drag_on_pointer_down`]), or, when it is the second press of a double click, asks for the titlebar's double-click action;
/// the middle and secondary buttons ask for theirs. What each action is belongs to the host of the window
/// ([`WindowRequest::Titlebar`](crate::host::WindowRequest::Titlebar)).
fn titlebar_pointer_down(event: Event<PointerEventData>, mut last: State<Press>) {
    use crate::host::{TitlebarClick, WindowRequest, request};
    let point = event.global_location();
    let at = (point.x as f32, point.y as f32);
    match event.data().button() {
        Some(MouseButton::Middle) => request(WindowRequest::Titlebar {
            click: TitlebarClick::Middle,
            at,
        }),
        Some(MouseButton::Right) => request(WindowRequest::Titlebar {
            click: TitlebarClick::Right,
            at,
        }),
        _ if event.data().is_primary() => {
            let now = std::time::Instant::now();
            let double = matches!(*last.peek(), Some((before, from))
                if now.duration_since(before) < TITLEBAR_DOUBLE_CLICK
                    && (at.0 - from.0).hypot(at.1 - from.1) <= TITLEBAR_DOUBLE_CLICK_REACH);
            if double {
                // Both presses are spent: a third starts a new pair.
                last.set(None);
                request(WindowRequest::Titlebar {
                    click: TitlebarClick::Double,
                    at,
                });
            } else {
                last.set(Some((now, at)));
                drag_on_pointer_down(event);
            }
        }
        _ => {}
    }
}

/// A header bar: the chrome above the content. Leading elements, a title (or
/// a view switcher) centred across the whole bar, and trailing elements.
/// Dragging the bar moves the window. A window gets one from
/// [`Screen`](crate::shell::Screen), which paints it in the chrome tone; see
/// `design/boundaries.md` for what belongs in each slot.
#[derive(Clone, PartialEq)]
pub struct HeaderBar {
    title: String,
    leading: Vec<Element>,
    trailing: Vec<Element>,
    background: Paint,
    title_slot: Option<Element>,
    tab_slot: Option<Element>,
    switcher: Option<ViewSwitcher>,
    /// Items that ride with the switcher: before it and after it in a
    /// phone's switcher row, in the leading and trailing clusters on a desktop.
    switcher_leading: Vec<Element>,
    switcher_trailing: Vec<Element>,
    busy: bool,
    draggable: bool,
    title_start: bool,
    slim: bool,
}

impl HeaderBar {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            leading: Vec::new(),
            trailing: Vec::new(),
            background: Paint::Surface,
            title_slot: None,
            tab_slot: None,
            switcher: None,
            switcher_leading: Vec::new(),
            switcher_trailing: Vec::new(),
            busy: false,
            draggable: true,
            title_start: false,
            slim: false,
        }
    }

    /// Navigation and actions on the document: Back, Today, Open, New. They
    /// sit at the start of the bar.
    pub fn leading(mut self, item: impl ChromeItem) -> Self {
        self.leading.push(item.into_chrome());
        self
    }

    /// Actions, search, the view and sort menus, the main menu and the window
    /// buttons. They sit at the end of the bar.
    pub fn trailing(mut self, item: impl ChromeItem) -> Self {
        self.trailing.push(item.into_chrome());
        self
    }

    /// The button that shows and hides the sidebar or pane on `toggle`'s side
    /// of the window ([`pane_toggle`](crate::shell::pane_toggle)). It joins the
    /// cluster on that side: a toggle for a panel at the start goes in the
    /// leading cluster, one for a panel at the end in the trailing cluster, in
    /// the order of the calls among that cluster's items. Call the start toggle
    /// first, so it opens the bar, and the end toggle after the other trailing
    /// actions and before `trailing(WindowControls)`, so the window buttons stay last.
    /// The caller does not choose the cluster: a [`PaneToggle`] is not a
    /// [`ChromeItem`], so [`leading`](Self::leading) and
    /// [`trailing`](Self::trailing) refuse it.
    pub fn pane_toggle(self, toggle: PaneToggle) -> Self {
        let side = toggle.side();
        self.pane_control(side, toggle.into_button().into())
    }

    /// Places `control`, the toggle of the panel on `side`, in the cluster on
    /// that side. [`HeaderBar::pane_toggle`] is the way in for an app;
    /// bingux-ui's own composites that wrap a toggle (the places menu of a
    /// phone's Files, whose button also anchors a menu) come here.
    pub(crate) fn pane_control(mut self, side: PanelSide, control: Element) -> Self {
        match side {
            PanelSide::Start => self.leading.push(control),
            PanelSide::End => self.trailing.push(control),
        }
        self
    }

    /// The view switcher of the content under this bar: the modes or views
    /// that decide what the content shows (Basic and Scientific; Day, Week and
    /// Month). It is centred where the title goes; a bar that lays its title
    /// from the start puts it after the title. On a phone it is a full-width
    /// row under the bar, still above the content.
    pub fn switcher(mut self, switcher: ViewSwitcher) -> Self {
        self.switcher = Some(switcher);
        self
    }

    /// An item that moves with the switcher, before it: Previous and Next,
    /// which step through the view the switcher picks. On a phone it sits at
    /// the start of the switcher's row; on a desktop it joins the leading
    /// cluster, after the leading items.
    pub fn switcher_leading(mut self, item: impl ChromeItem) -> Self {
        self.switcher_leading.push(item.into_chrome());
        self
    }

    /// An item that moves with the switcher, after it: Today. On a phone it
    /// sits at the end of the switcher's row; on a desktop it joins the
    /// trailing cluster, before the trailing items.
    pub fn switcher_trailing(mut self, item: impl ChromeItem) -> Self {
        self.switcher_trailing.push(item.into_chrome());
        self
    }

    /// The bar's fill. The shell sets it ([`Screen`](crate::shell::Screen) and
    /// the split view paint the tiers), so it is not an app's choice.
    pub(crate) fn fill(mut self, paint: Paint) -> Self {
        self.background = paint;
        self
    }

    /// The bar's view switcher, for the screen to draw as a phone's bottom bar.
    pub(crate) fn view_switcher(&self) -> Option<&ViewSwitcher> {
        self.switcher.as_ref()
    }

    /// Show a spinner beside the leading controls while a page is busy.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// Draw `element` where the title goes, in place of the title text. The
    /// slot is as wide as the room between the controls, centred on the bar,
    /// and `w_full()` fills it. A row in it that gives one child `w_flex()`
    /// needs `grow_children()`, or that child takes the whole row and pushes
    /// the rest out under the controls.
    pub fn title_slot(mut self, element: impl Into<Element>) -> Self {
        self.title_slot = Some(element.into());
        self
    }

    /// Put a strip of tabs where the title goes: from the start of the room
    /// between the controls, filling it, and as tall as the bar. The bar is
    /// then the strip, [`Dim::TabBar`] tall rather than a header, on the strip
    /// tone ([`Paint::Strip`]) that the strip fades its overflowing tabs into,
    /// and its icon buttons are [`Dim::TabButton`], the height of a tab. Give
    /// it to [`Screen::strip`](crate::shell::Screen::strip). Replaces the title
    /// and [`title_slot`](Self::title_slot).
    pub fn tab_slot(mut self, strip: impl Into<Element>) -> Self {
        self.tab_slot = Some(strip.into());
        self.background = Paint::Strip;
        self
    }

    /// Whether pressing the bar drags the window (on by default). A bar inside
    /// a dialog or a sheet is not a window title bar, so it turns this off.
    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    /// A slim bar: [`Dim::TitleBar`] tall (32 px) instead of [`Dim::Header`] (48 px). It is for a bar that holds only its title and
    /// [`WindowControls`], such as the titlebar a compositor draws for a program that has none of its own: the 24 px window buttons
    /// and their 32 px targets fit it. Anything else a header holds (an icon button, a switcher, a tab strip, a leading item)
    /// is taller than the slim bar, so a bar that has one keeps the full height; a slim bar given such an item is a mistake the
    /// debug build reports.
    pub fn slim(mut self, slim: bool) -> Self {
        self.slim = slim;
        self
    }

    /// Lay the title out from the start, in the room between the leading and
    /// the trailing controls, instead of centring it on the bar. A viewer
    /// header with many buttons uses this: a centred title would give up the
    /// room of both sides' wider cluster and leave a narrow pane no name.
    pub fn title_start(mut self, start: bool) -> Self {
        self.title_start = start;
        self
    }
}

impl Component for HeaderBar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        // The title is dimmed while the window is not the one the user is working in.
        let active = crate::host::use_window_active();
        let last_press = use_state(|| None::<(std::time::Instant, (f32, f32))>);
        // Icon buttons below take the header button size (`HEADER_BUTTON`),
        // or in a bar that holds tabs the inline button size.
        use_provide_context(|| crate::controls::button::InHeader);
        let tabs = self.tab_slot.is_some();
        use_provide_context(move || crate::controls::button::InTabBar(tabs));
        // The title is laid out on the whole bar, so its centre is the bar's
        // centre whatever the controls weigh. Its side insets are the wider of
        // the two control clusters, so it never runs under a control.
        let mut leading_width = use_state(|| 0.0_f32);
        let mut trailing_width = use_state(|| 0.0_f32);
        let mut title_width = use_state(|| 0.0_f32);
        let mut bar_width = use_state(|| 0.0_f32);
        let inset = leading_width().max(trailing_width()) + S2.px() + S1.px();
        // A centred title gives up the room of the wider cluster on both
        // sides. When that leaves it less than its own width and laying it out
        // from the start would give it more (a phone header with a menu and
        // the window buttons on one side), it starts after the leading
        // controls instead of being cut to "P…".
        let squeezed = !self.title_start && bar_width() > 0.0 && !self.title.is_empty() && {
            let content = (bar_width() - 2.0 * S2.px()).max(0.0);
            let centred = (content - 2.0 * inset).max(0.0);
            let from_start =
                (content - leading_width() - trailing_width() - 2.0 * S2.px()).max(0.0);
            let natural = crate::controls::path_label::text_width(&self.title, EMPHASIS);
            centred < natural && from_start > centred + 1.0
        };
        let title_start = self.title_start || squeezed;
        // The title layer sits in the bar's content box, inside the padding. A
        // bar whose title starts the bar and that has no leading control keeps
        // S3 at the start, so the title is clear of the edge; every other bar
        // has S2 at both ends, equal to its trailing end (`inset-asymmetry`). The
        // title is centred on the bar either way: both sides are cleared by the
        // wider padding, not on a content box that is off centre by half the
        // difference.
        let pad_left = if self.leading.is_empty() && title_start {
            S3
        } else {
            S2
        };
        let pad_right = S2;
        let pad = pad_left.px().max(pad_right.px());
        // A screen draws a phone switcher of two to five views with icons as
        // its bottom bar. Any other phone switcher is a menu of the views in
        // the title's place: the header stays one row at every size.
        let compact = is_compact();
        let bottom = compact
            && try_consume_context::<BottomBarHost>().is_some()
            && self
                .switcher
                .as_ref()
                .is_some_and(ViewSwitcher::fits_bottom_bar);
        let menu = self.switcher.as_ref().filter(|_| compact && !bottom);
        let switcher_in_bar = self.switcher.as_ref().filter(|_| !compact);
        let rail = |switcher: &ViewSwitcher, menu: bool| -> Element {
            SwitcherRail {
                switcher: switcher.clone(),
                menu,
            }
            .into()
        };
        let text: Element = match (&self.title_slot, switcher_in_bar, menu) {
            (_, _, Some(switcher)) => rail(switcher, true),
            (_, Some(switcher), _) if !title_start => rect()
                .tw(&tokens, &[w_full(), flex_row(), justify(Align::Center)])
                .child(rail(switcher, false))
                .into(),
            (Some(slot), _, _) => slot.clone(),
            (None, _, _) => {
                let style = if active() {
                    EMPHASIS
                } else {
                    EMPHASIS.in_ink(Ink::Muted)
                };
                style
                    .label(&tokens, self.title.clone())
                    .width(Size::fill())
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
                    .text_align(TextAlign::Center)
                    .into()
            }
        };
        // Drawn first, so the controls above it take the pointer where they overlap.
        // The title is inset on both sides by the wider cluster so it never runs under a control.
        // The measured width is the content box's: the paddings are added back for the bar's,
        // and both clearances come off for the title's run-time width.
        let centre_width =
            (title_width() + pad_left.px() + pad_right.px() - 2.0 * (pad + inset)).max(0.0);
        let title = rect()
            .position(Position::new_absolute().top(0.0).left(0.0))
            .tw(&tokens, &[w_full(), h_full()])
            .on_sized(move |event: Event<SizedEventData>| {
                title_width.set_if_modified(event.area.width());
            })
            .child(
                rect()
                    .position(
                        Position::new_absolute()
                            .top(0.0)
                            .left(inset + pad - pad_left.px()),
                    )
                    .width(Size::px(centre_width))
                    // Freya does not size an absolute box from top and bottom,
                    // so the row takes the bar's full height to centre the title.
                    .tw(&tokens, &[h_full(), flex_row(), items(Align::Center)])
                    .child(text.clone()),
            );
        let leading = rect()
            .tw(&tokens, &[flex_row(), items(Align::Center), gap(S1)])
            .on_sized(move |event: Event<SizedEventData>| {
                leading_width.set_if_modified(event.area.width());
            })
            .children(self.leading.clone())
            .children(self.switcher_leading.clone())
            .maybe_child(self.busy.then(busy_indicator));
        let trailing = rect()
            .tw(&tokens, &[flex_row(), items(Align::Center), gap(S1)])
            .on_sized(move |event: Event<SizedEventData>| {
                trailing_width.set_if_modified(event.area.width());
            })
            .children(self.switcher_trailing.clone())
            .children(self.trailing.clone());
        let inert = try_consume_context::<InertControls>().is_some();
        let draggable = self.draggable;
        debug_assert!(
            !self.slim
                || (self.leading.is_empty()
                    && self.switcher.is_none()
                    && self.switcher_leading.is_empty()
                    && self.switcher_trailing.is_empty()
                    && self.tab_slot.is_none()
                    && !self.busy),
            "a slim header bar holds only its title and the window controls"
        );
        let bar = rect()
            .component("HeaderBar")
            .tw(&tokens, HEADER)
            .maybe(self.slim, |bar| bar.tw(&tokens, &[h(Dim::TitleBar)]))
            // A bar that holds tabs is the strip: a tab bar tall, not a header.
            .maybe(tabs, |bar| bar.tw(&tokens, &[h(Dim::TabBar)]))
            .tw(&tokens, &[pl(pad_left), bg(self.background)])
            .on_pointer_down(move |event: Event<PointerEventData>| {
                if !inert && draggable {
                    titlebar_pointer_down(event, last_press);
                }
            })
            .on_sized(move |event: Event<SizedEventData>| {
                bar_width.set_if_modified(event.area.width());
            });
        match &self.tab_slot {
            // A strip of tabs takes the room between the controls, from the
            // start, and is as tall as the bar. An empty leading cluster would
            // still take a gap, so it is left out.
            Some(strip) => bar
                .maybe_child((!self.leading.is_empty() || self.busy).then_some(leading))
                .child(
                    rect()
                        .tw(&tokens, &[w_flex(), h_full()])
                        .child(strip.clone()),
                )
                .child(trailing),
            None if title_start => bar
                .child(leading)
                .child(
                    rect()
                        .tw(
                            &tokens,
                            &[w_flex(), h_full(), flex_row(), items(Align::Center), px(S2)],
                        )
                        .child(text),
                )
                // A bar that lays its title from the start keeps the switcher
                // after the title, before the actions.
                .maybe_child(switcher_in_bar.map(|switcher| rail(switcher, false)))
                .child(trailing),
            None => bar
                .child(title)
                .child(leading)
                .child(rect().tw(&tokens, &[w_flex()]))
                .child(trailing),
        }
    }
}

/// A small spinner with a "Working…" tooltip, shown beside the header title.
fn busy_indicator() -> Element {
    hover_tip(
        spinner(SpinnerSize::Small),
        crate::tr!("ui-window-busy-status"),
    )
}

/// Provide this below a window that is only a picture of a window (the
/// taxonomy's specimens, a documentation page): its [`WindowControls`] draw,
/// hover and focus as usual, and do nothing when pressed, so a demonstration
/// cannot minimise or close the app it is shown in.
#[derive(Clone, Copy, PartialEq)]
pub struct InertControls;

/// Provide this below a window that is only a picture of a window that is not the active one (the taxonomy's specimens, a
/// documentation page): its [`HeaderBar`] and [`WindowControls`] draw dimmed, as they do in a window without the keyboard.
#[derive(Clone, Copy, PartialEq)]
pub struct InactiveWindow;

/// Minimise, maximise/restore and close, drawn as 24 px circles.
#[derive(PartialEq)]
pub struct WindowControls;

impl Component for WindowControls {
    fn render(&self) -> impl IntoElement {
        let maximized = crate::host::use_maximized();
        rect()
            .component("WindowControls")
            .tw_layout(&[flex_row(), items(Align::Center), gap(S1)])
            .child(WindowControl {
                icon: Icon::WindowMinimize,
                tooltip: crate::tr!("ui-window-minimise"),
                danger: false,
                action: Action::Minimize,
            })
            .child(WindowControl {
                icon: if maximized() {
                    Icon::WindowRestore
                } else {
                    Icon::WindowMaximize
                },
                tooltip: if maximized() {
                    crate::tr!("ui-window-restore")
                } else {
                    crate::tr!("ui-window-maximise")
                },
                danger: false,
                action: Action::ToggleMaximize,
            })
            .child(WindowControl {
                icon: Icon::WindowClose,
                tooltip: crate::tr!("ui-window-close-button"),
                danger: true,
                action: Action::Close,
            })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Minimize,
    ToggleMaximize,
    Close,
}

#[derive(PartialEq)]
struct WindowControl {
    icon: Icon,
    tooltip: String,
    danger: bool,
    action: Action,
}

impl Component for WindowControl {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let active = crate::host::use_window_active();
        let action = self.action;
        let inert = try_consume_context::<InertControls>().is_some();
        // Close lights red under the pointer and darker while pressed; the others take the hover layer and then the press layer.
        // A window that is not the active one draws the glyph in the muted ink.
        let lit = self.danger && (hovering() || pressing());
        let base = if lit {
            Paint::Danger
        } else {
            Paint::Transparent
        };
        let ink = if self.danger && hovering() {
            Paint::OnDanger
        } else if active() {
            Paint::Text
        } else {
            Paint::Muted
        };
        rect()
            .component("WindowControl")
            .tw(
                &tokens,
                &[
                    w(Dim::WindowControl),
                    h(Dim::WindowControl),
                    rounded(Radius::Pill),
                    surface(base, hovering() && !self.danger, pressing(), false),
                    center(),
                ],
            )
            .child(icons::icon(
                self.icon,
                IconSize::Control,
                ink.color(&tokens),
            ))
            .a11y_id(a11y_id)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.tooltip.clone())
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                pressing.set(true);
            })
            .on_global_pointer_up(move |_| pressing.set_if_modified(false))
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if is_activation_key(&event.key) {
                    event.stop_propagation();
                    if !inert {
                        run_window_action(action);
                    }
                }
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if !inert {
                    run_window_action(action);
                }
            })
            // The circle is 24 px; what a finger or a hand presses is
            // Dim::WindowControlTarget (32 px, 44 px at compact density).
            .child({
                let side = Dim::WindowControlTarget.px();
                hit_area(
                    (Dim::WindowControl.px(), Dim::WindowControl.px()),
                    (side, side),
                    hovering,
                    pressing,
                )
            })
            .focusable(focus())
    }
}

fn run_window_action(action: Action) {
    // Test builds record the action; a window of the tests has nothing to act on unless it is an embed root, whose host
    // is told as it is in a session.
    #[cfg(all(test, feature = "testing"))]
    {
        crate::controls::hit_area_tests::record_action(match action {
            Action::Minimize => "minimise",
            Action::ToggleMaximize => "maximise",
            Action::Close => "close",
        });
        if !crate::embed::is_root(u64::from(crate::host::window_id())) {
            return;
        }
    }
    match action {
        Action::Minimize => crate::host::request(crate::host::WindowRequest::Minimize),
        Action::ToggleMaximize => crate::host::request(crate::host::WindowRequest::ToggleMaximize),
        Action::Close => crate::document::guard::request_close(crate::host::window_id()),
    }
}
