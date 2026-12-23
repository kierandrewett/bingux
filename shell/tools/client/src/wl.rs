//! The Wayland side of the worker: the globals it uses, and capture sessions of an output or a window over
//! `ext-image-copy-capture-v1` (`design/surfaces/capture.md`, "Protocols").
//!
//! One connection, one queue. A [`Capture`] is a session with its own shared-memory buffer; a frame is asked for with
//! [`Capture::request`], waited for with [`Client::pump`] and [`Client::take_result`], and read with [`Capture::read`].
//! The buffer is a file the compositor writes through the pool and the worker reads with `pread`, so no memory is mapped.

use std::fs::{File, OpenOptions};
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::{
    self, ExtForeignToplevelHandleV1,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::{
    self, ExtForeignToplevelListV1,
};
use wayland_protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::{
    self, ExtImageCopyCaptureFrameV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::{
    ExtImageCopyCaptureManagerV1, Options,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_session_v1::{
    self, ExtImageCopyCaptureSessionV1,
};

use crate::pixels::Frame;
use crate::wire;

/// How long the compositor may take to describe a session or to answer for a frame.
const ANSWER: Duration = Duration::from_secs(10);

/// What is captured.
#[derive(Clone, Copy, Debug)]
pub enum Source<'a> {
    /// The output with this name.
    Output(&'a str),
    /// The window with this identifier on the toplevel list.
    Window(&'a str),
}

/// What the compositor has said, written by the dispatch functions below.
#[derive(Default)]
struct State {
    outputs: Vec<(WlOutput, String)>,
    toplevels: Vec<(ExtForeignToplevelHandleV1, String)>,
    width: u32,
    height: u32,
    formats: Vec<u32>,
    done: bool,
    stopped: bool,
    frame: Option<Result<(), u32>>,
    transform: u32,
}

/// The connection and the globals.
pub struct Client {
    conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    shm: WlShm,
    manager: ExtImageCopyCaptureManagerV1,
    outputs: ExtOutputImageCaptureSourceManagerV1,
    toplevel_sources: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    _toplevel_list: Option<ExtForeignToplevelListV1>,
}

fn missing(interface: &str) -> String {
    format!("The compositor does not offer {interface}, so it cannot capture the screen")
}

impl Client {
    /// Connects to the session's compositor and binds what a capture needs.
    pub fn connect() -> Result<Self, String> {
        let conn = Connection::connect_to_env()
            .map_err(|error| format!("Could not connect to the compositor: {error}"))?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)
            .map_err(|error| format!("Could not read the compositor's globals: {error}"))?;
        let qh = queue.handle();
        let mut state = State::default();
        let shm = globals
            .bind::<WlShm, _, _>(&qh, 1..=1, ())
            .map_err(|_| missing("wl_shm"))?;
        let manager = globals
            .bind::<ExtImageCopyCaptureManagerV1, _, _>(&qh, 1..=1, ())
            .map_err(|_| missing("ext_image_copy_capture_manager_v1"))?;
        let outputs = globals
            .bind::<ExtOutputImageCaptureSourceManagerV1, _, _>(&qh, 1..=1, ())
            .map_err(|_| missing("ext_output_image_capture_source_manager_v1"))?;
        let toplevel_sources = globals
            .bind::<ExtForeignToplevelImageCaptureSourceManagerV1, _, _>(&qh, 1..=1, ())
            .ok();
        let toplevel_list = if toplevel_sources.is_some() {
            globals
                .bind::<ExtForeignToplevelListV1, _, _>(&qh, 1..=1, ())
                .ok()
        } else {
            None
        };
        let output_globals: Vec<(u32, u32)> = globals.contents().with_list(|list| {
            list.iter()
                .filter(|global| global.interface == "wl_output")
                .map(|global| (global.name, global.version))
                .collect()
        });
        for (name, version) in output_globals {
            let output = globals
                .registry()
                .bind::<WlOutput, _, _>(name, version.min(4), &qh, ());
            state.outputs.push((output, String::new()));
        }
        queue
            .roundtrip(&mut state)
            .map_err(|error| format!("The compositor did not answer: {error}"))?;
        Ok(Self {
            conn,
            queue,
            qh,
            state,
            shm,
            manager,
            outputs,
            toplevel_sources,
            _toplevel_list: toplevel_list,
        })
    }

    /// Whether windows can be captured.
    pub fn can_capture_windows(&self) -> bool {
        self.toplevel_sources.is_some()
    }

    /// Dispatches what has arrived and waits up to `timeout` for more.
    pub fn pump(&mut self, timeout: Duration) -> Result<(), String> {
        wire::pump(&self.conn, &mut self.queue, &mut self.state, timeout)
    }

    fn wait_until(
        &mut self,
        what: &str,
        mut done: impl FnMut(&State) -> bool,
    ) -> Result<(), String> {
        let started = Instant::now();
        while !done(&self.state) {
            if started.elapsed() > ANSWER {
                return Err(format!("The compositor did not {what} in time"));
            }
            self.pump(Duration::from_millis(100))?;
        }
        Ok(())
    }

    /// Opens a capture session of `source`, with the pointer drawn in the picture when `cursor` says so.
    pub fn open(&mut self, source: Source<'_>, cursor: bool) -> Result<Capture, String> {
        let source = self.source(source)?;
        let options = if cursor {
            Options::PaintCursors
        } else {
            Options::empty()
        };
        self.state.done = false;
        self.state.stopped = false;
        self.state.formats.clear();
        let session = self.manager.create_session(&source, options, &self.qh, ());
        source.destroy();
        self.wait_until("describe the capture", |state| state.done || state.stopped)?;
        if self.state.stopped {
            session.destroy();
            return Err(
                "The compositor refused the capture (the session may be locked)".to_owned(),
            );
        }
        let format = self.choose_format()?;
        let (file, pool, buffer) = self.buffer(self.state.width, self.state.height, format)?;
        Ok(Capture {
            session,
            width: self.state.width,
            height: self.state.height,
            format,
            file,
            pool,
            buffer,
            frame: None,
        })
    }

    fn source(&mut self, source: Source<'_>) -> Result<ExtImageCaptureSourceV1, String> {
        match source {
            Source::Output(name) => {
                let output = self
                    .state
                    .outputs
                    .iter()
                    .find(|(_, known)| known == name)
                    .map(|(output, _)| output.clone())
                    .ok_or_else(|| format!("The output {name:?} is gone"))?;
                Ok(self.outputs.create_source(&output, &self.qh, ()))
            }
            Source::Window(identifier) => {
                let manager = self.toplevel_sources.clone().ok_or_else(|| {
                    missing("ext_foreign_toplevel_image_capture_source_manager_v1")
                })?;
                self.queue
                    .roundtrip(&mut self.state)
                    .map_err(|error| format!("The compositor did not answer: {error}"))?;
                let handle = self
                    .state
                    .toplevels
                    .iter()
                    .find(|(_, known)| known.as_str() == identifier)
                    .map(|(handle, _)| handle.clone())
                    .ok_or_else(|| "The selected window is no longer available".to_owned())?;
                Ok(manager.create_source(&handle, &self.qh, ()))
            }
        }
    }

    fn choose_format(&self) -> Result<wl_shm::Format, String> {
        let offered = |format: wl_shm::Format| self.state.formats.contains(&u32::from(format));
        [wl_shm::Format::Xrgb8888, wl_shm::Format::Argb8888]
            .into_iter()
            .find(|format| offered(*format))
            .ok_or_else(|| {
                "The compositor offers no shared-memory format the worker reads".to_owned()
            })
    }

    fn buffer(
        &mut self,
        width: u32,
        height: u32,
        format: wl_shm::Format,
    ) -> Result<(File, WlShmPool, WlBuffer), String> {
        let size = u64::from(width) * u64::from(height) * 4;
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        let path = dir.join(format!("bingux-capture-{}.shm", std::process::id()));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .map_err(|error| format!("Could not make the capture buffer: {error}"))?;
        // The pool holds the file open for the compositor; the name is not needed again.
        let _ = std::fs::remove_file(&path);
        file.set_len(size)
            .map_err(|error| format!("Could not size the capture buffer: {error}"))?;
        let pool = self.shm.create_pool(
            file.as_fd(),
            i32::try_from(size).map_err(|_| "The output is too large to capture".to_owned())?,
            &self.qh,
            (),
        );
        let to = |value: u32| {
            i32::try_from(value).map_err(|_| "The output is too large to capture".to_owned())
        };
        let buffer = pool.create_buffer(
            0,
            to(width)?,
            to(height)?,
            to(width * 4)?,
            format,
            &self.qh,
            (),
        );
        Ok((file, pool, buffer))
    }

    /// The outcome of the frame asked for: `None` while it is pending, `Some(Err(reason))` when the compositor failed it.
    pub fn take_result(&mut self) -> Option<Result<(), u32>> {
        self.state.frame.take()
    }

    /// The `wl_output.transform` the compositor says it applied to the frame that was last asked for (0 is none), for a reader of
    /// [`Capture::read`] who wants the picture the output shows: [`Frame::untransformed`].
    pub fn transform(&self) -> u32 {
        self.state.transform
    }

    /// One frame of `source`, now.
    pub fn grab(&mut self, source: Source<'_>, cursor: bool) -> Result<Frame, String> {
        let mut capture = self.open(source, cursor)?;
        capture.request(self)?;
        let started = Instant::now();
        loop {
            if let Some(result) = self.take_result() {
                result.map_err(failure)?;
                break;
            }
            if started.elapsed() > ANSWER {
                return Err("The compositor did not answer for the frame in time".to_owned());
            }
            self.pump(Duration::from_millis(100))?;
        }
        let frame = capture.read()?;
        capture.close();
        // The compositor applied the output's rotation or flip to the buffer: the picture the user saw is the buffer with it undone.
        Ok(frame.untransformed(self.state.transform))
    }

    /// The layout size of the buffers the compositor now describes, for a session that changed.
    fn constraints(&self) -> (u32, u32) {
        (self.state.width, self.state.height)
    }

    /// Whether the session ended.
    pub fn stopped(&self) -> bool {
        self.state.stopped
    }
}

/// What a failed frame says.
pub fn failure(reason: u32) -> String {
    match reason {
        1 => "The compositor changed the capture's buffer size while the frame was asked for"
            .to_owned(),
        2 => "The capture ended: the window or the output is gone, or the session was locked"
            .to_owned(),
        _ => "The compositor could not copy the frame".to_owned(),
    }
}

/// A capture session and the buffer its frames are copied into.
pub struct Capture {
    session: ExtImageCopyCaptureSessionV1,
    pub width: u32,
    pub height: u32,
    format: wl_shm::Format,
    file: File,
    pool: WlShmPool,
    buffer: WlBuffer,
    frame: Option<ExtImageCopyCaptureFrameV1>,
}

impl Capture {
    /// Asks for the next frame. A change of the target's size since the last one makes a new buffer first.
    pub fn request(&mut self, client: &mut Client) -> Result<(), String> {
        let (width, height) = client.constraints();
        if (width, height) != (self.width, self.height) && width > 0 && height > 0 {
            let (file, pool, buffer) = client.buffer(width, height, self.format)?;
            self.buffer.destroy();
            self.pool.destroy();
            self.file = file;
            self.pool = pool;
            self.buffer = buffer;
            self.width = width;
            self.height = height;
        }
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        client.state.frame = None;
        client.state.transform = 0;
        let frame = self.session.create_frame(&client.qh, ());
        frame.attach_buffer(&self.buffer);
        let to = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        frame.damage_buffer(0, 0, to(self.width), to(self.height));
        frame.capture();
        self.frame = Some(frame);
        Ok(())
    }

    /// The frame the last request copied.
    pub fn read(&self) -> Result<Frame, String> {
        let mut bytes = vec![0_u8; self.width as usize * self.height as usize * 4];
        self.file
            .read_exact_at(&mut bytes, 0)
            .map_err(|error| format!("Could not read the captured frame: {error}"))?;
        Ok(Frame {
            width: self.width,
            height: self.height,
            bgrx: bytes,
        })
    }

    /// Ends the session and frees its buffer.
    pub fn close(mut self) {
        if let Some(frame) = self.frame.take() {
            frame.destroy();
        }
        self.session.destroy();
        self.buffer.destroy();
        self.pool.destroy();
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as wayland_client::Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(known) = state.outputs.iter_mut().find(|(known, _)| known == output)
        {
            known.1 = name;
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            state.toplevels.push((toplevel, String::new()));
        }
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                if let Some(known) = state
                    .toplevels
                    .iter_mut()
                    .find(|(known, _)| known == handle)
                {
                    known.1 = identifier;
                }
            }
            ext_foreign_toplevel_handle_v1::Event::Closed => {
                state.toplevels.retain(|(known, _)| known != handle);
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                state.width = width;
                state.height = height;
                state.done = false;
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat {
                format: WEnum::Value(format),
            } => state.formats.push(u32::from(format)),
            ext_image_copy_capture_session_v1::Event::Done => state.done = true,
            ext_image_copy_capture_session_v1::Event::Stopped => state.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Transform { transform } => {
                state.transform = match transform {
                    WEnum::Value(value) => u32::from(value),
                    WEnum::Unknown(raw) => raw,
                };
            }
            ext_image_copy_capture_frame_v1::Event::Ready => state.frame = Some(Ok(())),
            ext_image_copy_capture_frame_v1::Event::Failed { reason } => {
                state.frame = Some(Err(match reason {
                    WEnum::Value(value) => u32::from(value),
                    WEnum::Unknown(raw) => raw,
                }));
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);
delegate_noop!(State: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCaptureSourceV1);
