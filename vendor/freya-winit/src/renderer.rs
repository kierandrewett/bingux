use std::{
    borrow::Cow,
    fmt,
    rc::Rc,
};

#[cfg(feature = "accessibility")]
use accesskit_winit::WindowEvent as AccessibilityWindowEvent;
use freya_components::cache::AssetCacher;
use freya_core::{
    integration::*,
    metrics::Metrics,
    prelude::GlobalTasks,
};
use freya_engine::prelude::{
    FontCollection,
    FontMgr,
    SkData,
    TypefaceFontProvider,
    register_font_typeface,
};
use futures_util::{
    FutureExt as _,
    StreamExt,
    select,
};
use ragnarok::EventsExecutorRunner;
use rustc_hash::FxHashMap;
use torin::prelude::{
    CursorPoint,
    Size2D,
};
#[cfg(all(feature = "tray", not(target_os = "linux")))]
use tray_icon::TrayIcon;
#[cfg(feature = "accessibility")]
use winit::dpi::{
    LogicalPosition,
    LogicalSize,
};
use winit::{
    application::ApplicationHandler,
    event::{
        ElementState,
        Ime,
        MouseScrollDelta,
        Touch,
        TouchPhase,
        WindowEvent,
    },
    event_loop::{
        ActiveEventLoop,
        EventLoopProxy,
    },
    window::{
        Theme,
        WindowId,
    },
};

#[cfg(feature = "accessibility")]
use crate::integration::is_ime_role;
use crate::{
    accessibility::AccessibilityTask,
    config::{
        CloseDecision,
        WindowConfig,
    },
    drivers::{
        GraphicsContext,
        GraphicsDriver,
    },
    plugins::{
        PluginEvent,
        PluginHandle,
        PluginsManager,
    },
    window::AppWindow,
    winit_mappings::{
        self,
        map_winit_mouse_button,
        map_winit_touch_force,
        map_winit_touch_phase,
    },
};

pub struct WinitRenderer {
    pub windows_configs: Vec<WindowConfig>,
    #[cfg(feature = "tray")]
    pub(crate) tray: (
        Option<crate::config::TrayIconGetter>,
        Option<crate::config::TrayHandler>,
    ),
    #[cfg(all(feature = "tray", not(target_os = "linux")))]
    pub(crate) tray_icon: Option<TrayIcon>,
    pub resumed: bool,
    pub windows: FxHashMap<WindowId, AppWindow>,
    pub global_contexts: GlobalContexts,
    pub proxy: EventLoopProxy<NativeEvent>,
    pub plugins: PluginsManager,
    pub fallback_fonts: Vec<Cow<'static, str>>,
    pub font_provider: TypefaceFontProvider,
    pub font_manager: FontMgr,
    pub font_collection: FontCollection,
    pub exit_on_close: bool,
    pub gpu_resource_cache_limit: usize,
    pub graphics_context: GraphicsContext,
}

impl Drop for WinitRenderer {
    fn drop(&mut self) {
        let tasks = self.global_contexts.get_context::<GlobalTasks>();
        tasks.clear();
        for window_id in self.windows.keys() {
            Platform::get().unregister_window(*window_id);
        }
        self.windows.clear();
        // Cancel cleanup tasks spawned during window teardown.
        tasks.clear();
        self.global_contexts.unregister();
    }
}

pub struct RendererContext<'a> {
    pub windows: &'a mut FxHashMap<WindowId, AppWindow>,
    pub global_contexts: &'a GlobalContexts,
    pub proxy: &'a mut EventLoopProxy<NativeEvent>,
    pub plugins: &'a mut PluginsManager,
    pub fallback_fonts: &'a mut Vec<Cow<'static, str>>,
    pub font_manager: &'a mut FontMgr,
    pub font_collection: &'a mut FontCollection,
    pub active_event_loop: &'a ActiveEventLoop,
    pub gpu_resource_cache_limit: usize,
    pub graphics_context: &'a mut GraphicsContext,
}

impl RendererContext<'_> {
    pub fn launch_window(&mut self, mut window_config: WindowConfig) -> WindowId {
        resolve_parent(self.windows, &mut window_config);
        let app_window = AppWindow::new(
            window_config,
            self.active_event_loop,
            self.proxy,
            self.plugins,
            self.font_collection,
            self.font_manager,
            self.fallback_fonts,
            self.gpu_resource_cache_limit,
            self.graphics_context,
        );

        let window_id = app_window.window.id();

        self.proxy
            .send_event(NativeEvent::Window(NativeWindowEvent {
                window_id,
                action: NativeWindowEventAction::PollRunner,
            }))
            .ok();

        self.windows.insert(window_id, app_window);

        window_id
    }

    pub fn windows(&self) -> &FxHashMap<WindowId, AppWindow> {
        self.windows
    }

    pub fn windows_mut(&mut self) -> &mut FxHashMap<WindowId, AppWindow> {
        self.windows
    }

    pub fn exit(&mut self) {
        self.active_event_loop.exit();
    }
}

#[derive(Debug)]
pub enum NativeWindowEventAction {
    PollRunner,

    #[cfg(feature = "accessibility")]
    Accessibility(AccessibilityWindowEvent),

    PlatformEvent(PlatformEvent),

    /// Bingux inspector: run layout again on the next frame, see `RequestLayout`.
    RequestLayout,

    User(UserEvent),
}

/// Proxy wrapper provided to launch tasks so they can post callbacks executed inside the renderer.
#[derive(Clone)]
pub struct LaunchProxy(pub EventLoopProxy<NativeEvent>);

impl LaunchProxy {
    /// Queue a callback to be run on the renderer thread with access to a [`RendererContext`].
    ///
    /// The call dispatches an event to the winit event loop and returns right away. The
    /// callback runs later, when the event loop picks it up. Its return value is delivered
    /// through the returned oneshot [`Receiver`](futures_channel::oneshot::Receiver), which
    /// can be `.await`ed or dropped.
    ///
    /// The callback runs outside a window context. Use explicit window IDs for window APIs.
    pub fn post_callback<F, T: 'static>(&self, f: F) -> futures_channel::oneshot::Receiver<T>
    where
        F: FnOnce(&mut RendererContext) -> T + 'static,
    {
        let (tx, rx) = futures_channel::oneshot::channel::<T>();
        let cb = Box::new(move |ctx: &mut RendererContext| {
            let res = (f)(ctx);
            let _ = tx.send(res);
        });
        let _ = self
            .0
            .send_event(NativeEvent::Generic(NativeGenericEvent::User(
                GlobalUserEvent::Erased(SingleThreadErasedEvent(Box::new(
                    NativePlatformErasedEventAction::RendererCallback(cb),
                ))),
            )));
        rx
    }
}

pub type RendererCallback = Box<dyn FnOnce(&mut RendererContext) + 'static>;

pub enum NativePlatformErasedEventAction {
    LaunchWindow {
        window_config: Box<WindowConfig>,
        ack: futures_channel::oneshot::Sender<WindowId>,
    },
    CloseWindow(WindowId),
    RendererCallback(RendererCallback),
}

#[derive(Debug)]
pub struct NativeWindowEvent {
    pub window_id: WindowId,
    pub action: NativeWindowEventAction,
}

#[cfg(feature = "tray")]
#[derive(Debug)]
pub enum NativeTrayEventAction {
    TrayEvent(tray_icon::TrayIconEvent),
    MenuEvent(tray_icon::menu::MenuEvent),
    LaunchWindow(SingleThreadErasedEvent),
}

#[cfg(feature = "tray")]
#[derive(Debug)]
pub struct NativeTrayEvent {
    pub action: NativeTrayEventAction,
}

pub enum NativeGenericEvent {
    PollFutures,
    User(GlobalUserEvent),
}

impl fmt::Debug for NativeGenericEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NativeGenericEvent::PollFutures => f.write_str("PollFutures"),
            NativeGenericEvent::User(event) => f.debug_tuple("User").field(event).finish(),
        }
    }
}

/// # Safety
/// The values are never sent, received or accessed by other threads other than the main thread.
/// This is needed to send `Rc<T>` and other non-Send and non-Sync values.
unsafe impl Send for NativeGenericEvent {}
unsafe impl Sync for NativeGenericEvent {}

#[derive(Debug)]
pub enum NativeEvent {
    Window(NativeWindowEvent),
    #[cfg(feature = "tray")]
    Tray(NativeTrayEvent),
    Generic(NativeGenericEvent),
    Preferences(mundy::Preferences),
}

#[cfg(feature = "accessibility")]
impl From<accesskit_winit::Event> for NativeEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        NativeEvent::Window(NativeWindowEvent {
            window_id: event.window_id,
            action: NativeWindowEventAction::Accessibility(event.window_event),
        })
    }
}

/// Finds the window handle of the parent a new window asked for, so winit can parent the
/// toplevel (`xdg_toplevel.set_parent`).
fn resolve_parent(windows: &FxHashMap<WindowId, AppWindow>, config: &mut WindowConfig) {
    use winit::raw_window_handle::HasWindowHandle;
    if config.parent_handle.is_none()
        && let Some(parent) = config.parent
    {
        config.parent_handle = windows
            .get(&parent)
            .and_then(|app| app.window.window_handle().ok())
            .map(|handle| handle.as_raw());
    }
}

impl WinitRenderer {
    /// The window that hears the keys of `id`: a popup's belong to the window it grew from.
    fn input_target(&self, mut id: WindowId, event: &WindowEvent) -> WindowId {
        if !matches!(
            event,
            WindowEvent::KeyboardInput { .. } | WindowEvent::ModifiersChanged(_) | WindowEvent::Ime(_)
        ) {
            return id;
        }
        for _ in 0..64 {
            match self.windows.get(&id).and_then(|app| app.popup_parent) {
                Some(parent) if self.windows.contains_key(&parent) => id = parent,
                _ => break,
            }
        }
        id
    }

    /// The window a popup grew from, all the way up to the toplevel.
    fn family_root(&self, mut id: WindowId) -> WindowId {
        for _ in 0..64 {
            match self.windows.get(&id).and_then(|app| app.popup_parent) {
                Some(parent) if self.windows.contains_key(&parent) => id = parent,
                _ => break,
            }
        }
        id
    }

    /// Whether a focus change is only the compositor handing the keyboard between a window and
    /// its popups: a popup is never focused or unfocused, and a window with a popup open keeps
    /// looking focused.
    fn swallow_focus(&self, id: WindowId, event: &WindowEvent) -> bool {
        let WindowEvent::Focused(focused) = event else {
            return false;
        };
        let Some(app) = self.windows.get(&id) else {
            return false;
        };
        if app.popup_parent.is_some() {
            return true;
        }
        !*focused
            && self
                .windows
                .iter()
                .any(|(other, app)| app.popup_parent.is_some() && self.family_root(*other) == id)
    }
}

impl ApplicationHandler<NativeEvent> for WinitRenderer {
    fn resumed(&mut self, active_event_loop: &winit::event_loop::ActiveEventLoop) {
        #[cfg(target_os = "linux")]
        crate::popup::set_supported(
            winit::platform::wayland::ActiveEventLoopExtWayland::is_wayland(active_event_loop),
        );
        if !self.resumed {
            #[cfg(feature = "tray")]
            {
                #[cfg(not(target_os = "linux"))]
                if let Some(tray_icon) = self.tray.0.take() {
                    self.tray_icon = Some((tray_icon)());
                }

                #[cfg(target_os = "macos")]
                {
                    use objc2_core_foundation::CFRunLoop;

                    let rl = CFRunLoop::main().expect("Failed to run CFRunLoop");
                    CFRunLoop::wake_up(&rl);
                }
            }

            for window_config in self.windows_configs.drain(..) {
                let app_window = AppWindow::new(
                    window_config,
                    active_event_loop,
                    &self.proxy,
                    &mut self.plugins,
                    &mut self.font_collection,
                    &self.font_manager,
                    &self.fallback_fonts,
                    self.gpu_resource_cache_limit,
                    &mut self.graphics_context,
                );

                self.proxy
                    .send_event(NativeEvent::Window(NativeWindowEvent {
                        window_id: app_window.window.id(),
                        action: NativeWindowEventAction::PollRunner,
                    }))
                    .ok();

                self.windows.insert(app_window.window.id(), app_window);
            }
            self.resumed = true;

            subscribe_preferences(self.proxy.clone());

            let _ = self
                .proxy
                .send_event(NativeEvent::Generic(NativeGenericEvent::PollFutures));
        } else {
            // [Android] Recreate the GraphicsDriver when the app gets brought into the foreground after being suspended,
            // so we don't end up with a completely black surface with broken rendering.
            let old_windows: Vec<_> = self.windows.drain().collect();
            for (old_id, mut app_window) in old_windows {
                let (new_driver, new_window) = GraphicsDriver::new(
                    active_event_loop,
                    app_window.window_attributes.clone(),
                    self.gpu_resource_cache_limit,
                    app_window.renderer,
                    &mut self.graphics_context,
                );

                let new_id = new_window.id();
                Platform::get().unregister_window(old_id);
                app_window.platform.id = new_id.into();
                app_window.platform.sender = Rc::new({
                    let proxy = self.proxy.clone();
                    move |event| {
                        let _ = proxy.send_event(NativeEvent::Window(NativeWindowEvent {
                            window_id: new_id,
                            action: NativeWindowEventAction::User(event),
                        }));
                    }
                });
                app_window
                    .runner
                    .provide_root_context(|| CurrentWindowId(app_window.platform.id));
                Platform::get().register_window(app_window.platform.clone());
                app_window.driver = new_driver;
                app_window.window = new_window;
                app_window.process_layout_on_next_render = true;
                app_window.tree.layout.reset();

                self.windows.insert(new_id, app_window);

                self.proxy
                    .send_event(NativeEvent::Window(NativeWindowEvent {
                        window_id: new_id,
                        action: NativeWindowEventAction::PollRunner,
                    }))
                    .ok();
            }
        }
    }

    fn user_event(
        &mut self,
        active_event_loop: &winit::event_loop::ActiveEventLoop,
        event: NativeEvent,
    ) {
        // Bingux patch: a panic while handling an event is caught and reported
        // (`freya_core::guard`), never unwound into winit, which would abort. A
        // failed runner poll marks every scope dirty so the next poll rebuilds
        // the tree from the components' state.
        let polled = match &event {
            NativeEvent::Window(NativeWindowEvent {
                window_id,
                action: NativeWindowEventAction::PollRunner,
            }) => Some(*window_id),
            _ => None,
        };
        let outcome = freya_core::guard::framework("user event", || {
        match event {
            NativeEvent::Generic(NativeGenericEvent::PollFutures) => {
                GlobalTasks::get().poll();
            }
            NativeEvent::Preferences(prefs) => {
                for app in self.windows.values_mut() {
                    app.platform
                        .accent_color
                        .set_if_modified(prefs.accent_color);
                }
            }
            #[cfg(feature = "tray")]
            NativeEvent::Tray(NativeTrayEvent { action }) => {
                let renderer_context = RendererContext {
                    fallback_fonts: &mut self.fallback_fonts,
                    active_event_loop,
                    windows: &mut self.windows,
                    global_contexts: &self.global_contexts,
                    proxy: &mut self.proxy,
                    plugins: &mut self.plugins,
                    font_manager: &mut self.font_manager,
                    font_collection: &mut self.font_collection,
                    gpu_resource_cache_limit: self.gpu_resource_cache_limit,
                    graphics_context: &mut self.graphics_context,
                };
                match action {
                    NativeTrayEventAction::TrayEvent(icon_event) => {
                        use crate::tray::TrayEvent;
                        if let Some(tray_handler) = &mut self.tray.1 {
                            (tray_handler)(TrayEvent::Icon(icon_event), renderer_context)
                        }
                    }
                    NativeTrayEventAction::MenuEvent(menu_event) => {
                        use crate::tray::TrayEvent;
                        if let Some(tray_handler) = &mut self.tray.1 {
                            (tray_handler)(TrayEvent::Menu(menu_event), renderer_context)
                        }
                    }
                    NativeTrayEventAction::LaunchWindow(data) => {
                        let window_config = data
                            .0
                            .downcast::<WindowConfig>()
                            .expect("Expected WindowConfig");
                        let app_window = AppWindow::new(
                            *window_config,
                            active_event_loop,
                            &self.proxy,
                            &mut self.plugins,
                            &mut self.font_collection,
                            &self.font_manager,
                            &self.fallback_fonts,
                            self.gpu_resource_cache_limit,
                            &mut self.graphics_context,
                        );

                        self.proxy
                            .send_event(NativeEvent::Window(NativeWindowEvent {
                                window_id: app_window.window.id(),
                                action: NativeWindowEventAction::PollRunner,
                            }))
                            .ok();

                        self.windows.insert(app_window.window.id(), app_window);
                    }
                }
            }
            NativeEvent::Generic(NativeGenericEvent::User(GlobalUserEvent::LoadFont {
                font_name,
                font_data,
            })) => {
                let Some(typeface) = FontMgr::custom_empty()
                    .unwrap_or_default()
                    .new_from_data(SkData::new_copy(&font_data), None)
                else {
                    tracing::error!("Failed to load font {font_name}.");
                    return;
                };

                register_font_typeface(&mut self.font_provider, font_name.as_ref(), typeface);
                self.font_collection.clear_caches();

                for app in self.windows.values_mut() {
                    app.process_layout_on_next_render = true;
                    app.tree.layout.reset();
                    app.tree.text_cache.reset();
                    app.window.request_redraw();
                }
            }
            NativeEvent::Generic(NativeGenericEvent::User(event)) => match event {
                GlobalUserEvent::OpenUrl(url) => {
                    if let Err(error) = open::that(&url) {
                        tracing::error!(%error, %url, "Failed to open URL");
                    }
                }
                GlobalUserEvent::Exit => active_event_loop.exit(),
                GlobalUserEvent::LoadFont { .. } => unreachable!(),
                GlobalUserEvent::Erased(data) => {
                    let action = data
                        .0
                        .downcast::<NativePlatformErasedEventAction>()
                        .expect("Expected NativePlatformErasedEventAction");
                    match *action {
                        NativePlatformErasedEventAction::LaunchWindow { mut window_config, ack } => {
                            resolve_parent(&self.windows, &mut window_config);
                            let is_popup = window_config.is_popup();
                            let created = if is_popup {
                                // A popup the compositor refuses must not take the app with it:
                                // the asker is told nothing came of it.
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    AppWindow::new(
                                        *window_config,
                                        active_event_loop,
                                        &self.proxy,
                                        &mut self.plugins,
                                        &mut self.font_collection,
                                        &self.font_manager,
                                        &self.fallback_fonts,
                                        self.gpu_resource_cache_limit,
                                        &mut self.graphics_context,
                                    )
                                }))
                                .ok()
                            } else {
                                Some(AppWindow::new(
                                    *window_config,
                                    active_event_loop,
                                    &self.proxy,
                                    &mut self.plugins,
                                    &mut self.font_collection,
                                    &self.font_manager,
                                    &self.fallback_fonts,
                                    self.gpu_resource_cache_limit,
                                    &mut self.graphics_context,
                                ))
                            };
                            if let Some(app_window) = created {
                            let window_id = app_window.window.id();
                            let _ = self
                                .proxy
                                .send_event(NativeEvent::Window(NativeWindowEvent {
                                    window_id,
                                    action: NativeWindowEventAction::PollRunner,
                                }));
                            self.windows.insert(window_id, app_window);
                            let _ = ack.send(window_id);
                            }
                        }
                        NativePlatformErasedEventAction::CloseWindow(window_id) => {
                            Platform::get().unregister_window(window_id);
                            crate::popup::forget(u64::from(window_id));
                            if let Some(app) = self.windows.remove(&window_id) {
                                self.plugins.send(
                                    PluginEvent::WindowClosed {
                                        window: &app.window,
                                        tree: &app.tree,
                                    },
                                    PluginHandle::new(&self.proxy),
                                );
                            }
                            #[cfg(feature = "tray")]
                            let has_tray = self.tray.1.is_some();
                            #[cfg(not(feature = "tray"))]
                            let has_tray = false;
                            if self.windows.is_empty() && !has_tray && self.exit_on_close {
                                active_event_loop.exit();
                            }
                        }
                        NativePlatformErasedEventAction::RendererCallback(callback) => {
                            let mut renderer_context = RendererContext {
                                fallback_fonts: &mut self.fallback_fonts,
                                active_event_loop,
                                windows: &mut self.windows,
                                proxy: &mut self.proxy,
                                plugins: &mut self.plugins,
                                font_manager: &mut self.font_manager,
                                font_collection: &mut self.font_collection,
                                gpu_resource_cache_limit: self.gpu_resource_cache_limit,
                                graphics_context: &mut self.graphics_context,
                                global_contexts: &self.global_contexts,
                            };
                            callback(&mut renderer_context);
                        }
                    }
                }
            },
            NativeEvent::Window(NativeWindowEvent { action, window_id }) => {
                if let Some(app) = &mut self.windows.get_mut(&window_id) {
                    match action {
                        NativeWindowEventAction::PollRunner => {
                            let mut cx = std::task::Context::from_waker(&app.waker);

                            #[cfg(feature = "hotreload")]
                            let hotreload_triggered = app
                                .hot_reload_pending
                                .swap(false, std::sync::atomic::Ordering::AcqRel);

                            #[cfg(feature = "hotreload")]
                            if hotreload_triggered {
                                app.runner.reload();
                            }

                            {
                                let mut observer = self.plugins.tasks_poll_observer(
                                    &app.window,
                                    PluginHandle::new(&self.proxy),
                                );
                                let fut = std::pin::pin!(async {
                                    select! {
                                        events_chunk = app.events_receiver.next() => {
                                            match events_chunk {
                                                Some(EventsChunk::Processed(processed_events)) => {
                                                    let events_executor_adapter = EventsExecutorAdapter {
                                                        runner: &mut app.runner,
                                                    };
                                                    events_executor_adapter.run(&mut app.nodes_state, processed_events);
                                                }
                                                Some(EventsChunk::Batch(events)) => {
                                                    for event in events {
                                                        app.runner.handle_event(event.node_id, event.name, event.data, event.bubbles);
                                                    }
                                                }
                                                _ => {}
                                            }
                                        },
                                        _ = app.runner.handle_events_with(&mut observer).fuse() => {},
                                    }
                                });

                                match fut.poll(&mut cx) {
                                    std::task::Poll::Ready(_) => {
                                        self.proxy
                                            .send_event(NativeEvent::Window(NativeWindowEvent {
                                                window_id: app.window.id(),
                                                action: NativeWindowEventAction::PollRunner,
                                            }))
                                            .ok();
                                    }
                                    std::task::Poll::Pending => {}
                                }
                            }

                            app.runner.handle_events_immediately_with(
                                &mut self.plugins.tasks_poll_observer(
                                    &app.window,
                                    PluginHandle::new(&self.proxy),
                                ),
                            );
                            self.plugins.send(
                                PluginEvent::StartedUpdatingTree {
                                    window: &app.window,
                                    tree: &app.tree,
                                },
                                PluginHandle::new(&self.proxy),
                            );
                            let mutations = app.runner.sync_and_update();
                            let scale_factor = app.effective_scale_factor() as f32;
                            let result = app
                                .runner
                                .run_in(|| app.tree.apply_mutations(mutations, scale_factor));
                            app.update_cursor_icon();
                            if result.needs_render {
                                app.process_layout_on_next_render = true;
                                app.window.request_redraw();
                            }
                            #[cfg(feature = "hotreload")]
                            if hotreload_triggered {
                                // Hot-patches can change closure bodies and custom `ElementExt` impls
                                // that `PartialEq` can't observe, so force a layout + redraw.
                                app.process_layout_on_next_render = true;
                                app.window.request_redraw();
                            }
                            if result.needs_accessibility {
                                app.accessibility_tasks_for_next_render |=
                                    AccessibilityTask::ProcessUpdate { mode: None };
                                app.window.request_redraw();
                            }
                            if let Some(strategy) = result.auto_focus {
                                self.proxy
                                    .send_event(NativeEvent::Window(NativeWindowEvent {
                                        window_id: app.window.id(),
                                        action: NativeWindowEventAction::User(
                                            UserEvent::FocusAccessibilityNode(strategy),
                                        ),
                                    }))
                                    .ok();
                            }
                            self.plugins.send(
                                PluginEvent::FinishedUpdatingTree {
                                    window: &app.window,
                                    tree: &app.tree,
                                },
                                PluginHandle::new(&self.proxy),
                            );
                            #[cfg(debug_assertions)]
                            {
                                tracing::info!("Updated app tree.");
                                tracing::info!("{:#?}", app.tree);
                                tracing::info!("{:#?}", app.runner);
                            }
                        }
                        #[cfg(feature = "accessibility")]
                        NativeWindowEventAction::Accessibility(
                            accesskit_winit::WindowEvent::AccessibilityDeactivated,
                        ) => {
                            app.screen_reader.set(false);
                        }
                        #[cfg(feature = "accessibility")]
                        NativeWindowEventAction::Accessibility(
                            accesskit_winit::WindowEvent::ActionRequested(request),
                        ) => {
                            if app.accessibility.handle_action(
                                request,
                                &mut app.tree,
                                &app.events_sender,
                            ) {
                                app.accessibility_tasks_for_next_render |=
                                    AccessibilityTask::ProcessUpdate { mode: None };
                                app.window.request_redraw();
                            }
                        }
                        #[cfg(feature = "accessibility")]
                        NativeWindowEventAction::Accessibility(
                            accesskit_winit::WindowEvent::InitialTreeRequested,
                        ) => {
                            app.accessibility_tasks_for_next_render = AccessibilityTask::Init;
                            app.window.request_redraw();
                        }
                        // Bingux inspector: a plugin asks for a layout pass, for example
                        // after it edits an element's layout override. Freya runs layout
                        // only when this flag is set, so the request must set it.
                        NativeWindowEventAction::RequestLayout => {
                            app.process_layout_on_next_render = true;
                            app.window.request_redraw();
                        }
                        NativeWindowEventAction::User(user_event) => match user_event {
                            UserEvent::RequestRedraw => {
                                app.window.request_redraw();
                            }
                            UserEvent::FocusAccessibilityNode(strategy) => {
                                let task = match strategy {
                                    AccessibilityFocusStrategy::Backward(_)
                                    | AccessibilityFocusStrategy::Forward(_) => {
                                        AccessibilityTask::ProcessUpdate {
                                            mode: Some(NavigationMode::Keyboard),
                                        }
                                    }
                                    _ => AccessibilityTask::ProcessUpdate { mode: None },
                                };
                                if let AccessibilityFocusStrategy::Node(id) = &strategy {
                                    app.platform.focused_accessibility_id.set_if_modified(*id);
                                }
                                app.tree.accessibility_diff.request_focus(strategy);
                                app.accessibility_tasks_for_next_render |= task;
                                app.window.request_redraw();
                            }
                            UserEvent::SetCustomScaleFactor(custom_scale_factor) => {
                                app.set_custom_scale_factor(custom_scale_factor);
                            }
                        },
                        NativeWindowEventAction::PlatformEvent(platform_event) => {
                            app.process_platform_events(
                                vec![platform_event],
                                &mut self.plugins,
                                PluginHandle::new(&self.proxy),
                            );
                        }
                    }
                }
            }
        }
        });
        if outcome.is_none()
            && let Some(window_id) = polled
            && let Some(app) = self.windows.get_mut(&window_id)
        {
            app.runner.mark_all_dirty();
            app.process_layout_on_next_render = true;
            app.window.request_redraw();
            // Poll again at once, but not faster than four times a second: a
            // runner that fails on every poll must not spin the event loop.
            thread_local! {
                static LAST_REPOLL: std::cell::Cell<Option<std::time::Instant>> =
                    const { std::cell::Cell::new(None) };
            }
            let now = std::time::Instant::now();
            let due = LAST_REPOLL.with(|last| {
                let due = last
                    .get()
                    .is_none_or(|at| now.duration_since(at) >= std::time::Duration::from_millis(250));
                if due {
                    last.set(Some(now));
                }
                due
            });
            if due {
                self.proxy
                    .send_event(NativeEvent::Window(NativeWindowEvent {
                        window_id,
                        action: NativeWindowEventAction::PollRunner,
                    }))
                    .ok();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        let mut needs_recovery = false;
        // Bingux patch: see `user_event`. A failed frame or input event is
        // reported and the window is laid out and drawn again on the next event.
        let was_frame = matches!(event, WindowEvent::RedrawRequested);
        if self.swallow_focus(window_id, &event) {
            return;
        }
        // A popup never owns the keyboard: the keys the compositor gives it belong to the window
        // it grew from, as they do when the compositor keeps the keyboard on the parent.
        let window_id = self.input_target(window_id, &event);
        let outcome = freya_core::guard::framework("window event", || {
        if let Some(app) = &mut self.windows.get_mut(&window_id) {
            #[cfg(feature = "accessibility")]
            app.accessibility_adapter.process_event(&app.window, &event);
            match event {
                WindowEvent::ThemeChanged(theme) => {
                    app.platform.preferred_theme.set(match theme {
                        Theme::Light => PreferredTheme::Light,
                        Theme::Dark => PreferredTheme::Dark,
                    });
                }
                WindowEvent::ScaleFactorChanged { .. } => {
                    app.scale_factor_changed();
                }
                WindowEvent::CloseRequested => {
                    let mut on_close_hook = self
                        .windows
                        .get_mut(&window_id)
                        .and_then(|app| app.on_close.take());

                    let decision = if let Some(ref mut on_close) = on_close_hook {
                        let renderer_context = RendererContext {
                            fallback_fonts: &mut self.fallback_fonts,
                            active_event_loop: event_loop,
                            windows: &mut self.windows,
                            global_contexts: &self.global_contexts,
                            proxy: &mut self.proxy,
                            plugins: &mut self.plugins,
                            font_manager: &mut self.font_manager,
                            font_collection: &mut self.font_collection,
                            gpu_resource_cache_limit: self.gpu_resource_cache_limit,
                            graphics_context: &mut self.graphics_context,
                        };
                        on_close(renderer_context, window_id)
                    } else {
                        CloseDecision::Close
                    };

                    if matches!(decision, CloseDecision::KeepOpen)
                        && let Some(app) = self.windows.get_mut(&window_id)
                    {
                        app.on_close = on_close_hook;
                    }

                    if matches!(decision, CloseDecision::Close) {
                        Platform::get().unregister_window(window_id);
                        if let Some(app) = self.windows.remove(&window_id) {
                            self.plugins.send(
                                PluginEvent::WindowClosed {
                                    window: &app.window,
                                    tree: &app.tree,
                                },
                                PluginHandle::new(&self.proxy),
                            );
                        }
                        let has_windows = !self.windows.is_empty();

                        let has_tray = {
                            #[cfg(feature = "tray")]
                            {
                                self.tray.1.is_some()
                            }
                            #[cfg(not(feature = "tray"))]
                            {
                                false
                            }
                        };

                        // Only exit when there is no windows and no tray
                        if !has_windows && !has_tray && self.exit_on_close {
                            event_loop.exit();
                        }
                    }
                }
                WindowEvent::ModifiersChanged(modifiers) => {
                    app.modifiers_state = modifiers.state();
                    freya_core::bingux_input::set_live_modifiers(winit_mappings::map_winit_modifiers(app.modifiers_state));
                }
                WindowEvent::Moved(position) => {
                    // A popup's `Moved` is where the compositor put it (see winit's `with_popup`).
                    if app.popup_parent.is_some() {
                        let scale = app.window.scale_factor().max(0.01);
                        crate::popup::place(
                            u64::from(window_id),
                            ((position.x as f64 / scale) as f32, (position.y as f64 / scale) as f32),
                        );
                    }
                }
                WindowEvent::Focused(is_focused) => {
                    app.platform.is_app_focused.set_if_modified(is_focused);

                    // Window switches (e.g. Alt+Tab) swallow key releases, so release held keys on focus loss.
                    if !is_focused && !app.pressed_keys.is_empty() {
                        let modifiers = winit_mappings::map_winit_modifiers(app.modifiers_state);
                        let platform_events: Vec<_> = app
                            .pressed_keys
                            .drain(..)
                            .map(|(key, code)| PlatformEvent::Keyboard {
                                name: KeyboardEventName::KeyUp,
                                key,
                                code,
                                modifiers,
                            })
                            .collect();
                        app.process_platform_events(
                            platform_events,
                            &mut self.plugins,
                            PluginHandle::new(&self.proxy),
                        );
                    }
                }
                WindowEvent::RedrawRequested => {
                    let scale_factor = app.effective_scale_factor();
                    // Winit applies a size the app requested at once and sends no `Resized`
                    // when the compositor's configure matches it, so the surface and layout that
                    // no longer fit the window are redone here instead of waiting for an event.
                    let inner = app.window.inner_size();
                    let laid_out = *app.platform.root_size.peek();
                    if (inner.width as f32, inner.height as f32) != (laid_out.width, laid_out.height)
                    {
                        if let Err(error) = app.driver.resize(inner) {
                            tracing::warn!(
                                "Graphics driver lost while resizing ({error:?}), rebuilding on the same window"
                            );
                            needs_recovery = true;
                        }
                        app.tree.layout.clear_dirty();
                        app.tree.layout.invalidate(NodeId::ROOT);
                        app.process_layout_on_next_render = true;
                    }
                    hotpath::measure_block!("RedrawRequested", {
                        if app.process_layout_on_next_render {
                            self.plugins.send(
                                PluginEvent::StartedMeasuringLayout {
                                    window: &app.window,
                                    tree: &app.tree,
                                },
                                PluginHandle::new(&self.proxy),
                            );
                            self.plugins.send(
                                PluginEvent::BeforeMeasuringLayout {
                                    window: &app.window,
                                    tree: &mut app.tree,
                                },
                                PluginHandle::new(&self.proxy),
                            );
                            let size: Size2D = (
                                app.window.inner_size().width as f32,
                                app.window.inner_size().height as f32,
                            )
                                .into();

                            let layout_started = freya_core::bingux_frame::enabled().then(std::time::Instant::now);
                            app.tree.measure_layout(
                                size,
                                &mut self.font_collection,
                                &self.font_manager,
                                &app.events_sender,
                                &mut app.nodes_state,
                                scale_factor,
                                &self.fallback_fonts,
                            );
                            if let Some(started) = layout_started {
                                freya_core::bingux_frame::record(freya_core::bingux_frame::Stage::Layout, started.elapsed());
                            }
                            app.platform.root_size.set_if_modified(size);
                            app.process_layout_on_next_render = false;
                            self.plugins.send(
                                PluginEvent::FinishedMeasuringLayout {
                                    window: &app.window,
                                    tree: &app.tree,
                                },
                                PluginHandle::new(&self.proxy),
                            );

                            if std::mem::take(&mut app.send_mouse_move_on_next_layout)
                                && app.cursor_in_window
                            {
                                app.process_platform_events(
                                    vec![PlatformEvent::Mouse {
                                        name: MouseEventName::MouseMove,
                                        cursor: app.position,
                                        button: None,
                                    }],
                                    &mut self.plugins,
                                    PluginHandle::new(&self.proxy),
                                );
                            }
                        }

                        let resource_cache = app.driver.resource_cache_usage();
                        let present_started = freya_core::bingux_frame::enabled().then(std::time::Instant::now);
                        let present_result = app.driver.present(
                            app.window.inner_size().cast(),
                            &app.window,
                            |surface| {
                                self.plugins.send(
                                    PluginEvent::BeforeRender {
                                        window: &app.window,
                                        canvas: surface.canvas(),
                                        font_collection: &self.font_collection,
                                        tree: &app.tree,
                                    },
                                    PluginHandle::new(&self.proxy),
                                );

                                let render_pipeline = RenderPipeline {
                                    font_collection: &mut self.font_collection,
                                    font_manager: &self.font_manager,
                                    tree: &app.tree,
                                    canvas: surface.canvas(),
                                    scale_factor,
                                    background: app.background,
                                };

                                let render_started = freya_core::bingux_frame::enabled().then(std::time::Instant::now);
                                render_pipeline.render();
                                if let Some(started) = render_started {
                                    freya_core::bingux_frame::record(freya_core::bingux_frame::Stage::Render, started.elapsed());
                                }

                                let cached_assets = app.runner.with_root_context(|| {
                                    AssetCacher::try_get()
                                        .map(|asset_cacher| asset_cacher.cached_size())
                                        .unwrap_or_default()
                                });
                                let metrics = Metrics::new(
                                    &app.runner,
                                    &app.tree,
                                    cached_assets,
                                    resource_cache,
                                );

                                self.plugins.send(
                                    PluginEvent::AfterRender {
                                        window: &app.window,
                                        canvas: surface.canvas(),
                                        font_collection: &self.font_collection,
                                        tree: &app.tree,
                                        animation_clock: &app.animation_clock,
                                        metrics,
                                    },
                                    PluginHandle::new(&self.proxy),
                                );

                                for render_callback in app.render_callbacks.drain(..) {
                                    render_callback(&mut *surface);
                                }

                                self.plugins.send(
                                    PluginEvent::BeforePresenting {
                                        window: &app.window,
                                        font_collection: &self.font_collection,
                                        tree: &app.tree,
                                    },
                                    PluginHandle::new(&self.proxy),
                                );
                            },
                        );
                        if let Some(started) = present_started {
                            freya_core::bingux_frame::record(freya_core::bingux_frame::Stage::Present, started.elapsed());
                        }
                        if let Err(error) = present_result {
                            tracing::warn!(
                                "Graphics driver lost ({error:?}), rebuilding on the same window"
                            );
                            needs_recovery = true;
                        }

                        self.plugins.send(
                            PluginEvent::AfterPresenting {
                                window: &app.window,
                                font_collection: &self.font_collection,
                                tree: &app.tree,
                            },
                            PluginHandle::new(&self.proxy),
                        );

                        self.plugins.send(
                            PluginEvent::BeforeAccessibility {
                                window: &app.window,
                                font_collection: &self.font_collection,
                                tree: &app.tree,
                            },
                            PluginHandle::new(&self.proxy),
                        );

                        match app.accessibility_tasks_for_next_render.take() {
                            AccessibilityTask::ProcessUpdate { mode } => {
                                app.process_accessibility_update(mode);
                            }
                            #[cfg(feature = "accessibility")]
                            AccessibilityTask::Init => {
                                let title = app.window.title();
                                let update = app.accessibility.init(&mut app.tree, &title);
                                app.platform
                                    .focused_accessibility_id
                                    .set_if_modified(update.focus);
                                let node_id = app.accessibility.focused_node_id().unwrap();
                                let layout_node = app.tree.layout.get(&node_id).unwrap();
                                let focused_node = AccessibilityTree::create_node(
                                    node_id,
                                    layout_node,
                                    &app.tree,
                                    &title,
                                );
                                app.window.set_ime_allowed(is_ime_role(focused_node.role()));
                                app.platform
                                    .focused_accessibility_node
                                    .set_if_modified(focused_node);

                                let area = app
                                    .ime_cursor_override
                                    .unwrap_or_else(|| layout_node.visible_area());
                                app.window.set_ime_cursor_area(
                                    LogicalPosition::new(area.min_x(), area.min_y()),
                                    LogicalSize::new(area.width(), area.height()),
                                );

                                #[cfg(feature = "accessibility")]
                                {
                                    app.screen_reader.set(true);
                                    app.accessibility_adapter.update_if_active(|| update);
                                }
                            }
                            AccessibilityTask::None => {}
                        }

                        self.plugins.send(
                            PluginEvent::AfterAccessibility {
                                window: &app.window,
                                font_collection: &self.font_collection,
                                tree: &app.tree,
                            },
                            PluginHandle::new(&self.proxy),
                        );

                        app.ticker_sender.notify();

                        self.plugins.send(
                            PluginEvent::AfterRedraw {
                                window: &app.window,
                                font_collection: &self.font_collection,
                                tree: &app.tree,
                            },
                            PluginHandle::new(&self.proxy),
                        );
                    });
                }
                WindowEvent::Resized(size) => {
                    if let Err(error) = app.driver.resize(size) {
                        tracing::warn!(
                            "Graphics driver lost while resizing ({error:?}), rebuilding on the same window"
                        );
                        needs_recovery = true;
                    }

                    app.window.request_redraw();

                    app.process_layout_on_next_render = true;
                    app.tree.layout.clear_dirty();
                    app.tree.layout.invalidate(NodeId::ROOT);
                }

                WindowEvent::MouseInput { state, button, .. } => {
                    let mut consumed = false;
                    self.plugins.send(
                        PluginEvent::PointerInput {
                            window: &app.window,
                            position: (app.position.x as f64, app.position.y as f64),
                            pressed: Some(state == ElementState::Pressed),
                            consumed: &mut consumed,
                        },
                        PluginHandle::new(&self.proxy),
                    );
                    app.mouse_state = state;
                    app.platform
                        .navigation_mode
                        .set(NavigationMode::NotKeyboard);

                    let name = if state == ElementState::Pressed {
                        MouseEventName::MouseDown
                    } else {
                        MouseEventName::MouseUp
                    };
                    if !consumed {
                        app.process_platform_events(
                            vec![PlatformEvent::Mouse {
                                name,
                                cursor: (app.position.x, app.position.y).into(),
                                button: Some(map_winit_mouse_button(button)),
                            }],
                            &mut self.plugins,
                            PluginHandle::new(&self.proxy),
                        );
                    }
                }

                WindowEvent::KeyboardInput {
                    event,
                    is_synthetic,
                    ..
                } => {
                    // Ignore synthetic presses (e.g. Tab on alt-tab) but keep synthetic releases so keys don't get stuck.
                    if is_synthetic && event.state == ElementState::Pressed {
                        return;
                    }

                    let name = match event.state {
                        ElementState::Pressed => KeyboardEventName::KeyDown,
                        ElementState::Released => KeyboardEventName::KeyUp,
                    };
                    let key = winit_mappings::map_winit_key(&event.logical_key);
                    let code = winit_mappings::map_winit_physical_key(&event.physical_key);
                    let modifiers = winit_mappings::map_winit_modifiers(app.modifiers_state);

                    app.pressed_keys
                        .retain(|(_, pressed_code)| *pressed_code != code);
                    if event.state.is_pressed() {
                        app.pressed_keys.push((key.clone(), code));
                    }

                    self.plugins.send(
                        PluginEvent::KeyboardInput {
                            window: &app.window,
                            key: key.clone(),
                            code,
                            modifiers,
                            is_pressed: event.state.is_pressed(),
                        },
                        PluginHandle::new(&self.proxy),
                    );

                    app.process_platform_events(
                        vec![PlatformEvent::Keyboard {
                            name,
                            key,
                            code,
                            modifiers,
                        }],
                        &mut self.plugins,
                        PluginHandle::new(&self.proxy),
                    );
                }

                WindowEvent::MouseWheel { delta, phase, .. } => {
                    // Bingux patch: the raw event for the scroll probe and
                    // BINGUX_SCROLL_LOG, before Freya drops any phase but Moved.
                    crate::bingux_scroll::tap(delta, phase, app.window.scale_factor());
                    // Bingux patch: desktop defaults, tunable without a rebuild.
                    // BINGUX_WHEEL_STEP is pixels per wheel notch and
                    // BINGUX_TOUCHPAD_FACTOR scales touchpad movement.
                    let wheel_speed_modifier = crate::bingux_scroll::wheel_step();
                    let touchpad_speed_modifier = crate::bingux_scroll::touchpad_factor();

                    // Bingux patch: every phase of a touchpad gesture is delivered
                    // (upstream drops all but `Moved`), so a page that scrolls on
                    // its own sees the fingers land and lift. A wheel's notches
                    // have no gesture.
                    let wheel_phase = match (delta, phase) {
                        (MouseScrollDelta::LineDelta(..), _) => WheelPhase::None,
                        (_, TouchPhase::Started) => WheelPhase::Began,
                        (_, TouchPhase::Moved) => WheelPhase::Changed,
                        (_, TouchPhase::Ended) => WheelPhase::Ended,
                        (_, TouchPhase::Cancelled) => WheelPhase::Cancelled,
                    };
                    let is_line = matches!(delta, MouseScrollDelta::LineDelta(..));
                    if TouchPhase::Moved == phase || !is_line {
                        let (delta_x, delta_y, source) = match delta {
                            MouseScrollDelta::LineDelta(x, y) => (
                                x as f64 * wheel_speed_modifier,
                                y as f64 * wheel_speed_modifier,
                                WheelSource::Line,
                            ),
                            MouseScrollDelta::PixelDelta(position) => (
                                position.x * touchpad_speed_modifier,
                                position.y * touchpad_speed_modifier,
                                WheelSource::Pixel,
                            ),
                        };

                        let outer = freya_core::events::data::set_current_wheel_phase(wheel_phase);
                        app.process_platform_events(
                            vec![PlatformEvent::Wheel {
                                name: WheelEventName::Wheel,
                                scroll: (delta_x, delta_y).into(),
                                cursor: app.position,
                                source,
                            }],
                            &mut self.plugins,
                            PluginHandle::new(&self.proxy),
                        );
                        freya_core::events::data::set_current_wheel_phase(outer);
                    }
                }

                WindowEvent::CursorLeft { .. } => {
                    if std::mem::replace(&mut app.mouse_state, ElementState::Released)
                        == ElementState::Released
                    {
                        app.cursor_in_window = false;
                        app.process_platform_events(
                            vec![PlatformEvent::PointerExit {
                                cursor: app.position,
                            }],
                            &mut self.plugins,
                            PluginHandle::new(&self.proxy),
                        );
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    let mut consumed = false;
                    self.plugins.send(
                        PluginEvent::PointerInput {
                            window: &app.window,
                            position: (position.x, position.y),
                            pressed: None,
                            consumed: &mut consumed,
                        },
                        PluginHandle::new(&self.proxy),
                    );
                    app.position = CursorPoint::from((position.x, position.y));
                    app.cursor_in_window = true;

                    let mut platform_events = vec![PlatformEvent::Mouse {
                        name: MouseEventName::MouseMove,
                        cursor: app.position,
                        button: None,
                    }];

                    if !app.dropped_file_paths.is_empty() {
                        platform_events.push(PlatformEvent::File {
                            name: FileEventName::FileDrop,
                            file_paths: std::mem::take(&mut app.dropped_file_paths),
                            cursor: app.position,
                        });
                    }

                    app.process_platform_events(
                        platform_events,
                        &mut self.plugins,
                        PluginHandle::new(&self.proxy),
                    );
                }

                WindowEvent::Touch(Touch {
                    location,
                    phase,
                    id,
                    force,
                    ..
                }) => {
                    if phase == TouchPhase::Started {
                        app.platform
                            .navigation_mode
                            .set(NavigationMode::NotKeyboard);
                    }
                    app.position = CursorPoint::from((location.x, location.y));

                    let name = match phase {
                        TouchPhase::Cancelled => TouchEventName::TouchCancel,
                        TouchPhase::Ended => TouchEventName::TouchEnd,
                        TouchPhase::Moved => TouchEventName::TouchMove,
                        TouchPhase::Started => TouchEventName::TouchStart,
                    };

                    app.process_platform_events(
                        vec![PlatformEvent::Touch {
                            name,
                            location: app.position,
                            finger_id: id,
                            phase: map_winit_touch_phase(phase),
                            force: force.map(map_winit_touch_force),
                        }],
                        &mut self.plugins,
                        PluginHandle::new(&self.proxy),
                    );
                }
                WindowEvent::Ime(Ime::Commit(text)) => {
                    app.process_platform_events(
                        vec![PlatformEvent::Keyboard {
                            name: KeyboardEventName::KeyDown,
                            key: keyboard_types::Key::Character(text),
                            code: keyboard_types::Code::Unidentified,
                            modifiers: winit_mappings::map_winit_modifiers(app.modifiers_state),
                        }],
                        &mut self.plugins,
                        PluginHandle::new(&self.proxy),
                    );
                }
                WindowEvent::Ime(Ime::Preedit(text, pos)) => {
                    app.process_platform_events(
                        vec![PlatformEvent::ImePreedit {
                            name: ImeEventName::Preedit,
                            text,
                            cursor: pos,
                        }],
                        &mut self.plugins,
                        PluginHandle::new(&self.proxy),
                    );
                }
                WindowEvent::DroppedFile(file_path) => {
                    app.dropped_file_paths.push(file_path);
                }
                WindowEvent::HoveredFile(file_path) => {
                    app.process_platform_events(
                        vec![PlatformEvent::File {
                            name: FileEventName::FileHover,
                            file_paths: vec![file_path],
                            cursor: app.position,
                        }],
                        &mut self.plugins,
                        PluginHandle::new(&self.proxy),
                    );
                }
                WindowEvent::HoveredFileCancelled => {
                    app.process_platform_events(
                        vec![PlatformEvent::File {
                            name: FileEventName::FileHoverCancelled,
                            file_paths: Vec::new(),
                            cursor: app.position,
                        }],
                        &mut self.plugins,
                        PluginHandle::new(&self.proxy),
                    );
                }
                _ => {}
            }
        }
        });
        if outcome.is_none()
            && let Some(app) = self.windows.get_mut(&window_id)
        {
            app.process_layout_on_next_render = true;
            // A frame that panicked is not asked for again at once: a failure that
            // repeats on every frame would spin. The next event draws it.
            if !was_frame {
                app.window.request_redraw();
            }
        }

        // Rebuild on the same window.
        if needs_recovery && let Some(mut app) = self.windows.remove(&window_id) {
            // Drop the lost driver first to release its GPU surface.
            drop(app.driver);
            // Bingux patch: a window that cannot get its graphics driver back is
            // beyond repair. `guard::unrecoverable` reports it and gives the app
            // its chance to relaunch; if the process is still here, close.
            let Some(driver) = freya_core::guard::unrecoverable("rebuilding the graphics driver", || {
                GraphicsDriver::recover_reusing_window(
                    event_loop,
                    &app.window,
                    self.gpu_resource_cache_limit,
                    app.window_attributes.transparent,
                )
            }) else {
                event_loop.exit();
                return;
            };
            app.driver = driver;
            tracing::info!("Recovered onto the {} driver", app.driver.name());
            self.plugins.send(
                PluginEvent::GraphicsDriverChanged {
                    window: &app.window,
                    graphics_driver: app.driver.name(),
                    gpu_name: app.driver.gpu_name(),
                },
                PluginHandle::new(&self.proxy),
            );
            app.window.request_redraw();
            self.windows.insert(window_id, app);
        }
    }
}

fn subscribe_preferences(proxy: EventLoopProxy<NativeEvent>) {
    let subscription = mundy::Preferences::subscribe(mundy::Interest::AccentColor, move |prefs| {
        let _ = proxy.send_event(NativeEvent::Preferences(prefs));
    });
    std::mem::forget(subscription);
}
