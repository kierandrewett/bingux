//! What the engine says, turned into [`BrowserEvent`]s: the backend's
//! delegate.
//!
//! [`Host`] is the crate's [`Delegate`]. The crate's `Dispatcher` calls one of
//! its methods per event, on the UI thread, when the backend's `poll_events`
//! runs (the engine's wake hook woke the UI's task). The browser keeps all its
//! tabs in one [`Shared`], so the routers answer every session with the host
//! itself (`session`, `view`), and the concerns it answers (`prompts`,
//! `permissions`, `navigation`, `downloads`) are the host too. A concern it
//! does not answer (autofill, extensions, actors) is `None`: its requests get
//! the default of their kind. Every method the browser has no use for keeps
//! its default: an event is dropped, a request gets the default answer of its
//! kind. Events arrive in the order the engine produced them; the queue
//! between this delegate and the UI keeps that order.

use std::path::Path;

use vivarium::delegate::{Cx, Delegate, SessionCx};
use vivarium::diagnostics::ProcessInfo;
use vivarium::display::{FrameAvailable, ZoomChanged};
use vivarium::downloads::{
    Conflict, DownloadDelegate, DownloadEvent, DownloadReply, DownloadRequest,
};
use vivarium::engine::{EngineFailedFlags, EngineFailure};
use vivarium::input::Cursor;
use vivarium::navigation::{
    FindProgress, FindResult, Load, LoadState, Location, NavigationDelegate, NewWindowRequest,
    SessionHistory,
};
use vivarium::operation::{Blob, OpKind, OpResult, Operation};
use vivarium::permissions::{PermissionDelegate, PermissionRequest};
use vivarium::prompts::{
    AuthRequest, ContextMenuRequest, DialogKind as EngineDialog, FilePickerRequest,
    JsDialogRequest, PromptDelegate, SelectRequest,
};
use vivarium::request::{Ask, RequestClosed};
use vivarium::security::{CertErrorRequest, SecurityInfo, SecurityReport};
use vivarium::session::{
    CloseReason, FullscreenReply, FullscreenRequest, ModeFlags, SessionClosed, SessionDelegate,
    SessionId, SessionReady, ViewDelegate,
};

use super::CLEAR_HISTORY_TAG;
use super::requests::{self, Open};
use super::state::{Asked, Shared, lock, tab_of};
use super::{convert, frames};
use crate::web_view::events::{BrowserEvent, EngineEvent, FailureCause, TabEvent};
use crate::web_view::ids::RequestId;
use crate::web_view::page::{HistoryEntry, LoadError};
use crate::web_view::requests::{Request, RequestKind};

/// The backend as the engine's delegate, for one dispatch.
pub(super) struct Host<'a> {
    pub shared: &'a Shared,
    /// Where downloads are saved.
    pub downloads: &'a Path,
    /// The engine said it failed: nothing more will come from it.
    pub failed: bool,
}

/// The load was cut short by the person or by the next navigation
/// (`NS_BINDING_ABORTED`): the page that was there stays, there is no error
/// to show.
const NS_BINDING_ABORTED: u32 = 0x804B_0002;

/// Progress and the end of a load.
pub(super) fn load(load: &Load) -> TabEvent {
    let stopped = load.state == LoadState::Stopped;
    let error =
        (stopped && load.nsresult != 0 && load.nsresult != NS_BINDING_ABORTED).then(|| LoadError {
            code: load.nsresult,
            name: load.error_name.clone(),
        });
    TabEvent::Load {
        started: load.state == LoadState::Started,
        loading: !stopped,
        progress: if stopped {
            1.0
        } else {
            load.progress.min(1000) as f32 / 1000.0
        },
        error,
    }
}

/// Why the engine is gone, as the browser tells the person.
pub(super) fn failure_cause(failure: &EngineFailure) -> FailureCause {
    if failure.is_protocol_violation() {
        FailureCause::ProtocolViolation
    } else if failure.flags.contains(EngineFailedFlags::PROFILE_LOCKED) {
        FailureCause::ProfileLocked
    } else {
        FailureCause::Crashed
    }
}

/// The failure as an event. A new engine on the same profile is offered when
/// the engine says it is safe, and also when it simply died (`kill -9` and a
/// crash set no flag: the engine cannot say anything) or found the profile in
/// use: starting again is harmless, and when it does not work the window says
/// why. It is not offered for a protocol violation unless the engine says so.
pub(super) fn failed_event(failure: &EngineFailure) -> EngineEvent {
    let cause = failure_cause(failure);
    EngineEvent::Failed {
        message: failure.message.clone(),
        code: failure.exit_code,
        cause,
        restartable: failure.flags.contains(EngineFailedFlags::RESTARTABLE)
            || matches!(cause, FailureCause::ProfileLocked | FailureCause::Crashed),
    }
}

impl Host<'_> {
    /// A print came back: the PDF goes into the downloads folder.
    fn print_settled(&self, tag: u64, result: OpResult) {
        let Some((tab, file_name)) = lock(&self.shared.state).prints.remove(&tag) else {
            return;
        };
        let written = Operation::<Blob>::finish_detached(result)
            .map_err(|failure| requests::failure_text(&failure))
            .and_then(|blob| requests::save_unique(self.downloads, &file_name, &blob.data));
        self.shared
            .push(BrowserEvent::tab(tab, TabEvent::Printed(written)));
    }

    fn tab(&self, session: SessionId, event: TabEvent) {
        self.shared.push(BrowserEvent::tab(tab_of(session), event));
    }

    /// A question for the person: its responder waits under a new id, and
    /// the UI is told.
    fn ask(&self, session: SessionId, kind: RequestKind, open: Open) {
        let tab = tab_of(session);
        let id = {
            let mut state = lock(&self.shared.state);
            state.next_request += 1;
            let id = RequestId(state.next_request);
            state.requests.insert(id, Asked { tab, open });
            id
        };
        self.shared.push(BrowserEvent::Request {
            tab,
            request: Request { id, kind },
        });
    }
}

impl Delegate for Host<'_> {
    fn session(&mut self, _: SessionId) -> Option<&mut dyn SessionDelegate> {
        Some(self)
    }

    fn view(&mut self, _: SessionId) -> Option<&mut dyn ViewDelegate> {
        Some(self)
    }

    fn prompts(&mut self) -> Option<&mut dyn PromptDelegate> {
        Some(self)
    }

    fn permissions(&mut self) -> Option<&mut dyn PermissionDelegate> {
        Some(self)
    }

    fn navigation(&mut self) -> Option<&mut dyn NavigationDelegate> {
        Some(self)
    }

    fn downloads(&mut self) -> Option<&mut dyn DownloadDelegate> {
        Some(self)
    }

    fn on_engine_ready(&mut self, _: &Cx) {
        self.shared.push(BrowserEvent::Engine(EngineEvent::Ready));
    }

    /// The engine is gone. Its sessions are closed already (each said so,
    /// with the reason `EngineFailed`, and the browser kept the tabs): let go
    /// of every handle of this engine. A new engine opens the tabs again at
    /// their addresses (ABI 2.0 hands the host no saved session state).
    fn on_engine_failed(&mut self, _: &Cx, failure: EngineFailure) {
        {
            let mut state = lock(&self.shared.state);
            state.live.clear();
            state.windows.clear();
            state.requests.clear();
            state.identities.clear();
        }
        self.failed = true;
        self.shared
            .push(BrowserEvent::Engine(failed_event(&failure)));
    }

    /// The settled result of a search, by the tab it was started with: what
    /// the live counts cannot say (a page with no match).
    fn on_operation_result(&mut self, _: &Cx, result: OpResult) {
        let (kind, tag) = (result.op_kind, result.user_tag);
        match kind {
            OpKind::PrintPdf => return self.print_settled(tag, result),
            OpKind::ClearData if tag == CLEAR_HISTORY_TAG => {
                let outcome = Operation::<()>::finish_detached(result);
                self.shared
                    .push(BrowserEvent::Engine(EngineEvent::HistoryCleared(
                        outcome.map_err(|failure| requests::failure_text(&failure)),
                    )));
                return;
            }
            OpKind::Find => {}
            _ => return,
        }
        let outcome = Operation::<FindResult>::finish_detached(result);
        if let Some((tab, event)) = requests::find_settled(kind, tag, outcome) {
            self.shared.push(BrowserEvent::tab(tab, event));
        }
    }

    fn on_security_report(&mut self, _: &Cx, _: SecurityReport) {
        self.shared
            .push(BrowserEvent::Engine(EngineEvent::SecurityChanged));
    }

    fn on_session_ready(&mut self, cx: &SessionCx, _: SessionReady) {
        self.tab(cx.id, TabEvent::Ready);
    }

    fn on_session_closed(&mut self, cx: &SessionCx, closed: SessionClosed) {
        let tab = tab_of(cx.id);
        match closed.reason {
            // The engine failed: the tab stays, so a new engine can open it again.
            // `EngineFailed` follows and says it for all of them.
            CloseReason::EngineFailed => {}
            // A window nobody took: it never was a tab.
            CloseReason::WindowRejected => {
                lock(&self.shared.state).windows.remove(&tab);
            }
            CloseReason::Requested | CloseReason::ByPage => {
                lock(&self.shared.state).live.remove(&tab);
                self.tab(cx.id, TabEvent::Closed { error: None });
            }
            _ => {
                lock(&self.shared.state).live.remove(&tab);
                let why = if closed.message.is_empty() {
                    format!("{:?}", closed.reason)
                } else {
                    closed.message
                };
                self.tab(cx.id, TabEvent::Closed { error: Some(why) });
            }
        }
    }

    fn on_close_requested(&mut self, cx: &SessionCx) {
        self.tab(cx.id, TabEvent::CloseRequested);
    }

    /// The engine ended a question itself (its deadline, a navigation): the
    /// UI forgets it.
    fn on_request_closed(&mut self, _: &Cx, closed: RequestClosed) {
        let mut state = lock(&self.shared.state);
        let found = state
            .requests
            .iter()
            .find(|(_, asked)| asked.open.id() == closed.request_id)
            .map(|(id, asked)| (*id, asked.tab));
        if let Some((id, tab)) = found {
            state.requests.remove(&id);
            drop(state);
            self.shared
                .push(BrowserEvent::RequestClosed { tab, request: id });
            return;
        }
        // A pop-up the engine gave up on: its session closes by itself.
        state.windows.retain(|_, ask| ask.id != closed.request_id);
    }
}

impl SessionDelegate for Host<'_> {
    fn on_title_changed(&mut self, cx: &SessionCx, title: String) {
        self.tab(cx.id, TabEvent::Title(title));
    }

    fn on_favicon_changed(&mut self, cx: &SessionCx, url: String) {
        self.tab(cx.id, TabEvent::Favicon(url));
    }

    /// The link under the pointer; empty means none.
    fn on_status_text_changed(&mut self, cx: &SessionCx, text: String) {
        self.tab(
            cx.id,
            TabEvent::HoverLink((!text.is_empty()).then_some(text)),
        );
    }

    fn on_fullscreen_changed(&mut self, cx: &SessionCx, entering: bool) {
        self.tab(cx.id, TabEvent::Fullscreen(entering));
    }

    fn on_location_changed(&mut self, cx: &SessionCx, location: Location) {
        self.tab(
            cx.id,
            TabEvent::Location {
                url: location.url,
                can_back: location.can_back,
                can_forward: location.can_forward,
            },
        );
    }

    fn on_history_changed(&mut self, cx: &SessionCx, history: SessionHistory) {
        self.tab(
            cx.id,
            TabEvent::History {
                index: history.index as usize,
                entries: history
                    .entries
                    .into_iter()
                    .map(|entry| HistoryEntry {
                        url: entry.url,
                        title: entry.title,
                    })
                    .collect(),
            },
        );
    }

    fn on_find_result(&mut self, cx: &SessionCx, find: FindProgress) {
        self.tab(
            cx.id,
            TabEvent::FindResult {
                current: find.current,
                total: find.total,
            },
        );
    }

    fn on_load(&mut self, cx: &SessionCx, state: Load) {
        self.tab(cx.id, load(&state));
    }

    fn on_security_changed(&mut self, cx: &SessionCx, security: SecurityInfo) {
        self.tab(
            cx.id,
            TabEvent::Security(convert::security(security.state, security.flags)),
        );
    }

    /// The content process of the tab is gone.
    fn on_process_gone(&mut self, cx: &SessionCx, process: ProcessInfo) {
        self.tab(cx.id, TabEvent::ProcessGone(convert::gone(process.reason)));
    }
}

impl ViewDelegate for Host<'_> {
    fn on_frame_available(&mut self, cx: &SessionCx, _: FrameAvailable) {
        if let Some(entry) = lock(&self.shared.state).live.get(&tab_of(cx.id)) {
            frames::take(entry);
        }
    }

    fn on_zoom_changed(&mut self, cx: &SessionCx, zoom: ZoomChanged) {
        self.tab(cx.id, TabEvent::Zoom(zoom.zoom));
    }

    fn on_cursor_changed(&mut self, cx: &SessionCx, cursor: Cursor) {
        if let Some(entry) = lock(&self.shared.state).live.get(&tab_of(cx.id)) {
            entry.surface.set_cursor(convert::cursor(cursor.kind));
        }
    }
}

impl NavigationDelegate for Host<'_> {
    /// `window.open`: the engine made a provisional session; the browser takes
    /// it as a tab (`accept_tab`, which adopts it) or not (`close_tab`, which
    /// refuses it). A request with no provisional session is refused here.
    fn on_new_window_request(&mut self, cx: &SessionCx, ask: Ask<NewWindowRequest>) {
        let Some(new) = ask.payload.new_session.map(tab_of) else {
            ask.dismiss();
            return;
        };
        let event = requests::new_tab(
            new,
            requests::origin_text(&ask.origin, &ask.top_origin),
            &ask.payload,
        );
        lock(&self.shared.state).windows.insert(new, ask);
        self.tab(cx.id, event);
    }
}

impl PromptDelegate for Host<'_> {
    fn on_js_dialog_request(&mut self, cx: &SessionCx, ask: Ask<JsDialogRequest>) {
        let prompt = ask.payload.dialog == EngineDialog::Prompt;
        let kind = RequestKind::Dialog(requests::dialog(
            requests::origin_text(&ask.origin, &ask.top_origin),
            &ask.payload,
        ));
        self.ask(
            cx.id,
            kind,
            Open::Dialog {
                prompt,
                reply: ask.into_responder(),
            },
        );
    }

    fn on_auth_request(&mut self, cx: &SessionCx, ask: Ask<AuthRequest>) {
        let kind = RequestKind::Auth(requests::auth(&ask.payload));
        self.ask(cx.id, kind, Open::Auth(ask.into_responder()));
    }

    fn on_cert_error_request(&mut self, cx: &SessionCx, ask: Ask<CertErrorRequest>) {
        let kind = RequestKind::CertError(requests::cert_error(&ask.payload));
        self.ask(cx.id, kind, Open::CertError(ask.into_responder()));
    }

    fn on_select_request(&mut self, cx: &SessionCx, ask: Ask<SelectRequest>) {
        let kind = RequestKind::Select(requests::select(&ask.payload));
        self.ask(cx.id, kind, Open::Select(ask.into_responder()));
    }

    fn on_file_picker_request(&mut self, cx: &SessionCx, ask: Ask<FilePickerRequest>) {
        let kind = RequestKind::FilePicker(requests::picker(&ask.payload));
        self.ask(cx.id, kind, Open::FilePicker(ask.into_responder()));
    }

    fn on_context_menu_request(&mut self, cx: &SessionCx, ask: Ask<ContextMenuRequest>) {
        let kind = RequestKind::ContextMenu(requests::context_target(&ask.payload));
        self.ask(cx.id, kind, Open::ContextMenu(ask.into_responder()));
    }
}

impl PermissionDelegate for Host<'_> {
    fn on_permission_request(&mut self, cx: &SessionCx, ask: Ask<PermissionRequest>) {
        let kind = RequestKind::Permission(crate::web_view::requests::PermissionRequest {
            origin: requests::origin_text(&ask.origin, &ask.top_origin),
            kinds: ask
                .payload
                .items
                .iter()
                .map(requests::permission_kind)
                .collect(),
        });
        self.ask(cx.id, kind, Open::Permission(ask.into_responder()));
    }

    /// A page asks to fill the screen. A tab the person is looking at may
    /// (the window then follows `on_fullscreen_changed`); a hidden tab may
    /// not, and neither does a page that asks while no tab is shown. Leaving
    /// is always granted.
    fn on_fullscreen_request(&mut self, cx: &SessionCx, ask: Ask<FullscreenRequest>) {
        let visible = lock(&self.shared.state)
            .live
            .get(&tab_of(cx.id))
            .is_some_and(|entry| entry.visible);
        let allowed = !ask.payload.flags.contains(ModeFlags::ENTER) || visible;
        let answer = if allowed {
            FullscreenReply::Granted
        } else {
            FullscreenReply::Refused
        };
        // An engine that ended the question first needs no answer.
        let _ = ask.answer(answer);
    }
}

impl DownloadDelegate for Host<'_> {
    /// A download belongs to a contextual identity, not to a page: the
    /// engine's event names no session.
    fn on_download(&mut self, cx: &Cx, download: DownloadEvent) {
        let owner = {
            let state = lock(&self.shared.state);
            requests::download_owner(download.flags, cx.contextual_identity(), |id| {
                state
                    .identities
                    .iter()
                    .find(|(_, made)| made.id() == id)
                    .map(|(&(container, private), _)| (container, private))
            })
        };
        if let Some(info) = requests::download_info(&download, owner) {
            self.shared.push(BrowserEvent::Download(info));
        }
    }

    /// The browser saves what it is offered, under a name that does not
    /// overwrite another file, in the download folder.
    fn on_download_request(&mut self, _: &SessionCx, ask: Ask<DownloadRequest>) {
        let target = requests::download_target(self.downloads, &ask.payload.suggested_name);
        let _ = ask.answer(DownloadReply::Save {
            path: target.to_string_lossy().into_owned(),
            conflict: Conflict::Unique,
        });
    }
}

#[cfg(test)]
mod tests;
