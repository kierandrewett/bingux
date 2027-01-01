use freya_core::prelude::*;
use torin::{
    geometry::{CursorPoint, Point2D},
    node::Node,
    prelude::{Direction, Length},
    size::Size,
};

use crate::scrollviews::{
    ScrollBar, ScrollBarContext, ScrollBarThumbEvents, ScrollConfig, ScrollController,
    scroll_activity,
    shared::{
        Axis, get_container_sizes, get_corrected_scroll_position, get_scroll_position_from_cursor,
        get_scroll_position_from_wheel, get_scrollbar_pos_and_size, handle_key_event,
        is_scrollbar_visible,
    },
    use_scroll_controller,
};

/// Milliseconds since the first debug call, for BINGUX_SCROLL_DEBUG logs.
fn debug_ms() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.0
}

/// Bingux patch: the most a wheel scroll may trail its target, in pixels.
pub(super) const MAX_WHEEL_LAG: f32 = 1200.0;

/// Bingux patch: the duration and curve of a wheel notch's glide, see [`ScrollView::wheel_glide`].
#[derive(Clone, Copy)]
struct WheelGlide {
    ms: u64,
    ease: fn(f32) -> f32,
}

impl PartialEq for WheelGlide {
    fn eq(&self, other: &Self) -> bool {
        self.ms == other.ms && self.ease as usize == other.ease as usize
    }
}

/// Scrollable area with bidirectional support and scrollbars.
///
/// It renders all of its children and scrolls over them, which makes it a good fit for small or
/// medium amounts of content. For large data sets prefer
/// [`VirtualScrollView`](crate::scrollviews::VirtualScrollView), which only renders the visible
/// items. It scrolls vertically by default, use [`direction`](ScrollView::direction) for a
/// horizontal layout. To drive the scroll position from code, build it with
/// [`new_controlled`](ScrollView::new_controlled) and a [`ScrollController`].
///
/// # Example
///
/// ```rust
/// # use freya::prelude::*;
/// fn app() -> impl IntoElement {
///     ScrollView::new()
///         .child("Lorem ipsum dolor sit amet, consectetur adipiscing elit. Vestibulum laoreet tristique diam, ut gravida enim. Phasellus viverra vitae risus sit amet iaculis. Morbi porttitor quis nisl eu vulputate. Etiam vitae ligula a purus suscipit iaculis non ac risus. Suspendisse potenti. Aenean orci massa, ornare ut elit id, tristique commodo dui. Vestibulum laoreet tristique diam, ut gravida enim. Phasellus viverra vitae risus sit amet iaculis. Vestibulum laoreet tristique diam, ut gravida enim. Phasellus viverra vitae risus sit amet iaculis. Vestibulum laoreet tristique diam, ut gravida enim. Phasellus viverra vitae risus sit amet iaculis.")
/// }
/// ```
///
/// See the [interactive components demo](https://freyaui.dev/demo).
#[derive(Clone, PartialEq)]
pub struct ScrollView {
    children: Vec<Element>,
    layout: LayoutData,
    show_scrollbar: bool,
    auto_hide_scrollbars: bool,
    scroll_with_arrows: bool,
    /// Room kept clear at the bottom of the vertical scrollbar (Bingux patch).
    scrollbar_inset_bottom: f32,
    /// Room kept clear at the top of the vertical scrollbar (Bingux patch).
    scrollbar_inset_top: f32,
    scroll_controller: Option<ScrollController>,
    invert_scroll_wheel: bool,
    /// Bingux patch: how far a wheel notch and a touchpad's delta move the content, see
    /// [`ScrollView::wheel_steps`].
    wheel_steps: freya_core::bingux_input::WheelSteps,
    /// Bingux patch: the timed glide a wheel notch runs, see [`ScrollView::wheel_glide`].
    wheel_glide: Option<WheelGlide>,
    drag_scrolling: bool,
    on_sized: Option<EventHandler<Event<SizedEventData>>>,
    scrollbar: Callback<ScrollBarContext, Element>,
    key: DiffKey,
}

impl ChildrenExt for ScrollView {
    fn get_children(&mut self) -> &mut Vec<Element> {
        &mut self.children
    }
}

impl KeyExt for ScrollView {
    fn write_key(&mut self) -> &mut DiffKey {
        &mut self.key
    }
}

impl Default for ScrollView {
    fn default() -> Self {
        Self {
            children: Vec::default(),
            layout: Node {
                width: Size::fill(),
                height: Size::fill(),
                ..Default::default()
            }
            .into(),
            show_scrollbar: true,
            auto_hide_scrollbars: true,
            scroll_with_arrows: true,
            scrollbar_inset_bottom: 0.,
            scrollbar_inset_top: 0.,
            scroll_controller: None,
            invert_scroll_wheel: false,
            wheel_steps: freya_core::bingux_input::WheelSteps::default(),
            wheel_glide: None,
            drag_scrolling: true,
            on_sized: None,
            scrollbar: ScrollBar::default_renderer(),
            key: DiffKey::None,
        }
    }
}

impl ScrollView {
    /// Creates an uncontrolled scroll view that manages its own scroll position.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a scroll view driven by the given [`ScrollController`].
    pub fn new_controlled(scroll_controller: ScrollController) -> Self {
        Self {
            scroll_controller: Some(scroll_controller),
            ..Default::default()
        }
    }

    /// Toggles whether the scrollbars are shown when the content overflows.
    pub fn show_scrollbar(mut self, show_scrollbar: bool) -> Self {
        self.show_scrollbar = show_scrollbar;
        self
    }

    /// Toggles hiding idle scrollbars, enabled by default.
    /// When disabled, scrollbars remain visible while the content overflows.
    pub fn auto_hide_scrollbars(mut self, auto_hide_scrollbars: bool) -> Self {
        self.auto_hide_scrollbars = auto_hide_scrollbars;
        self
    }

    /// Sets the layout direction the children flow and scroll in.
    pub fn direction(mut self, direction: Direction) -> Self {
        self.layout.direction = direction;
        self
    }

    /// Sets the gap between children along the scroll direction.
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.layout.spacing = Length::new(spacing);
        self
    }

    /// Bingux patch: declares how far the wheel moves the content: a line notch and a touchpad's delta, for each
    /// axis (`WheelSteps`). The default is the global `wheel_step()` px a notch and the touchpad's own pixels.
    pub fn wheel_steps(mut self, wheel_steps: freya_core::bingux_input::WheelSteps) -> Self {
        self.wheel_steps = wheel_steps;
        self
    }

    /// Bingux patch: makes a wheel notch glide over `duration_ms` along `ease` (progress from 0 to 1 at time 0 to 1) in place of
    /// the adaptive spring, for a view whose design names a duration and a curve. A new notch restarts the glide from where the
    /// content is drawn, towards the target the notches so far add up to. A duration of 0 (reduced motion) lands the notch at
    /// once. A touchpad's pixel delta moves the content as it is.
    pub fn wheel_glide(mut self, duration_ms: u64, ease: fn(f32) -> f32) -> Self {
        self.wheel_glide = Some(WheelGlide {
            ms: duration_ms,
            ease,
        });
        self
    }

    /// Toggles whether the arrow keys scroll the view while it is focused.
    pub fn scroll_with_arrows(mut self, scroll_with_arrows: impl Into<bool>) -> Self {
        self.scroll_with_arrows = scroll_with_arrows.into();
        self
    }

    /// Keeps `px` clear at the bottom of a vertical scrollbar, so the bar stops
    /// short of a rounded window edge (Bingux patch; see the vendor README).
    pub fn scrollbar_inset_bottom(mut self, px: f32) -> Self {
        self.scrollbar_inset_bottom = px;
        self
    }

    /// Keeps `px` clear at the top of a vertical scrollbar, so the bar starts
    /// below a header that floats over the content (Bingux patch).
    pub fn scrollbar_inset_top(mut self, px: f32) -> Self {
        self.scrollbar_inset_top = px;
        self
    }

    /// Inverts the direction of the mouse wheel relative to the content.
    pub fn invert_scroll_wheel(mut self, invert_scroll_wheel: impl Into<bool>) -> Self {
        self.invert_scroll_wheel = invert_scroll_wheel.into();
        self
    }

    /// Toggles scrolling by dragging the content, useful mainly for touch input.
    pub fn drag_scrolling(mut self, drag_scrolling: bool) -> Self {
        self.drag_scrolling = drag_scrolling;
        self
    }

    /// Sets the renderer used for each visible scrollbar.
    pub fn scrollbar(mut self, scrollbar: impl Into<Callback<ScrollBarContext, Element>>) -> Self {
        self.scrollbar = scrollbar.into();
        self
    }

    /// Sets a handler called with the scroll view's area whenever it is laid out.
    pub fn on_sized(mut self, on_sized: impl Into<EventHandler<Event<SizedEventData>>>) -> Self {
        self.on_sized = Some(on_sized.into());
        self
    }

    /// Caps the width of the scroll view.
    pub fn max_width(mut self, max_width: impl Into<Size>) -> Self {
        self.layout.maximum_width = max_width.into();
        self
    }

    /// Caps the height of the scroll view.
    pub fn max_height(mut self, max_height: impl Into<Size>) -> Self {
        self.layout.maximum_height = max_height.into();
        self
    }
}

impl LayoutExt for ScrollView {
    fn get_layout(&mut self) -> &mut LayoutData {
        &mut self.layout
    }
}

impl ContainerSizeExt for ScrollView {}
impl ContainerPositionExt for ScrollView {}

impl Component for ScrollView {
    fn render(self: &ScrollView) -> impl IntoElement {
        let a11y_id = use_a11y();
        let mut timeout = super::shared::use_idle_timer();
        let mut pressing_shift = use_state(|| false);
        // Bingux patch: the wheel feel's own state (acceleration), see `wheel_accel`.
        let wheel_state = use_hook(|| {
            std::rc::Rc::new(std::cell::RefCell::new(super::wheel_accel::State::new(
                super::wheel_accel::px_per_detent(),
            )))
        });
        // Bingux patch: what each axis keeps of a turn that was not a whole unit yet.
        let wheel_kept = use_hook(|| {
            std::rc::Rc::new(std::cell::RefCell::new(
                freya_core::bingux_input::WheelRemainders::default(),
            ))
        });
        let wheel_steps = self.wheel_steps;
        let wheel_glide = self.wheel_glide;
        let mut clicking_scrollbar = use_state::<Option<(Axis, f64)>>(|| None);
        let mut size = use_state(SizedEventData::default);
        let mut scroll_controller = self
            .scroll_controller
            .unwrap_or_else(|| use_scroll_controller(ScrollConfig::default));
        let mut dragging_content = use_state::<Option<CursorPoint>>(|| None);
        let mut drag_origin = use_state::<Option<CursorPoint>>(|| None);
        let (scrolled_x, scrolled_y) = scroll_controller.into();
        let layout = &self.layout.layout;
        let direction = layout.direction;
        let drag_scrolling = self.drag_scrolling;

        let corrected_scrolled_x = get_corrected_scroll_position(
            size.read().inner_sizes.width,
            size.read().area.width(),
            scrolled_x as f32,
        );

        let corrected_scrolled_y = get_corrected_scroll_position(
            size.read().inner_sizes.height,
            size.read().area.height(),
            scrolled_y as f32,
        );

        let smooth_position = scroll_controller
            .animated_position(Point2D::new(corrected_scrolled_x, corrected_scrolled_y));
        let rendered_position = Point2D::new(
            get_corrected_scroll_position(
                size.read().inner_sizes.width,
                size.read().area.width(),
                smooth_position.x,
            ),
            get_corrected_scroll_position(
                size.read().inner_sizes.height,
                size.read().area.height(),
                smooth_position.y,
            ),
        );

        let horizontal_scrollbar_is_visible = is_scrollbar_visible(
            self.show_scrollbar,
            size.read().inner_sizes.width,
            size.read().area.width(),
        );
        let vertical_scrollbar_is_visible = is_scrollbar_visible(
            self.show_scrollbar,
            size.read().inner_sizes.height,
            size.read().area.height(),
        );

        let (scrollbar_x, scrollbar_width) = get_scrollbar_pos_and_size(
            size.read().inner_sizes.width,
            size.read().area.width(),
            rendered_position.x,
            0.,
        );
        let (scrollbar_y, scrollbar_height) = get_scrollbar_pos_and_size(
            size.read().inner_sizes.height,
            size.read().area.height(),
            rendered_position.y,
            // Bingux patch: the vertical thumb travels between the two insets.
            self.scrollbar_inset_top + self.scrollbar_inset_bottom,
        );

        let (container_width, content_width) = get_container_sizes(layout.width.clone());
        let (container_height, content_height) = get_container_sizes(layout.height.clone());

        let scroll_with_arrows = self.scroll_with_arrows;
        let invert_scroll_wheel = self.invert_scroll_wheel;
        // Bingux patch: captured for the pointer handler, which runs later.
        let scrollbar_inset_bottom = self.scrollbar_inset_bottom;
        let scrollbar_inset_top = self.scrollbar_inset_top;
        // Bingux patch: the window learns that the content moves, from a wheel
        // notch and from every frame it has a new position, whatever moved it.
        let activity = scroll_activity();
        let moved = (rendered_position.x as i32, rendered_position.y as i32);
        let seen = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(moved)));
        use_side_effect_with_deps(&moved, move |&now| {
            if seen.replace(now) != now
                && let Some(activity) = activity
            {
                activity.pulse();
            }
        });

        let on_capture_global_pointer_up = move |e: Event<PointerEventData>| {
            if clicking_scrollbar.read().is_some() {
                e.prevent_default();
                clicking_scrollbar.set(None);
            }

            if drag_scrolling && (dragging_content().is_some() || drag_origin().is_some()) {
                if dragging_content().is_some() {
                    let content = size.read().inner_sizes;
                    let viewport = size.read().area.size;
                    scroll_controller.release_drag(rendered_position, content, viewport);
                }
                dragging_content.set(None);
                drag_origin.set(None);
            }
        };

        let on_wheel = move |e: Event<WheelEventData>| {
            // Bingux patch: the lift of the fingers moves nothing.
            if e.phase.is_end() {
                return;
            }
            // Only invert direction on deviced-sourced wheel events
            let invert_direction = e.source.is_device()
                && (*pressing_shift.read() || invert_scroll_wheel)
                && (!*pressing_shift.read() || !invert_scroll_wheel);

            let (x_movement, y_movement) = if invert_direction {
                (e.delta_y, e.delta_x)
            } else {
                (e.delta_x, e.delta_y)
            };
            // Bingux patch: the view's own wheel rule turns the event into pixels.
            let (x_movement, y_movement) = wheel_kept.borrow_mut().pixels(
                &wheel_steps,
                e.source,
                invert_direction,
                x_movement,
                y_movement,
            );
            let (x_movement, y_movement) = (x_movement as f32, y_movement as f32);
            let per_detent = {
                let (x, y) = wheel_steps.axes(invert_direction);
                (x.line_pixels(), y.line_pixels())
            };

            // Bingux patch: the wheel feel (current, raw or accelerated) decides the
            // distance and whether the content glides to it.
            let super::wheel_accel::Applied {
                x: x_movement,
                y: y_movement,
                animate,
            } = super::wheel_accel::apply(
                &wheel_state,
                e.source,
                x_movement,
                y_movement,
                per_detent,
            );
            // A glide of no duration is a jump: the notch lands at once, with no spring.
            let animate = animate && wheel_glide.is_none_or(|glide| glide.ms > 0);
            if std::env::var_os("BINGUX_SCROLL_DEBUG").is_some() {
                eprintln!(
                    "[scroll] t={:.0}ms wheel src={:?} dy={:.1} rendered_y={:.1} target_y={:.1}",
                    debug_ms(),
                    e.source,
                    y_movement,
                    rendered_position.y,
                    corrected_scrolled_y
                );
            }
            if animate {
                scroll_controller.animate_from(rendered_position);
            } else {
                scroll_controller.stop();
            }
            // Bingux patch: a wheel scroll can be interrupted. The new target
            // starts from the content's current position when the wheel turns
            // the other way (the old pending travel is dropped), and the
            // content never trails its target by more than MAX_WHEEL_LAG. The cap
            // is large: a free-spinning wheel sends thousands of pixels a
            // second and the content has to be able to keep up with it.
            let base = |target: f32, rendered: f32, movement: f32| -> f32 {
                if !animate {
                    return rendered;
                }
                super::wheel_accel::trail_base(target, rendered, movement, MAX_WHEEL_LAG)
            };
            let (base_x, base_y) = (
                base(corrected_scrolled_x, rendered_position.x, x_movement),
                base(corrected_scrolled_y, rendered_position.y, y_movement),
            );

            // Vertical scroll
            let scroll_position_y = get_scroll_position_from_wheel(
                y_movement,
                size.read().inner_sizes.height,
                size.read().area.height(),
                base_y,
            );
            let changed_y = match wheel_glide {
                // A notch glides along the view's own curve, restarting from where the content is drawn.
                Some(glide) if animate => {
                    scroll_controller.glide_to_y(scroll_position_y, glide.ms, glide.ease)
                }
                _ => scroll_controller.scroll_to_y(scroll_position_y),
            };
            let moved_y = changed_y
                .then(|| {
                    e.stop_propagation();
                })
                .is_some();

            // Horizontal scroll
            let scroll_position_x = get_scroll_position_from_wheel(
                x_movement,
                size.read().inner_sizes.width,
                size.read().area.width(),
                base_x,
            );
            let moved_x = scroll_controller
                .scroll_to_x(scroll_position_x)
                .then(|| {
                    e.stop_propagation();
                })
                .is_some();
            if moved_y || moved_x {
                // Bingux patch: tooltips go as soon as the content moves.
                if let Some(activity) = activity {
                    activity.pulse();
                }
            }
            timeout.reset();
        };

        let on_mouse_move = move |_| {
            timeout.reset();
        };

        let on_capture_global_pointer_move = move |e: Event<PointerEventData>| {
            if drag_scrolling {
                if let Some(prev) = dragging_content() {
                    let coords = e.global_location();
                    let delta = prev - coords;

                    scroll_controller.drag(delta.to_f32());
                    scroll_controller.scroll_to_y((rendered_position.y - delta.y as f32) as i32);
                    scroll_controller.scroll_to_x((rendered_position.x - delta.x as f32) as i32);

                    dragging_content.set(Some(coords));
                    e.prevent_default();
                    timeout.reset();
                    a11y_id.request_focus();
                    return;
                } else if let Some(origin) = drag_origin() {
                    let coords = e.global_location();
                    let distance = (origin - coords).abs();

                    // Small threshold so taps can reach children (e.g. hover on buttons)
                    // without being immediately consumed by drag scrolling.
                    const DRAG_THRESHOLD: f64 = 2.0;

                    if distance.x > DRAG_THRESHOLD || distance.y > DRAG_THRESHOLD {
                        let delta = origin - coords;

                        scroll_controller.drag(delta.to_f32());
                        scroll_controller
                            .scroll_to_y((rendered_position.y - delta.y as f32) as i32);
                        scroll_controller
                            .scroll_to_x((rendered_position.x - delta.x as f32) as i32);

                        dragging_content.set(Some(coords));
                        e.prevent_default();
                        timeout.reset();
                        a11y_id.request_focus();
                    }
                    return;
                }
            }

            let clicking_scrollbar = clicking_scrollbar.peek();

            if clicking_scrollbar.is_some() {
                scroll_controller.stop();
            }

            if let Some((Axis::Y, y)) = *clicking_scrollbar {
                let coordinates = e.element_location();
                let cursor_y = coordinates.y
                    - y
                    - size.read().area.min_y() as f64
                    - scrollbar_inset_top as f64;

                let scroll_position = get_scroll_position_from_cursor(
                    cursor_y as f32,
                    size.read().inner_sizes.height,
                    size.read().area.height(),
                    scrollbar_inset_top + scrollbar_inset_bottom,
                );

                scroll_controller.scroll_to_y(scroll_position);
            } else if let Some((Axis::X, x)) = *clicking_scrollbar {
                let coordinates = e.element_location();
                let cursor_x = coordinates.x - x - size.read().area.min_x() as f64;

                let scroll_position = get_scroll_position_from_cursor(
                    cursor_x as f32,
                    size.read().inner_sizes.width,
                    size.read().area.width(),
                    0.0,
                );

                scroll_controller.scroll_to_x(scroll_position);
            }

            if clicking_scrollbar.is_some() {
                e.prevent_default();
                timeout.reset();
                a11y_id.request_focus();
            }
        };

        let on_key_down = move |e: Event<KeyboardEventData>| {
            if !scroll_with_arrows
                && (e.key == Key::Named(NamedKey::ArrowUp)
                    || e.key == Key::Named(NamedKey::ArrowRight)
                    || e.key == Key::Named(NamedKey::ArrowDown)
                    || e.key == Key::Named(NamedKey::ArrowLeft))
            {
                return;
            }
            let x = corrected_scrolled_x;
            let y = corrected_scrolled_y;
            let inner_height = size.read().inner_sizes.height;
            let inner_width = size.read().inner_sizes.width;
            let viewport_height = size.read().area.height();
            let viewport_width = size.read().area.width();
            if let Some((x, y)) = handle_key_event(
                &e.key,
                (x, y),
                inner_height,
                inner_width,
                viewport_height,
                viewport_width,
                direction,
            ) {
                scroll_controller.animate_from(rendered_position);
                scroll_controller.scroll_to_x(x as i32);
                scroll_controller.scroll_to_y(y as i32);
                e.stop_propagation();
                timeout.reset();
            }
        };

        let on_global_key_down = move |e: Event<KeyboardEventData>| {
            let data = e;
            if data.key == Key::Named(NamedKey::Shift) {
                pressing_shift.set(true);
            }
        };

        let on_global_key_up = move |e: Event<KeyboardEventData>| {
            let data = e;
            if data.key == Key::Named(NamedKey::Shift) {
                pressing_shift.set(false);
            }
        };

        let on_pointer_down = move |e: Event<PointerEventData>| {
            if drag_scrolling && matches!(e.data(), PointerEventData::Touch(_)) {
                scroll_controller.begin_drag();
                drag_origin.set(Some(e.global_location()));
            }
        };

        rect()
            .width(layout.width.clone())
            .height(layout.height.clone())
            .max_width(layout.maximum_width.clone())
            .max_height(layout.maximum_height.clone())
            .a11y_id(a11y_id)
            .a11y_focusable(false)
            .a11y_role(AccessibilityRole::ScrollView)
            .a11y_builder(move |node| {
                node.set_scroll_x(rendered_position.x as f64);
                node.set_scroll_y(rendered_position.y as f64)
            })
            .scrollable(true)
            .map(self.on_sized.clone(), |el, on_sized| el.on_sized(on_sized))
            .on_wheel(on_wheel)
            .on_capture_global_pointer_up(on_capture_global_pointer_up)
            .on_mouse_move(on_mouse_move)
            .on_capture_global_pointer_move(on_capture_global_pointer_move)
            .on_key_down(on_key_down)
            .on_global_key_up(on_global_key_up)
            .on_global_key_down(on_global_key_down)
            .on_pointer_down(on_pointer_down)
            .child(
                rect()
                    .width(container_width)
                    .height(container_height)
                    .horizontal()
                    .child(
                        rect()
                            .direction(direction)
                            .width(content_width)
                            .height(content_height)
                            .max_width(layout.maximum_width.clone())
                            .max_height(layout.maximum_height.clone())
                            .offset_x(rendered_position.x)
                            .offset_y(rendered_position.y)
                            .spacing(layout.spacing.get())
                            .overflow(Overflow::Clip)
                            .on_sized(move |e: Event<SizedEventData>| {
                                size.set_if_modified(e.clone());
                                scroll_controller.apply_layout(e.inner_sizes, e.area.size);
                            })
                            .children(self.children.clone()),
                    )
                    .maybe_child(vertical_scrollbar_is_visible.then_some({
                        rect().child(self.scrollbar.call(ScrollBarContext {
                            axis: Axis::Y,
                            scroll_position: rendered_position,
                            viewport_size: size.read().area.size,
                            content_size: size.read().inner_sizes,
                            scroll_controller,
                            timeout,
                            auto_hide_scrollbars: self.auto_hide_scrollbars,
                            clicking_scrollbar,
                            thumb_events: ScrollBarThumbEvents::new(Axis::Y, clicking_scrollbar),
                            thumb_offset: scrollbar_y,
                            track_size: Size::px(size.read().area.height()),
                            thumb_length: scrollbar_height,
                            // Bingux patch: keep the bar clear of a floating header
                            // and of a rounded window bottom.
                            start_inset: self.scrollbar_inset_top,
                            end_inset: self.scrollbar_inset_bottom,
                        }))
                    })),
            )
            .maybe_child(horizontal_scrollbar_is_visible.then_some({
                rect().child(self.scrollbar.call(ScrollBarContext {
                    axis: Axis::X,
                    scroll_position: rendered_position,
                    viewport_size: size.read().area.size,
                    content_size: size.read().inner_sizes,
                    scroll_controller,
                    timeout,
                    auto_hide_scrollbars: self.auto_hide_scrollbars,
                    clicking_scrollbar,
                    thumb_events: ScrollBarThumbEvents::new(Axis::X, clicking_scrollbar),
                    thumb_offset: scrollbar_x,
                    track_size: Size::px(size.read().area.width()),
                    thumb_length: scrollbar_width,
                    // Bingux patch: the horizontal bar has no insets.
                    start_inset: 0.,
                    end_inset: 0.,
                }))
            }))
    }

    fn render_key(&self) -> DiffKey {
        self.key.clone().or(self.default_key())
    }
}
