//! A PAM conversation for a program that asks a person for credentials.
//!
//! [`Conversation::start`] runs `pam_authenticate` and `pam_acct_mgmt` for a service on a thread of its own and reports
//! what the stack says as [`Event`]s: each message and prompt, then the [`Outcome`]. A prompt waits for
//! [`Conversation::respond`]; [`Conversation::abort`] ends the wait and drops what the thread reports afterwards.
//!
//! Nothing here logs, and nothing keeps a response: it goes from the caller's [`Secret`] into the buffer PAM takes over and
//! frees. The system's PAM library is opened when a conversation starts (`libpam.so.0`), so a build needs no PAM headers.
//!
//! A stack that is blocked inside a module (a fingerprint reader waiting for a finger) cannot be interrupted: `abort` makes
//! the conversation's next message fail and ignores its result, and the thread ends when the module returns.

mod secret;

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

use libloading::Library;
pub use secret::{MOST as MOST_SECRET_BYTES, Secret};
use zeroize::Zeroizing;

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_MAXTRIES: c_int = 11;
const PAM_CONV_ERR: c_int = 19;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;

/// The longest message shown, in characters. A module that says more is cut.
const MOST_MESSAGE_CHARS: usize = 512;

/// What kind of line the stack wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A prompt whose answer is not shown as it is typed (`PAM_PROMPT_ECHO_OFF`).
    PromptHidden,
    /// A prompt whose answer is shown as it is typed (`PAM_PROMPT_ECHO_ON`).
    PromptVisible,
    /// Information (`PAM_TEXT_INFO`).
    Info,
    /// An error message (`PAM_ERROR_MSG`).
    Error,
}

/// How a conversation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The stack accepted the credentials and the account.
    Success,
    /// The stack refused them, or the account.
    Failed,
    /// The stack gave up after too many tries (`PAM_MAXTRIES`).
    MaxTries,
}

/// What a conversation reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The stack wrote a line. A prompt waits for [`Conversation::respond`].
    Message {
        /// The text, as plain text: control characters removed, at most 512 characters.
        text: String,
        /// What kind of line it is.
        kind: Kind,
    },
    /// The stack decided.
    Completed(Outcome),
    /// The conversation could not run: the library, the service or the user was not usable. The text names the step, never a
    /// credential.
    Unavailable(String),
    /// A step of the transaction and what it returned (`pam_authenticate returned 7`), for the program's log. Never a credential.
    Trace(String),
}

/// Where a conversation runs and as whom.
#[derive(Clone, Debug)]
pub struct Service {
    /// The service name: the file under the PAM configuration directory.
    pub name: String,
    /// The account to authenticate.
    pub user: String,
    /// A directory to read the service from instead of the system's. For tests: a program that offers it to a user lets the
    /// user choose the stack that decides, so the lock screen's binary only sets it when it is built for tests.
    pub config_dir: Option<std::path::PathBuf>,
}

impl Service {
    /// The system's service `name` for `user`.
    pub fn new(name: impl Into<String>, user: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            user: user.into(),
            config_dir: None,
        }
    }

    /// Reads the service from `dir`.
    #[must_use]
    pub fn in_dir(mut self, dir: &Path) -> Self {
        self.config_dir = Some(dir.to_owned());
        self
    }
}

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type ConvFn = unsafe extern "C" fn(
    c_int,
    *mut *const PamMessage,
    *mut *mut PamResponse,
    *mut c_void,
) -> c_int;

#[repr(C)]
struct PamConv {
    conv: Option<ConvFn>,
    appdata_ptr: *mut c_void,
}

type StartFn =
    unsafe extern "C" fn(*const c_char, *const c_char, *const PamConv, *mut *mut c_void) -> c_int;
type StartDirFn = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const PamConv,
    *const c_char,
    *mut *mut c_void,
) -> c_int;
type StepFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type EndFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

/// The functions of libpam a conversation calls, and the library that keeps them valid.
struct Pam {
    start: StartFn,
    start_dir: Option<StartDirFn>,
    authenticate: StepFn,
    acct_mgmt: StepFn,
    end: EndFn,
    _library: Library,
}

impl Pam {
    fn open() -> Result<Self, String> {
        // SAFETY: opening the system's PAM library runs its initialisers, as linking against it would.
        let library = unsafe { Library::new("libpam.so.0") }
            .map_err(|_| "the PAM library could not be opened".to_owned())?;
        // SAFETY: each symbol is looked up with the signature `pam_*.h` declares for it, and the function pointers are
        // copied out of their `Symbol`s: they stay valid because `_library` keeps the library loaded for as long as `Pam` lives.
        unsafe {
            let start = *library
                .get::<StartFn>(b"pam_start\0")
                .map_err(|_| "pam_start is missing".to_owned())?;
            let authenticate = *library
                .get::<StepFn>(b"pam_authenticate\0")
                .map_err(|_| "pam_authenticate is missing".to_owned())?;
            let acct_mgmt = *library
                .get::<StepFn>(b"pam_acct_mgmt\0")
                .map_err(|_| "pam_acct_mgmt is missing".to_owned())?;
            let end = *library
                .get::<EndFn>(b"pam_end\0")
                .map_err(|_| "pam_end is missing".to_owned())?;
            let start_dir = library
                .get::<StartDirFn>(b"pam_start_confdir\0")
                .ok()
                .map(|symbol| *symbol);
            Ok(Self {
                start,
                start_dir,
                authenticate,
                acct_mgmt,
                end,
                _library: library,
            })
        }
    }
}

/// What the person answered, or that the conversation was ended.
enum Reply {
    Response(Zeroizing<Vec<u8>>),
    Abort,
}

/// What the conversation callback needs: where to report, where answers come from, whether it was ended.
struct State {
    report: Box<dyn Fn(Event) + Send + Sync>,
    replies: Mutex<Receiver<Reply>>,
    ended: Arc<AtomicBool>,
}

impl State {
    fn say(&self, event: Event) {
        if !self.ended.load(Ordering::Acquire) {
            (self.report)(event);
        }
    }
}

/// Plain text from a module: lossy UTF-8, no control characters, cut to a sane length.
fn plain(message: &CStr) -> String {
    message
        .to_string_lossy()
        .chars()
        .filter(|character| !character.is_control())
        .take(MOST_MESSAGE_CHARS)
        .collect()
}

/// Copies `bytes` and a terminating NUL into memory from `malloc`, which PAM frees.
fn c_string(bytes: &[u8]) -> *mut c_char {
    // SAFETY: `malloc` returns room for `len + 1` bytes or null; the copy writes exactly `len` bytes and the terminator inside it.
    unsafe {
        let buffer = libc::malloc(bytes.len() + 1).cast::<u8>();
        if buffer.is_null() {
            return ptr::null_mut();
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
        *buffer.add(bytes.len()) = 0;
        buffer.cast::<c_char>()
    }
}

/// Frees the responses written so far and zeroes what they held.
///
/// # Safety
///
/// `responses` points to `count` responses made by `calloc`, each of whose `resp` is null or from `malloc`.
unsafe fn free_responses(responses: *mut PamResponse, count: usize) {
    // SAFETY: by the contract above every entry below `count` is a valid response.
    unsafe {
        for at in 0..count {
            let resp = (*responses.add(at)).resp;
            if !resp.is_null() {
                let length = libc::strlen(resp);
                ptr::write_bytes(resp.cast::<u8>(), 0, length);
                libc::free(resp.cast::<c_void>());
            }
        }
        libc::free(responses.cast::<c_void>());
    }
}

/// The conversation function PAM calls for every batch of messages.
///
/// # Safety
///
/// Called by libpam with `messages` pointing to `count` pointers to valid messages, `responses` to a location it takes
/// ownership of, and `data` the `State` pointer given to `pam_start`, which outlives the call.
unsafe extern "C" fn converse(
    count: c_int,
    messages: *mut *const PamMessage,
    responses: *mut *mut PamResponse,
    data: *mut c_void,
) -> c_int {
    let Ok(count) = usize::try_from(count) else {
        return PAM_CONV_ERR;
    };
    if count == 0 || messages.is_null() || responses.is_null() || data.is_null() {
        return PAM_CONV_ERR;
    }
    // SAFETY: `data` is the `State` this module boxed for the thread, which lives until `pam_end` returned.
    let state = unsafe { &*data.cast::<State>() };
    // SAFETY: `calloc` gives zeroed memory for `count` responses or null.
    let replies =
        unsafe { libc::calloc(count, std::mem::size_of::<PamResponse>()) }.cast::<PamResponse>();
    if replies.is_null() {
        return PAM_BUF_ERR;
    }
    for at in 0..count {
        if state.ended.load(Ordering::Acquire) {
            // SAFETY: the first `at` responses were filled in by this loop, the rest are zeroed.
            unsafe { free_responses(replies, count) };
            return PAM_CONV_ERR;
        }
        // SAFETY: libpam passes `count` valid message pointers.
        let message = unsafe { &**messages.add(at) };
        let text = if message.msg.is_null() {
            String::new()
        } else {
            // SAFETY: a non-null `msg` is a NUL-terminated string that lives for the call.
            plain(unsafe { CStr::from_ptr(message.msg) })
        };
        let kind = match message.msg_style {
            PAM_PROMPT_ECHO_OFF => Kind::PromptHidden,
            PAM_PROMPT_ECHO_ON => Kind::PromptVisible,
            PAM_ERROR_MSG => Kind::Error,
            PAM_TEXT_INFO => Kind::Info,
            _ => {
                // SAFETY: as above.
                unsafe { free_responses(replies, count) };
                return PAM_CONV_ERR;
            }
        };
        let prompt = matches!(kind, Kind::PromptHidden | Kind::PromptVisible);
        state.say(Event::Message { text, kind });
        if !prompt {
            continue;
        }
        let reply = state.replies.lock().map(|replies| replies.recv());
        let Ok(Ok(Reply::Response(bytes))) = reply else {
            // SAFETY: as above.
            unsafe { free_responses(replies, count) };
            return PAM_CONV_ERR;
        };
        let resp = c_string(&bytes);
        if resp.is_null() {
            // SAFETY: as above.
            unsafe { free_responses(replies, count) };
            return PAM_BUF_ERR;
        }
        // SAFETY: `at` is below `count`, so the slot exists; PAM takes the string and frees it.
        unsafe { (*replies.add(at)).resp = resp };
    }
    // SAFETY: `responses` is the location libpam gave for the array, which now owns it.
    unsafe { *responses = replies };
    PAM_SUCCESS
}

/// A conversation in progress.
pub struct Conversation {
    replies: Sender<Reply>,
    ended: Arc<AtomicBool>,
}

impl Conversation {
    /// Starts the conversation. `report` is called from the conversation's thread for every [`Event`]; it must hand the event
    /// to the program's own loop and return, because PAM waits for it.
    pub fn start(service: Service, report: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let (replies, receiver) = channel();
        let ended = Arc::new(AtomicBool::new(false));
        let state = Box::new(State {
            report: Box::new(report),
            replies: Mutex::new(receiver),
            ended: Arc::clone(&ended),
        });
        let spawned = thread::Builder::new()
            .name("pam".to_owned())
            .spawn(move || run(&service, &state));
        if spawned.is_err() {
            ended.store(true, Ordering::Release);
        }
        Self { replies, ended }
    }

    /// Answers the prompt the stack waits for. A response to no prompt waits in the queue and answers the next one, so call
    /// it only after a prompt event. The buffer is wiped when it has been copied for PAM.
    pub fn respond(&self, response: Zeroizing<Vec<u8>>) {
        let _ = self.replies.send(Reply::Response(response));
    }

    /// Ends the conversation: a prompt it waits at fails, and nothing it reports afterwards is delivered.
    pub fn abort(&self) {
        self.ended.store(true, Ordering::Release);
        let _ = self.replies.send(Reply::Abort);
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        self.abort();
    }
}

/// The conversation's thread: start the transaction, authenticate, check the account, end the transaction.
fn run(service: &Service, state: &State) {
    let unavailable = |what: &str| state.say(Event::Unavailable(what.to_owned()));
    let pam = match Pam::open() {
        Ok(pam) => pam,
        Err(what) => return unavailable(&what),
    };
    let (Ok(name), Ok(user)) = (
        CString::new(service.name.as_str()),
        CString::new(service.user.as_str()),
    ) else {
        return unavailable("the service or user name is not usable");
    };
    let conv = PamConv {
        conv: Some(converse),
        appdata_ptr: ptr::from_ref(state).cast_mut().cast::<c_void>(),
    };
    let mut handle: *mut c_void = ptr::null_mut();
    let started = match &service.config_dir {
        None => {
            // SAFETY: the strings are NUL-terminated and outlive the call, `conv` lives until `pam_end`, and `handle` is a valid
            // location for the transaction pointer.
            unsafe {
                (pam.start)(
                    name.as_ptr(),
                    user.as_ptr(),
                    &raw const conv,
                    &raw mut handle,
                )
            }
        }
        Some(dir) => {
            let (Some(start_dir), Ok(dir)) = (
                pam.start_dir,
                CString::new(dir.as_os_str().as_encoded_bytes()),
            ) else {
                return unavailable("the PAM library cannot read a service from a directory");
            };
            // SAFETY: as for `pam_start`, and `dir` is NUL-terminated and outlives the call.
            unsafe {
                (start_dir)(
                    name.as_ptr(),
                    user.as_ptr(),
                    &raw const conv,
                    dir.as_ptr(),
                    &raw mut handle,
                )
            }
        }
    };
    state.say(Event::Trace(format!(
        "pam_start({}) returned {started}",
        service.name
    )));
    if started != PAM_SUCCESS || handle.is_null() {
        return unavailable("the PAM transaction could not start");
    }
    // SAFETY: `handle` is the live transaction `pam_start` made; it is ended exactly once, below.
    let mut result = unsafe { (pam.authenticate)(handle, 0) };
    state.say(Event::Trace(format!("pam_authenticate returned {result}")));
    if result == PAM_SUCCESS {
        // SAFETY: as above.
        result = unsafe { (pam.acct_mgmt)(handle, 0) };
        state.say(Event::Trace(format!("pam_acct_mgmt returned {result}")));
    }
    // SAFETY: as above; the handle is not used again.
    unsafe { (pam.end)(handle, result) };
    let outcome = match result {
        PAM_SUCCESS => Outcome::Success,
        PAM_MAXTRIES => Outcome::MaxTries,
        _ => Outcome::Failed,
    };
    state.say(Event::Completed(outcome));
}

#[cfg(test)]
mod tests {
    //! The conversation callback, called as libpam calls it, with no PAM stack behind it.

    use super::*;

    struct Harness {
        state: Box<State>,
        events: Arc<Mutex<Vec<Event>>>,
        replies: Sender<Reply>,
    }

    fn harness() -> Harness {
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&events);
        let (replies, receiver) = channel();
        Harness {
            state: Box::new(State {
                report: Box::new(move |event| seen.lock().expect("events").push(event)),
                replies: Mutex::new(receiver),
                ended: Arc::new(AtomicBool::new(false)),
            }),
            events,
            replies,
        }
    }

    /// Calls `converse` with `messages` (style and text) and returns its code and the answers, as text, of each slot.
    fn call(harness: &Harness, messages: &[(c_int, &str)]) -> (c_int, Vec<Option<String>>) {
        let texts: Vec<CString> = messages
            .iter()
            .map(|(_, text)| CString::new(*text).expect("text"))
            .collect();
        let structs: Vec<PamMessage> = messages
            .iter()
            .zip(&texts)
            .map(|((style, _), text)| PamMessage {
                msg_style: *style,
                msg: text.as_ptr(),
            })
            .collect();
        let mut pointers: Vec<*const PamMessage> = structs.iter().map(ptr::from_ref).collect();
        let mut responses: *mut PamResponse = ptr::null_mut();
        let data = ptr::from_ref(&*harness.state).cast_mut().cast::<c_void>();
        // SAFETY: the arrays and the state outlive the call and have the shapes libpam passes.
        let code = unsafe {
            converse(
                c_int::try_from(messages.len()).expect("count"),
                pointers.as_mut_ptr(),
                &raw mut responses,
                data,
            )
        };
        let mut answers = Vec::new();
        if code == PAM_SUCCESS {
            for at in 0..messages.len() {
                // SAFETY: a successful call made `messages.len()` responses.
                let resp = unsafe { (*responses.add(at)).resp };
                answers.push((!resp.is_null()).then(|| {
                    // SAFETY: a non-null response is a NUL-terminated string from `malloc`.
                    unsafe { CStr::from_ptr(resp) }
                        .to_string_lossy()
                        .into_owned()
                }));
            }
            // SAFETY: the responses were made by the callback and are ours to free here, as PAM would.
            unsafe { free_responses(responses, messages.len()) };
        }
        (code, answers)
    }

    #[test]
    fn a_hidden_prompt_is_reported_and_answered() {
        let harness = harness();
        harness
            .replies
            .send(Reply::Response(Zeroizing::new(b"secret".to_vec())))
            .expect("queue");
        let (code, answers) = call(&harness, &[(PAM_PROMPT_ECHO_OFF, "Password: ")]);
        assert_eq!(code, PAM_SUCCESS);
        assert_eq!(answers, [Some("secret".to_owned())]);
        assert_eq!(
            *harness.events.lock().expect("events"),
            [Event::Message {
                text: "Password: ".to_owned(),
                kind: Kind::PromptHidden
            }]
        );
    }

    #[test]
    fn information_needs_no_answer() {
        let harness = harness();
        let (code, answers) = call(
            &harness,
            &[
                (PAM_TEXT_INFO, "Place your finger"),
                (PAM_ERROR_MSG, "No match"),
            ],
        );
        assert_eq!(code, PAM_SUCCESS);
        assert_eq!(answers, [None, None]);
        let events = harness.events.lock().expect("events");
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[1],
            Event::Message {
                text: "No match".to_owned(),
                kind: Kind::Error
            }
        );
    }

    #[test]
    fn a_prompt_after_an_abort_fails_the_conversation() {
        let harness = harness();
        harness.state.ended.store(true, Ordering::Release);
        let (code, _) = call(&harness, &[(PAM_PROMPT_ECHO_ON, "Code:")]);
        assert_eq!(code, PAM_CONV_ERR);
        assert!(
            harness.events.lock().expect("events").is_empty(),
            "an ended conversation reports nothing"
        );
    }

    #[test]
    fn an_abort_while_waiting_fails_the_prompt() {
        let harness = harness();
        harness.replies.send(Reply::Abort).expect("queue");
        let (code, _) = call(&harness, &[(PAM_PROMPT_ECHO_OFF, "Password:")]);
        assert_eq!(code, PAM_CONV_ERR);
    }

    #[test]
    fn a_message_is_plain_and_short() {
        let long = format!("a\u{1b}[31mb{}", "x".repeat(2000));
        let text = plain(&CString::new(long).expect("text"));
        assert!(!text.contains('\u{1b}'));
        assert_eq!(text.chars().count(), MOST_MESSAGE_CHARS);
    }
}
