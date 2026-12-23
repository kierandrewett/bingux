//! `bingux-test-client`: two plain Wayland clients for the session tests of the capture tool and the emoji picker.
//!
//! - `textfield FILE [WIDTH HEIGHT]` opens a window painted with a pattern of known pixels, enables its text input
//!   (`zwp_text_input_v3`) when the window has the keyboard, and keeps in `FILE` everything the compositor commits to it.
//! - `paste MIME FILE` reads the clipboard through `ext-data-control-v1` and writes what it holds as `MIME` to `FILE`.
//!
//! They are test tools of this repository and are not installed.

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{
    self, ExtDataControlDeviceV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::{
    self, ExtDataControlOfferV1,
};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{self, ZwpTextInputV3};
use wayland_protocols::xdg::shell::client::xdg_surface::{self, XdgSurface};
use wayland_protocols::xdg::shell::client::xdg_toplevel::{self, XdgToplevel};
use wayland_protocols::xdg::shell::client::xdg_wm_base::{self, XdgWmBase};

/// The pixel at `(x, y)` of the pattern the text field's window is painted with: `B G R X`, all different from their neighbours.
pub fn pattern(x: u32, y: u32) -> [u8; 4] {
    [
        (x * 255 / 400) as u8,
        (y * 255 / 300) as u8,
        ((x * 7 + y * 3) % 256) as u8,
        255,
    ]
}

#[derive(Default)]
struct Field {
    committed: String,
    pending: Option<String>,
    entered: bool,
    configured: bool,
    closed: bool,
    out: Option<File>,
}

impl Field {
    fn save(&self) {
        if let Some(file) = &self.out {
            let _ = file.set_len(0);
            let _ = file.write_all_at(self.committed.as_bytes(), 0);
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Field {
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

impl Dispatch<XdgWmBase, ()> for Field {
    fn event(
        _: &mut Self,
        base: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for Field {
    fn event(
        state: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.configured = true;
        }
    }
}

impl Dispatch<XdgToplevel, ()> for Field {
    fn event(
        state: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Close = event {
            state.closed = true;
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for Field {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_text_input_v3::Event::Enter { .. } => {
                // A text input is disabled whenever the keyboard leaves, so the field asks again each time it comes back.
                input.enable();
                input.set_content_type(
                    zwp_text_input_v3::ContentHint::None,
                    zwp_text_input_v3::ContentPurpose::Normal,
                );
                input.commit();
                state.entered = true;
            }
            zwp_text_input_v3::Event::Leave { .. } => state.entered = false,
            zwp_text_input_v3::Event::CommitString { text } => state.pending = text,
            zwp_text_input_v3::Event::Done { .. } => {
                if let Some(text) = state.pending.take() {
                    state.committed.push_str(&text);
                    state.save();
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(Field: ignore WlSeat);
delegate_noop!(Field: ignore WlShm);
delegate_noop!(Field: ignore WlShmPool);
delegate_noop!(Field: ignore WlBuffer);
delegate_noop!(Field: ignore WlSurface);
delegate_noop!(Field: WlCompositor);
delegate_noop!(Field: ZwpTextInputManagerV3);

fn textfield(path: &str, width: u32, height: u32) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|error| error.to_string())?;
    let (globals, mut queue) =
        registry_queue_init::<Field>(&conn).map_err(|error| error.to_string())?;
    let qh = queue.handle();
    let compositor: WlCompositor = globals
        .bind(&qh, 1..=4, ())
        .map_err(|error| error.to_string())?;
    let base: XdgWmBase = globals
        .bind(&qh, 1..=1, ())
        .map_err(|error| error.to_string())?;
    let shm: WlShm = globals
        .bind(&qh, 1..=1, ())
        .map_err(|error| error.to_string())?;
    let seat: WlSeat = globals
        .bind(&qh, 1..=1, ())
        .map_err(|error| error.to_string())?;
    let manager: ZwpTextInputManagerV3 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|error| error.to_string())?;
    let _input = manager.get_text_input(&seat, &qh, ());
    let mut state = Field {
        out: Some(
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)
                .map_err(|error| error.to_string())?,
        ),
        ..Field::default()
    };
    let surface = compositor.create_surface(&qh, ());
    let xdg = base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_title("test-client".to_owned());
    toplevel.set_app_id("test-client".to_owned());
    surface.commit();
    while !state.configured {
        queue
            .blocking_dispatch(&mut state)
            .map_err(|error| error.to_string())?;
    }
    let size = u64::from(width) * u64::from(height) * 4;
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let file_path = dir.join(format!("bingux-test-client-{}.shm", std::process::id()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&file_path)
        .map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(&file_path);
    file.set_len(size).map_err(|error| error.to_string())?;
    let mut pixels = Vec::with_capacity(size as usize);
    for y in 0..height {
        for x in 0..width {
            pixels.extend_from_slice(&pattern(x, y));
        }
    }
    file.write_all_at(&pixels, 0)
        .map_err(|error| error.to_string())?;
    let to = |value: u32| i32::try_from(value).map_err(|error| error.to_string());
    let pool = shm.create_pool(file.as_fd(), to(width * height * 4)?, &qh, ());
    let buffer = pool.create_buffer(
        0,
        to(width)?,
        to(height)?,
        to(width * 4)?,
        wl_shm::Format::Xrgb8888,
        &qh,
        (),
    );
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    println!("ready");
    while !state.closed {
        queue
            .blocking_dispatch(&mut state)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[derive(Default)]
struct Paste {
    offers: Vec<(ExtDataControlOfferV1, Vec<String>)>,
    selection: Option<Option<ExtDataControlOfferV1>>,
}

impl Dispatch<WlRegistry, GlobalListContents> for Paste {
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

impl Dispatch<ExtDataControlDeviceV1, ()> for Paste {
    fn event(
        state: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::DataOffer { id } => {
                state.offers.push((id, Vec::new()))
            }
            ext_data_control_device_v1::Event::Selection { id } => state.selection = Some(id),
            _ => {}
        }
    }

    event_created_child!(Paste, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for Paste {
    fn event(
        state: &mut Self,
        offer: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event
            && let Some((_, mimes)) = state.offers.iter_mut().find(|(known, _)| known == offer)
        {
            mimes.push(mime_type);
        }
    }
}

delegate_noop!(Paste: ignore WlSeat);
delegate_noop!(Paste: ExtDataControlManagerV1);

fn paste(mime: &str, path: &str) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|error| error.to_string())?;
    let (globals, mut queue) =
        registry_queue_init::<Paste>(&conn).map_err(|error| error.to_string())?;
    let qh = queue.handle();
    let manager: ExtDataControlManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|error| error.to_string())?;
    let seat: WlSeat = globals
        .bind(&qh, 1..=1, ())
        .map_err(|error| error.to_string())?;
    let _device = manager.get_data_device(&seat, &qh, ());
    let mut state = Paste::default();
    queue
        .roundtrip(&mut state)
        .map_err(|error| error.to_string())?;
    queue
        .roundtrip(&mut state)
        .map_err(|error| error.to_string())?;
    let started = Instant::now();
    while state.selection.is_none() {
        if started.elapsed() > Duration::from_secs(5) {
            return Err("the clipboard has no selection".to_owned());
        }
        queue
            .roundtrip(&mut state)
            .map_err(|error| error.to_string())?;
    }
    let Some(Some(offer)) = state.selection.take() else {
        return Err("the clipboard is empty".to_owned());
    };
    let mimes = state
        .offers
        .iter()
        .find(|(known, _)| *known == offer)
        .map(|(_, mimes)| mimes.clone())
        .unwrap_or_default();
    if !mimes.iter().any(|offered| offered == mime) {
        return Err(format!("the clipboard offers {mimes:?}, not {mime}"));
    }
    let (mut reader, writer) = std::io::pipe().map_err(|error| error.to_string())?;
    offer.receive(mime.to_owned(), writer.as_fd());
    drop(writer);
    conn.flush().map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    std::fs::write(path, bytes).map_err(|error| error.to_string())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.first().map(String::as_str) {
        Some("textfield") if arguments.len() >= 2 => {
            let number = |at: usize, default: u32| {
                arguments
                    .get(at)
                    .and_then(|text| text.parse().ok())
                    .unwrap_or(default)
            };
            textfield(&arguments[1], number(2, 400), number(3, 300))
        }
        Some("paste") if arguments.len() == 3 => paste(&arguments[1], &arguments[2]),
        _ => Err(
            "usage: bingux-test-client textfield FILE [WIDTH HEIGHT] | paste MIME FILE".to_owned(),
        ),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("bingux-test-client: {message}");
            ExitCode::FAILURE
        }
    }
}
