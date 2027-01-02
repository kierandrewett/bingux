# Vendored Freya crates

Copies of `freya-core`, `freya-winit`, `freya-components`, `freya-animation` and `freya-edit` 0.5.0-rc.10, plus
`torin` and `winit`, used through `[patch.crates-io]` in `crates/ui` and every app in `apps/`.
Every manifest lists all seven, so the whole Freya stack resolves one `freya-core`; a manifest that
patches only some of them fails to build.
The changes are panic resilience (`freya-core`, `freya-winit`) and scroll feel for a desktop:

- `freya-core/src/guard.rs` (new), `runner.rs`, `element.rs`, `helpers.rs`, `event_handler.rs`,
  `current_context.rs`, `reactive_context.rs`, `scope.rs`, `lib.rs` and `lifecycle/{base,effect,
task}.rs`: **a panic in app code never unwinds into the event loop.** Upstream lets a panic in a
  component, an event handler, an effect or a task unwind through the runner into winit, which
  aborts the process; Freya's "Hook functions must follow these rules" is one such `panic!` in
  `use_hook`. Here every place that runs app code catches the panic
  (`catch_unwind(AssertUnwindSafe(..))`) and reports a `guard::Failure` (kind, component type name
  and path, message, panic location, backtrace when `RUST_BACKTRACE` asks):
    - A component's `render` (the `comp` closure of every `Component`, `from_fn*` and the root
      scope) goes through `guard::render`. On a panic the scope's hook values, contexts and tasks
      are dropped and its hook counters stay at zero (the runner skips `current_run += 1` for a
      render that panicked, so the scope can start over), an empty `rect` stands in for the output,
      and the failure goes to the nearest `RenderSink` context above the scope: the error boundary
      in `bingux-ui` (`resilience/boundary.rs`). A boundary remounts its content under a new key
      (a new scope), so Retry never reuses the half-made state. With no sink above, a red label
      names the failure.
    - `EventHandler::call`, every `Effect` callback (the effect keeps listening and reruns on the
      next change), `use_drop` callbacks, scope teardown, and the task polls in `Runner` and
      `GlobalTasks` go through `guard::run`. The failure goes to the `NoticeSink` context (a toast);
      a task that panicked is dropped, as a future cannot be polled again.
    - `CurrentContext::run`, `run_in_scope` and `ReactiveContext::run` restore the previous
      context and pop the reactive stack with a drop guard, so a caught panic leaves no stale
      current context behind.
    - `use_hook` names the component, the hook's index and type and the caller (`#[track_caller]`
      on every `use_*`) in the hook-order message instead of the generic rules text. `Runner`
      gains `mark_all_dirty()`; `ScopeStorage` gains `name`, the component type name set on each
      render, for failure paths.
    - `guard::install_panic_hook` records what a panic said for the catch site and reports the
      panics nothing catches (worker threads); `set_observer` is the process-wide failure log;
      `set_unrecoverable_handler` is called for out-of-memory and lost-GPU wording and when the
      framework fails five times in three seconds, and `bingux-ui` relaunches the app there.
- `freya-winit/src/renderer.rs`: `user_event` and `window_event` run inside `guard::framework`, so
  a panic in the runner, a plugin or a frame is reported and the window is laid out again (a
  failed runner poll calls `Runner::mark_all_dirty`) instead of unwinding into winit. A
  graphics driver that cannot be rebuilt goes through `guard::unrecoverable`: the app gets its
  chance to relaunch, and the window closes if it is still here.

- `freya-core/src/data.rs` (`EdgeFade`, `EffectState::fades`), `elements/extensions.rs` (`edge_fade`) and
  `render_pipeline.rs`: **an edge fade.** An element can fade everything inside it out at its top and bottom edges
  (`rect().edge_fade(EdgeFade { top, top_strength, bottom, bottom_strength })`): each descendant is drawn under a
  `clip_shader` whose alpha is a smoothstep ramp over `top` and `bottom` logical pixels, as the QML shell's list fade
  (`MultiEffect` with a gradient mask) shows a list's content over the card. It is applied to each element, not to the
  composite of the subtree, so where two translucent elements overlap inside a fade the lower one shows a little more than
  under a layer's mask. Held by `bingux-ui`'s `desktop::tests` (`a_list_that_scrolls_fades_at_the_edge_with_more_beyond_it`).
- `freya-core/src/data.rs` (`CutOut`, `SilhouetteShadow`, `EffectState::{cut_outs, desaturations, silhouette_shadows}`),
  `elements/extensions.rs` (`cut_outs`, `desaturate`, `silhouette_shadow`), `layer_effects.rs` and `render_pipeline.rs`: **element
  effects.** An element can cut rounded rectangles out of what is inside it, draw it grey and cast a soft shadow of its shape.
  Each descendant is drawn in a layer whose paint carries the grey and the shadow (`layer_effects::EffectLayer`), and takes the
  cut-outs out of itself before the layer is composed, so the shadow follows what is left. Held by `bingux-ui`'s
  `desktop::tests` (`an_icon_casts_a_soft_shadow_of_its_shape_under_it`, `a_cut_out_of_an_icon_shows_what_is_behind_it`,
  `desaturating_what_is_inside_an_element_greys_it_by_the_amount`).
- `freya-components/src/baked.rs`, `svg_viewer.rs` and `image_viewer.rs`: **baked effects.** The shadow is a blur over a layer in
  every frame the element is painted, which is the dock's whole paint budget at 12 icons. An `SvgViewer` or `ImageViewer` that has
  any of those effects draws them once, on a worker, into a picture of its raster (with the same `layer_effects` the pipeline
  draws them with, so the picture is the live effect) and draws that picture as one image from then on. It is a cached asset
  keyed by the raster, the effects and the scale, so `AssetCacher::loading` (and `EmbedRoot::is_whole`) wait for it; until it lands
  the picture is drawn without its shadow, and a cut-out that is part way through fading is drawn live. `baked::set_live_only`
  turns it off on a thread, for the test that compares the two (`an_icon_with_its_effects_baked_into_its_picture_is_the_live_effect_drawn_once`)
  and for `crates/ui/tests/dock_paint_cost.rs`.
- `freya-core/src/accessibility/tree.rs`: **accessible names.** A name an element was given
  (`a11y_alt`) is never replaced by its first child's text (upstream overwrote it). A node whose
  role is named by its content (button, tab, check box, menu item, option, heading, combo box,
  cell, status) and has no name is named by all the visible text inside it, however deep,
  leaving out nested controls; a change deep inside renames it. Text and pictures inside a
  control whose children are presentational (WAI-ARIA), or inside a text field, are hidden, and an
  unnamed SVG or image is decoration. Held by `bingux-ui`'s `a11y_tests.rs`.
- `freya-components/src/input.rs`: an input's text is its accessible _value_, its placeholder a
  placeholder, and `a11y_label`, `a11y_description` and `a11y_invalid` give its name, help and
  error state (upstream read the text or the placeholder as the name).
- `freya-winit/src/bingux_scroll.rs` and `renderer.rs`: the wheel step is 64 px
  per notch (upstream 53) and touchpad movement is 1x (upstream 2x).
  `BINGUX_WHEEL_STEP` and `BINGUX_TOUCHPAD_FACTOR` override them.
- `freya-core/src/bingux_input.rs` (`WheelStep`, `WheelSteps`, `WheelRemainder`) and
  `freya-components/src/scrollviews/{scrollview,virtual_scrollview,wheel_accel}.rs`: a scroll view declares its own wheel rule
  with `wheel_steps` (a line notch and a touchpad's delta per axis, whole rows or steps with the remainder kept, and the rule of
  the Shift-swapped wheel). `BINGUX_WHEEL_STEP` is the distance of a view that declares none: a line delta still arrives scaled by
  it and the rule divides it out. `wheel_accel::apply` takes the pixels a notch moves on each axis. Held by `bingux-ui`'s
  `desktop::tests` (the table, notification list and slider wheel tests).
- `freya-core/src/events/emittable.rs`: a wheel event of `WheelSource::Pixel` (a touchpad) is divided
  by the window's scale factor, as the cursor beside it already is. Its delta is in physical pixels and
  the scroll offset is logical, so on a display scaled 2x the content moved twice as far as the fingers.
  A `Line` delta (a wheel notch, `BINGUX_WHEEL_STEP` px) is already a logical distance. Held by
  `bingux-ui`'s `motion_stress::scroll` at scale 2.
- `freya-components/src/scrollviews/use_scroll_controller.rs`: wheel and
  keyboard scrolls use an adaptive spring after Firefox's smooth scrolling: a
  motion starts quickly, glides softly while wheel events keep coming and
  settles fast once they stop (upstream: one fixed 60 ms spring).
  `BINGUX_SCROLL_SPEED` scales it (1 default, 2 twice as quick).
- `freya-components/src/scrollviews/use_scroll_controller.rs`: `scroll_to_x` and `scroll_to_y` no
  longer listen to the layout bounds they clamp against, nor does `start` listen to the animation task.
  Upstream read them with `read`, so an effect that scrolled (a "scroll to the top for a new list"
  effect) ran again on every layout, with the position it had last been told, and put the content back
  after the wheel had moved it. `offset()` reads the position without listening to it. `glide_to_y(to,
ms, ease)` scrolls over a duration along a curve, from where the content is drawn; the animation
  clock's frames drive it (`AnimationClock`, so a manual clock moves it in tests), and the spring that
  a wheel, a key or a drag starts takes over from the glide's place and speed. This changes every
  effect-based caller: `controls/segmented`, `desktop/search_preview` (a new file resets to the top
  left once, not again after each layout), `desktop/menu` and the emoji picker. The files scroll
  memory and the tree view keep their render-side rules. Held by `bingux-ui`'s
  `desktop::tests::emoji_tests`, `files::scroll_tests`, `controls::segmented` and the emoji session
  tests. It sits on top of the animation clock of `sp/ui-motion` (merged in).
- `freya-components/src/scrollviews/scrollview.rs`: a wheel scroll can be
  interrupted. Turning the wheel the other way drops the pending travel and
  starts from the content's current position. `BINGUX_SCROLL_DEBUG=1` prints
  every wheel event and animation frame to stderr.
- `freya-components/src/scrollviews/scrollview.rs`: `wheel_glide(duration_ms, ease)` makes a wheel notch glide over a
  duration along a curve (`ScrollController::glide_to_y`) in place of the adaptive spring; a new notch restarts the glide
  from where the content is drawn, and a duration of 0 lands the notch at once. A touchpad's pixel delta is unchanged.
  Held by `bingux-ui`'s `desktop::tests` (the notification history's wheel test, with and without reduced motion).
- `freya-winit/src/bingux_scroll.rs` (now `pub`) and `renderer.rs`: a raw wheel
  tap. The `MouseWheel` arm hands winit's event (`LineDelta` or `PixelDelta`,
  the phase and the window scale, before Freya drops every phase but `Moved`)
  to `bingux_scroll::tap`. `BINGUX_SCROLL_LOG=path` appends one JSON object per
  event to `path`; `bingux_scroll::enable_tap()` queues them for
  `bingux_scroll::drain_tap()` (the `scroll_probe` example reads them). Off
  (one atomic load per event) unless one of the two is set.
- `freya-core/src/events/data.rs`, `emittable.rs`, `freya-winit/src/renderer.rs`
  and the wheel handlers of `freya-components`: `WheelPhase` (`None`, `Began`,
  `Changed`, `Ended`, `Cancelled`) and `WheelEventData::phase`. Upstream hands the
  event system only the `Moved` phase of a touchpad gesture; the window now
  delivers every phase (a notch has none), and the phase reaches `emittable`
  beside `PlatformEvent::Wheel` on a thread-local
  (`set_current_wheel_phase`/`current_wheel_phase`), because other crates (the
  test harness) build that variant and a new field would break them. The
  `Ended`/`Cancelled` events carry no delta and `ScrollView`, `VirtualScrollView`
  and `DraggableCanvas` return on them; `frame_view` forwards them to its producer.
- `freya-winit/src/bingux_frame.rs` (new) and `renderer.rs`: how long a frame's
  layout, render and present took, read by `BINGUX_FRAME_STATS=1`
  (`bingux_ui::frame_view::stats`). Off, one atomic load per stage.
- `freya-core/src/runner.rs`: `Runner::has_pending_work()` drains the runner's channel into its dirty sets and says
  whether a scope or a task is waiting, running nothing. A host that sleeps between turns (`bingux_ui::embed`) asks it
  after a frame, which makes the animations' tasks ready: the channel wakes only the waker that the last
  `handle_events` left in it, and a frame's own wake must not be one more turn without a frame interval.
- `freya-components/src/scrollviews/wheel_accel.rs` (new), `scrollview.rs`,
  `virtual_scrollview.rs`, `use_scroll_controller.rs`: the wheel feel.
  `BINGUX_WHEEL_FEEL` (`current`, `raw`, `accelerated`) or
  `wheel_accel::set_feel` picks how both scroll views turn a wheel event into
  movement. `current` (default) is the behaviour above, unchanged. `raw` is
  the event's distance at once, no spring. `accelerated` scales each detent by
  a gain of 1x to 4x from the detent rate over the last 150 ms (pure
  `wheel_accel::step`, unit-tested), on top of the same spring, and makes
  `VirtualScrollView` drop pending travel on reversal as `ScrollView` does.
  Not the default yet: the `scroll_probe` example compares the three.
  `ScrollController::motion()` reports the spring's velocity.
- `freya-components/src/scrollviews/shared.rs`, `scrollbar.rs`,
  `scrollview.rs` and `virtual_scrollview.rs`: an auto-hidden scrollbar stays
  for 3 s after the last scroll or pointer movement, then fades out over
  400 ms, and fades back in over 120 ms (upstream: it vanishes after 0.8 to
  1.6 s with no fade). The idle check sleeps until the 3 s are up and runs
  no timer while the bar is hidden.
- `freya-components/src/scrollviews/shared.rs`, `scrollbar.rs`, `scrollview.rs`
  and `virtual_scrollview.rs`: `ScrollView::scrollbar_inset_bottom(px)` keeps
  a vertical bar `px` clear of the bottom edge, so a page that touches a
  rounded window corner does not sit on it. The track, thumb and cursor maths
  subtract the inset (`end_inset`); the default is 0 (upstream).
  `ScrollView::scrollbar_inset_top(px)` does the same at the top
  (`start_inset`), so the bar starts below a header that floats over the
  content.
- `freya-components/src/scrollviews/scrollview.rs`: `ScrollView::line_step_x(px)`
  makes a notch of a sideways *line* wheel (a separate horizontal wheel, not a
  touchpad, not a vertical notch and not a shift-turned vertical wheel) move the
  content `px` instead of the global wheel step (`BINGUX_WHEEL_STEP`): the
  movement is scaled by `px / wheel_step()`, and left as it is when the step is
  not positive. The default is `None`, the upstream behaviour.
- `freya-components/src/scrollviews/scrollbar.rs`: the track is placed by an
  absolute `left(-20)` (`top(-20)` for a horizontal bar) instead of an
  `offset_x`/`offset_y` on the absolute box (upstream). A right to left window
  mirrors an absolute position with its holder, but an offset on a mirrored box
  was applied twice once the bar's subtree was measured again (a page that
  changes height under it), putting the bar 40 px outside the window
  (`controls::direction_tests::a_page_scrollbar_in_a_phone_window_...`).
- `freya-components/src/scrollviews/virtual_scrollview.rs`:
  `VirtualScrollView::initial_size(Size2D)` seeds the measured size of the
  visible area. A scroll view knows its size only after its first layout, so
  its first render builds one row and, as the content outgrows a viewport of
  nothing, a scrollbar; the Files view passes the size its tab's last view had
  and draws the settled rows, scrollbar and columns in the first frame.
- `freya-components/src/scrollviews/activity.rs` (new), `scrollview.rs` and
  `virtual_scrollview.rs`: a window-level scroll signal. `ScrollActivity` is
  provided once per window (`provide_scroll_activity`, called by `WindowHost`);
  every `ScrollView` and `VirtualScrollView` reads it with `scroll_activity()`
  and pulses it from a wheel notch that moved the content and from every frame
  in which the content has a new position (a glide, a scrollbar drag, keys, a
  drag of the content). `scrolling()` (subscribing) and `is_scrolling()` read
  it; it clears after `SCROLL_STILL` (200 ms) without a pulse. Bingux tooltips
  and the file view's detail card stay down while it is set. A view with no
  provider above it does nothing (upstream has no such signal).
- `freya-components/src/gif_viewer.rs`: `GifViewer::pause(GifPause)` holds an animated GIF on the
  frame it shows while the flag is set and lets it go on from there when it is cleared (upstream
  has no pause). The Preview app's Play and Pause use it.
- `freya-components/src/input.rs`: the text field reports its caret and
  selection to the app. `Input::probe(State<InputProbe>)` writes the focus,
  the field's window area, the caret rectangle and the selection ends on each
  change. `Input::request(State<Option<InputRequest>>)` takes `SelectWordAt`
  (select the word at a window point) and `DragSelectionEnd` (drag a selection
  handle). Both are inert unless the app sets them, so upstream behaviour is
  unchanged.
- `freya-components/src/input.rs`: a text field can stay focused while its own
  overlay has the keyboard. `Input::focus_within(bool)` (it replaces
  `keep_selection`) draws and reports the input as focused while its context
  menu is open: the caret stays on and steady, the selection and background
  are the focused ones, and the probe still reports a caret. The overlay's keys
  go to the overlay; the input only looks and reports as the focus owner.
  `Input::read_only(bool)` keeps the caret, selection, Select all and Copy and
  ignores typing, deleting, Cut and Paste. A pointer release of any button
  inside the input or its companions (the edit bar) now counts as inside, so a
  right click on a focused field no longer blurs it (upstream blurred it on any
  press that was not a touch tap). The `trailing` element is no longer wrapped
  in 8 px of right padding: the app sets its own inset from the field's edge.
- `freya-components/src/input.rs`: the `leading` element is no longer wrapped in
  8 px of left padding (the app sets its own inset, as for `trailing`), and
  `Input::role(AccessibilityRole)` replaces the role the mode gives (a search
  field is a `SearchInput`). Upstream gives every input its text role.
- `freya-components/src/input.rs`: `Input::keep_focus_when(Callback<(), bool>)`.
  The input's global pointer-up blurs a focused input for any release outside
  it, but the shield of a popup the input owns (its context menu) takes the
  press that dismisses the popup, so that release is not a press outside. The
  owner's callback is asked at each such release; `true` keeps the focus.
- `freya-core/src/accessibility/dirty_nodes.rs` and `tree.rs`: a pending
  absolute focus (`Node`) is no longer lost when a relative move (`Forward`,
  `Backward`) is requested before the next accessibility update. The last request
  still wins, but the node focus is kept as `anchor_focus` and applied first, so
  the relative move starts from it. A Tab off the last control of a modal scope
  lands on the scope's end sentinel, which asks for its start and then asks for
  a move on; both requests reach Freya within one update, and without the anchor
  the second replaced the first and Tab left the dialog for the page behind it.
- `freya-winit/src/modifiers.rs` and `renderer.rs`: `freya_winit::modifiers::live()`
  returns the keyboard modifiers held right now. The renderer stores each
  `ModifiersChanged` there. Pointer events carry no modifiers, so a press
  handler reads this at press time to tell Alt-click apart. Tracking Alt from
  key events goes stale when focus leaves the window.
- `freya-components/src/input.rs`: a touch press on the field (the focus press
  on the input and on its paragraph, and the pointer press) does not call
  `stop_propagation()`. Freya cancels the global pointer down and up for a
  touch once a press is stopped, so the text field's global handlers could
  not hear a tap, long press or drag. Mouse presses still stop as upstream.
- `freya-winit/src/renderer.rs`: a touch start sets the navigation mode to pointer, as a
  mouse press does (upstream sets it only for the mouse). The focus ring is for keyboard
  focus, so a finger on a control draws no ring.
- `freya-components/src/scrollviews/virtual_scrollview.rs`:
  `VirtualScrollView::pass_ctrl_wheel(bool)`. When true and Ctrl is held, the
  view neither scrolls on the wheel nor stops the event, so an ancestor's
  `on_wheel` can use Ctrl+wheel to zoom. Ctrl is tracked from the global key
  events like Shift; any other key press re-reads the modifiers it carries, so
  a Ctrl released while the window had no focus does not stay stuck. The
  default is false (upstream).

- `freya-components/src/image_viewer.rs`: `ImageSource::load` drops the encoded
  file once the image is a raster, instead of caching it with the decoded
  image for the asset's age (an hour). A folder of wallpapers held every full
  file in memory: about 500 MB for 31 pictures. At most two images decode at once
  (upstream: four), which halves the peak while a large folder opens.

- `freya-components/src/image_viewer.rs`: `ImageViewer::fade_in(ms)`: an image
  that arrives after the viewer was first drawn fades in from transparent, over
  whatever the caller drew behind it (the Appearance hero's stand-in), instead
  of popping in. An image already in the cache shows at once. Also,
  `ImageSource::bytes` returns in-memory bytes without a thread round trip.

- `freya-components/src/svg_viewer.rs`, `cache.rs`: `warm_svg(source, px,
colour)` rasterises an SVG on a worker into the asset cache under the key an
  `SvgViewer` of that size and colour looks up, and `AssetCacher::reserve`
  claims the entry first so a viewer that mounts meanwhile waits for it instead
  of rasterising the same icon again. Bingux's `icons::warm` uses it to have
  the sidebar and header icons ready for the first frame.

- `freya-components/src/svg_viewer.rs`, `cache.rs`: **an SVG raster's pixels are made, and freed, by the thread that shows
  it.** Upstream makes the raster on the worker (`raster_n32_premul` inside the `thread` closure) and hands the finished
  `SkImage` back, so its pixel buffer is in the worker's malloc arena and the thread that drops the picture (in a
  compositor, the plugin thread every plugin shares) frees it there: `free` takes that arena's lock, and sleeps on it for as
  long as the thread holding it is not running. Here the viewer allocates the buffer on its own thread before it starts the
  worker, the worker draws into it (`wrap_pixels`) and returns it, and the picture is an `ImageHandle::from_rgba` over it,
  freed on the thread that made it. What the worker allocates for itself is freed by the worker. `AssetCacher::cached()`
  lists the cached values, so a test can look at what the cache holds (`crates/ui/tests/pixel_arena.rs`).

- `freya-components/src/svg_viewer.rs`: `SvgViewer::keep_previous(true)`: the viewer goes on drawing the last picture that was
  ready while the next one (the same viewer with another source or size) is being rasterised, and when that raster fails,
  instead of an empty box or the error. Upstream swaps the picture for the loader (or an empty box with `show_loader(false)`)
  at every change, so a picture that changes every second and is rasterised on a worker blinked once per change (Bingux's
  metric graphs). The viewer holds the picture, which is not reachable from outside it, so the behaviour cannot sit in
  `MetricGraph`. Also `rasterizations_begun()`: how many rasterisations the calling thread has begun, a count for tests
  (a picture made twice shows in it), and `rasterizations_in_place()`: how many of them the thread drew itself, in its own turn,
  instead of on a worker (a test of a surface on a shared thread counts them instead of timing a turn).

- `freya-animation/src/hook.rs`: an animation tick adds at most 34 ms to the
  animation's clock, and the first tick adds nothing. Upstream adds the whole
  wall time since the animation started, which includes the frame that
  started it. A slide started by a page mounting (a slow frame) jumped to its
  end in one frame, so Back seemed to have no slide-out; a hitch now delays an
  animation by a frame or two instead of skipping it.

- `freya-core/src/style/render_callback.rs`, `elements/rect.rs`:
  `RenderCallback::snapped_to_pixels()`. A box whose background is a drawing
  can ask to sit on whole device pixels: its corner and size are rounded
  (leaning a thousandth of a pixel upward, so float noise cannot flip a tie),
  and so are its clip and the box the callback is given. Without it a box at a
  fractional position (at 1.25x most are) is clipped through the middle of its
  edge pixels, which half-covers the last row and column of a picture that is
  meant to land pixel for pixel. Bingux's frame view uses it
  (`style::painted_on_pixels`); every other callback is unchanged.
- `freya-core/src/layers.rs`, `data.rs`, `tree.rs`: **nodes on one layer paint in tree order.**
  A node's layer is its parent's plus one (plus its `Layer::Relative`), so siblings, and cousins
  at one depth, share a layer. Upstream keeps a layer's nodes in a hash set and paints and hits
  them in the set's iteration order (its docs, as of `91a4219a6b`, say "no guaranteed painting
  order"), so of two overlapping nodes the one that showed depended on their node ids: the
  browser's load bar track vanished under the page on a phone-sized window. `Layers` now keeps
  each layer as a list in depth-first tree order: a later node paints over, and takes the
  pointer before, an earlier one. Adding, removing or moving a node, or changing a node's layer,
  marks the lists stale, and `apply_mutations` rebuilds them in one walk of the tree, reusing
  their storage; a frame without such a change does no work for it. Held by `bingux-ui`'s
  `paint_order_tests`.
- `freya-winit/src/extensions.rs`, `window.rs`, `renderer.rs`:
  `WinitPlatformExt::set_ime_cursor_area(window, Option<Area>)`. Upstream puts
  the input method's popup at the whole focused node; a node that draws its own
  text caret (the frame view, for a web page) places it at the caret, and `None`
  puts it back. `AppWindow::set_ime_cursor_override` keeps the area and asks for
  an accessibility update, which applies it (`process_accessibility_update` and
  the first update both read it).
- `freya-winit/src/bingux_scroll.rs`: `wheel_step()` and `touchpad_factor()`
  are `pub` (they were `pub(crate)`), so a component that forwards the wheel
  can tell a notch from the pixels Freya made of it.

These crates are MIT licensed by the Freya authors. Tests, benches and examples are
not copied. Drop this directory and the patch entries when upstream exposes these
settings and catches panics itself.

## `torin` and right to left

`torin` 0.5.0-rc.13 is vendored too (patched in every app manifest and `crates/ui`, like the Freya crates) so
the layout engine can mirror. `Node::rtl` reflects a node's stacked and absolute children about its
box after they are laid out left to right (margins are swapped with the child, global positions stay
physical, scroll offsets keep their sign), and the cached-layout fast path re-measures a child whose
mirrored place changed. `Size::inner_sized` is public. The unused optional `hotpath` dependency is
removed so `cargo test` runs in place (`tests/rtl.rs` is the mirroring suite).
The scroll fast path (a node whose only change is its `offset_x`/`offset_y`, `DirtyReason::InnerLayout`)
returns "not revalidated": the node keeps the place its parent gave it, which is already mirrored, and the
parent must not mirror it a second time (it did, so a scrolled strip of tabs in a right-to-left window ended
up a content width off the screen; `tests/rtl.rs`, `a_scrolled_node_in_a_mirrored_parent_...`). The
fast path is also skipped when the parent is measured again (it places its children again in its own left
to right frame, which a cached, already mirrored place is not in), and a node measured as the root of a
partial relayout is mirrored in its mirrored parent (`Torin::measure`), so every relayout matches a layout
from scratch (`a_subtree_measured_again_from_a_root_below_a_mirrored_parent_...`).

`torin/src/measure.rs` (`measure_children`): **a minimum size is a floor, not an addition.** The children of an
auto-sized node are stacked onto `parent_area`, which `measure_node` hands in already taken to the node's minimum
size, and along the stacking axis each child's size is added to it. An auto-width row with a 36 px minimum and 12 px
of padding either side came out the minimum plus its content wide where the larger of the minimum and its padding
plus its content was meant: a 12 px padded button 12 px wider than its label. (A column was right: across its
children it takes the widest with `max`.) `measure_children` now starts the main axis of an `inner_sized()` node from
its own padding and margin, so the sum is `padding + content`, and `measure_node` applies the minimum to that sum as it
already did. The size the node had on entry is kept as `floor` for the alignments of the initial phase, which work in
the room of a `Size::Inner` node (`max(content, minimum)`), so a row with a minimum width and `justify(Align::End)`
still ends at the end of the minimum. The change is 29 lines in that one function; its tests are in
`tests/size.rs` (`a_minimum_size_is_the_floor_of_an_auto_sized_parent`,
`a_minimum_size_inside_an_auto_sized_row_adds_up_as_the_floor`, `content_is_aligned_inside_a_minimum_size`), and
`bingux-ui`'s `min_width_tests` hold the same for `min_w` and `ActionButton`.

`freya-core` carries the other half: an inherited `TextDirection` (`.text_direction(..)`), the
`Node::rtl` flag synced from it by `Tree` (also for a replaced element, `set_scale_factor` and a
changed direction), paragraphs shaped and laid out in that direction (`elements/text_layout.rs`), the
default `TextAlign::Start`, the resolved alignment kept in `ParagraphHolderInner::align` for a caret
in an empty line, and borders, corner radii, shadows and linear gradients drawn reflected
(`render_rect` takes the direction). In left to right every one of these is the identity.

`freya-core/src/elements/text_layout.rs` (`fit`): a label or paragraph is "shrink-wrapped" (laid out at its own
width, so right to left it is aligned to the right of a box exactly as wide as the text) when its width is
`Inner` and it has no minimum width. Torin's default minimum width is `Size::Inner`, not zero pixels; `fit` took
only `Pixels(0)` for "no minimum", so every ordinary label counted as having one, was laid out at the whole room
of its row and drawn that far toward the end of a box as wide as the text. A tab title was cut ("Folde"), a file
name in a list or a sidebar row was painted outside its cell (nothing visible), a header title ran off the bar.
`controls::tab_tests` (`a_title_that_fits_...`, `a_tabs_title_is_drawn_whole_...`) draw it in both directions.

## `winit` and popup windows

`winit` 0.30.13 is vendored (patched in every app manifest and `crates/ui`, like the Freya crates) so a window can be
an `xdg_popup`: a menu, dropdown list or popover the compositor places against its parent, which can
leave the parent's bounds. `design/popup-windows.md` has the evidence and the decisions. Changes:

- `platform/wayland.rs`, `platform_impl/linux/mod.rs`: `WindowAttributesExtWayland::with_popup(PopupAttributes)`
  (parent, anchor rect, anchor, gravity, offset, constraint adjustment, card size, shadow `margin`, grab).
- `platform_impl/linux/wayland/window/role.rs` (new): `Role`, the `xdg_toplevel` or `xdg_popup` behind a
  window. `window/popup.rs` (new): the positioner. `window/{mod,state}.rs`: popup creation (fails with `Err`
  when refused), geometry and input region = the card, `request_inner_size` = `xdg_popup.reposition`,
  `WindowAttributes::with_parent_window` sets `xdg_toplevel.set_parent`. `state.rs`: `PopupHandler`
  (`Moved` = the compositor's placement, `popup_done` = `CloseRequested`). `event_loop/mod.rs`: the deepest
  popup is destroyed first, a window with an open popup waits (the other order ends the connection).
- `Cargo.toml` has no examples, tests or dev-dependencies.

`freya-core/src/lifecycle/context.rs`: `snapshot_contexts` / `provide_context_snapshot` copy every context
visible from a scope into another window's runner (a popup's content reads its opener's tokens and state).

`freya-winit`: `popup.rs` (new: `supported`, `placed`, `PopupMarker`), `config.rs` (`with_popup`, `with_parent`),
`window.rs` and `renderer.rs` (parent handle, popup creation that cannot take the app down, a popup's keys go to
the window it grew from, focus swallowed between a window and its popups), `extensions.rs` (`try_launch_window`).

- `freya-core/src/tree.rs`: a removal by index checks that the child at that index is the removed node and
  otherwise removes it by id. A node removed after a sibling of the same parent was at a shifted index, so
  removing by position took the wrong sibling out and left the removed node listed as a child with no
  element; the tree walk of the test runner (`find_many`) then unwrapped `None` (taxonomy page
  `files/file-manager-and-chooser`, `freya-testing` `lib.rs:663`). A guard for this is
  `controls::tooltip::tests`' neighbours in `bingux-taxonomy` (`tests.rs`, every page opens).

## `freya-core` input state, for hosts without winit

- `freya-core/src/bingux_input.rs` (new): the modifier keys held right now
  (`set_live_modifiers`, `live_modifiers`) and the wheel tuning (`wheel_step`, `touchpad_factor`),
  which `freya-winit` kept in `modifiers.rs` and `bingux_scroll.rs`. A host without winit
  (`bingux_ui::embed`) feeds the same state, so alt and ctrl clicks and the 64 px wheel step behave
  as in a window. `freya-winit/src/bingux_scroll.rs` re-exports the wheel functions;
  `freya-winit/src/modifiers.rs` is gone (its caller, the renderer, sets the state in `freya-core`).
- `freya-core/src/bingux_frame.rs` (moved from `freya-winit`): the frame timing for
  `BINGUX_FRAME_STATS`, which the embed host records into too. With the stats on, it also keeps the
  time of each named component's own render (`component`, `take_components`), and `guard.rs`
  `render` records it, so a host can report which component made a first frame slow.
- `freya-core/src/lib.rs`: `integration` also exports `ragnarok`'s `EventsMeasurerRunner` and
  `EventsExecutorRunner`, the traits a host needs to run `EventsMeasurerAdapter` and
  `EventsExecutorAdapter` (`freya-testing` takes ragnarok directly).

## `freya-core` image saturation

- `freya-core/src/elements/image.rs` and `extensions.rs`: `ImageData::saturation` and `ImageExt::saturation`, a colour matrix
  applied while the image is drawn (-1 grey, 0 as it is, 1 twice as saturated). It is Qt's `MultiEffect.saturation`, which the QML
  lock draws: `mix(vec3(gray), rgb, 1.0 + saturation)` with `gray = dot(rgb, vec3(0.299, 0.587, 0.114))` (Rec. 601 weights, not
  Rec. 709), from `src/effects/data/shaders/multieffect.frag` of qtdeclarative 6.9.3. Upstream has
  `blur` and no way to change an image's colour; the lock screen's field draws the wallpaper blurred and a little more saturated
  behind its glass.

## `freya-core` test clock

- `freya-core/src/clock.rs` (new), `io/timer.rs`, `Cargo.toml` (`test-harness` feature): **one clock for everything that measures time.**
  `clock::now()` and `clock::elapsed(since)` are the real clock, and `timer(duration)` is `async_io::Timer`, until a test calls
  `clock::test::install()` on its thread (the feature is on with `bingux-ui`'s `testing` feature): then `now()` reads a clock that only
  `clock::test::advance(by)` moves, and a timer fires when the clock has moved past its deadline. `Snapshot` steps the app 16 ms at a
  time with no sleep, so a 500 ms hover delay is 32 steps. Without the feature none of it is compiled. `clock::real_now()` is for
  time that must stay real.
- Callers moved from `Instant::now()` and `.elapsed()` to the clock: `freya-core/src/events_combos.rs` (the multi-click window),
  `freya-animation/src/hook.rs` (the delta of every animation step), and in `freya-components`
  `scrollviews/{activity,shared,use_scroll_controller,wheel_accel}.rs` (scroll activity, the scrollbar's idle timer, the fling's
  drag velocity and damping, the wheel's acceleration). Diagnostics (`guard.rs`, the `BINGUX_SCROLL_DEBUG` log) stay on the real clock.
- `freya-components/src/cursor_blink.rs`: a `Timeout` of its own in place of `freya_sdk::timeout::Timeout`, which stamps the
  real `Instant` and so never reported its time as elapsed under a test clock. `freya-components` still lists `freya-sdk` in its
  manifest (the lock files of every app would change if it left); nothing in it uses the crate any more.
- `freya-edit` (a copy of the crate without its `tests/` directory; its unit tests are in the source files):
  `src/editor_history.rs` stamps a transaction with `freya_core::clock::now()` and measures the grouping window with
  `clock::elapsed`, where upstream reads the real `Instant`. Under a test clock two edits group while the clock stands still
  and part once a step has passed the window (`bingux-ui`'s `controls::text_field` tests type into a field across a step).
- `freya-core/src/bingux_input.rs`: with the `test-harness` feature the held modifiers (`set_live_modifiers`, `live_modifiers`) are per thread
  instead of one process-wide atomic: tests run side by side in one process, and one test's Alt held was seen by another.
