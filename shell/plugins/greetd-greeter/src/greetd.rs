//! greetd's IPC (`greetd-ipc(7)`): a request or a reply is a 4-byte length in the machine's byte order and then that many bytes of
//! JSON. The requests are `create_session`, `post_auth_message_response`, `start_session` and `cancel_session`; a reply is
//! `success`, an `error` of type `auth_error` or `error`, or an `auth_message` of type `visible`, `secret`, `info` or `error`.
//!
//! This module is the codec and nothing else: it holds no socket. [`crate::link`] owns the socket on workers.

use std::fmt;
use std::io::{self, Read};

use serde_json::{Value, json};
use zeroize::Zeroize;

/// The most a frame may hold. greetd's own limit is 1 MiB; a reply longer than that is not greetd's.
pub const MAX_FRAME: usize = 1 << 20;

/// What the greeter asks of greetd.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Starts the conversation of `username`'s PAM stack.
    CreateSession { username: String },
    /// Answers the last `auth_message`. An `info` or `error` message is answered with no response; a `visible` or `secret` one
    /// with what a person typed.
    PostAuthMessageResponse { response: Option<String> },
    /// Starts the session once authentication succeeded.
    StartSession { cmd: Vec<String>, env: Vec<String> },
    /// Ends the conversation.
    CancelSession,
}

impl fmt::Debug for Request {
    /// What a person typed is never printed.
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Request::CreateSession { username } => out
                .debug_struct("CreateSession")
                .field("username", username)
                .finish(),
            Request::PostAuthMessageResponse { response } => out
                .debug_struct("PostAuthMessageResponse")
                .field("response", &response.as_ref().map(|_| "<hidden>"))
                .finish(),
            Request::StartSession { cmd, env } => out
                .debug_struct("StartSession")
                .field("cmd", cmd)
                .field("env", env)
                .finish(),
            Request::CancelSession => out.write_str("CancelSession"),
        }
    }
}

impl Drop for Request {
    /// What a person typed does not stay in freed memory.
    fn drop(&mut self) {
        if let Request::PostAuthMessageResponse {
            response: Some(response),
        } = self
        {
            response.zeroize();
        }
    }
}

impl Request {
    /// The request as greetd reads it.
    pub fn to_json(&self) -> Value {
        match self {
            Request::CreateSession { username } => {
                json!({"type": "create_session", "username": username})
            }
            Request::PostAuthMessageResponse { response } => match response {
                Some(response) => {
                    json!({"type": "post_auth_message_response", "response": response})
                }
                None => json!({"type": "post_auth_message_response"}),
            },
            Request::StartSession { cmd, env } => {
                json!({"type": "start_session", "cmd": cmd, "env": env})
            }
            Request::CancelSession => json!({"type": "cancel_session"}),
        }
    }

    /// The frame to write: the length, then the JSON.
    ///
    /// An answer is written into the frame directly, with no `Value` or `String` of it on the way; the caller wipes the frame once it is
    /// written (the frame holds the text).
    pub fn encode(&self) -> Vec<u8> {
        let body = match self {
            Request::PostAuthMessageResponse {
                response: Some(response),
            } => {
                let mut body = br#"{"type":"post_auth_message_response","response":"#.to_vec();
                // Writing to a `Vec` cannot fail.
                let _ = serde_json::to_writer(&mut body, response);
                body.push(b'}');
                body
            }
            _ => self.to_json().to_string().into_bytes(),
        };
        // A request is a few hundred bytes: a username, a password, a command line.
        let length = u32::try_from(body.len()).unwrap_or(u32::MAX);
        let mut frame = Vec::with_capacity(4 + body.len());
        frame.extend_from_slice(&length.to_ne_bytes());
        frame.extend_from_slice(&body);
        frame
    }
}

/// What an `auth_message` is (`auth_message_type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageKind {
    /// A question whose answer is shown as it is typed (a one-time code).
    Visible,
    /// A question whose answer is hidden (a password).
    Secret,
    /// Something to read.
    Info,
    /// Something to read that went wrong (the account is locked).
    Error,
}

impl MessageKind {
    /// Whether a person answers it: `visible` and `secret` ask, `info` and `error` tell.
    pub fn asks(self) -> bool {
        matches!(self, MessageKind::Visible | MessageKind::Secret)
    }
}

/// What an `error` reply is (`error_type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The credentials or the account were refused: the conversation is over.
    Auth,
    /// Anything else greetd could not do.
    Other,
}

/// What greetd answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Success,
    Error {
        kind: ErrorKind,
        description: String,
    },
    AuthMessage {
        kind: MessageKind,
        text: String,
    },
    /// A reply that is none of these: a type greetd does not have, or text that is not JSON.
    Unexpected,
}

/// Reads a reply from the bytes of its JSON. An unknown message type is treated as `info`, as the client the QML used does: it
/// asks for no answer. An unknown reply or error type is [`Reply::Unexpected`].
pub fn decode(bytes: &[u8]) -> Reply {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Reply::Unexpected;
    };
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match value.get("type").and_then(Value::as_str) {
        Some("success") => Reply::Success,
        Some("error") => {
            let kind = match value.get("error_type").and_then(Value::as_str) {
                Some("auth_error") => ErrorKind::Auth,
                Some("error") => ErrorKind::Other,
                _ => return Reply::Unexpected,
            };
            Reply::Error {
                kind,
                description: text("description"),
            }
        }
        Some("auth_message") => {
            let kind = match value.get("auth_message_type").and_then(Value::as_str) {
                Some("visible") => MessageKind::Visible,
                Some("secret") => MessageKind::Secret,
                Some("error") => MessageKind::Error,
                _ => MessageKind::Info,
            };
            Reply::AuthMessage {
                kind,
                text: text("auth_message"),
            }
        }
        _ => Reply::Unexpected,
    }
}

/// Reads one reply from `reader`, blocking until it is whole. `Ok(None)` is the end of the stream between two frames.
///
/// # Errors
///
/// The stream failed, ended in the middle of a frame, or announced a frame longer than [`MAX_FRAME`].
pub fn read_reply(reader: &mut impl Read) -> io::Result<Option<Reply>> {
    let mut header = [0_u8; 4];
    let mut got = 0;
    while got < header.len() {
        match reader.read(&mut header[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => got += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let length = u32::from_ne_bytes(header) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a greetd frame longer than 1 MiB",
        ));
    }
    let mut body = vec![0_u8; length];
    reader.read_exact(&mut body)?;
    Ok(Some(decode(&body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: &Value) -> Vec<u8> {
        let body = value.to_string().into_bytes();
        let mut bytes = (body.len() as u32).to_ne_bytes().to_vec();
        bytes.extend(body);
        bytes
    }

    #[test]
    fn a_request_is_its_length_in_native_order_and_then_its_json() {
        let bytes = Request::CreateSession {
            username: "ada".to_owned(),
        }
        .encode();
        let length = u32::from_ne_bytes(bytes[..4].try_into().expect("four bytes")) as usize;
        assert_eq!(length, bytes.len() - 4);
        let body: Value = serde_json::from_slice(&bytes[4..]).expect("json");
        assert_eq!(body, json!({"type": "create_session", "username": "ada"}));
    }

    #[test]
    fn the_four_requests_have_greetds_shapes() {
        assert_eq!(
            Request::PostAuthMessageResponse {
                response: Some("secret".to_owned())
            }
            .to_json(),
            json!({"type": "post_auth_message_response", "response": "secret"})
        );
        assert_eq!(
            Request::PostAuthMessageResponse { response: None }.to_json(),
            json!({"type": "post_auth_message_response"})
        );
        assert_eq!(
            Request::StartSession {
                cmd: vec!["gnoblin".to_owned(), "--config".to_owned()],
                env: vec!["XDG_SESSION_TYPE=wayland".to_owned()],
            }
            .to_json(),
            json!({"type": "start_session", "cmd": ["gnoblin", "--config"], "env": ["XDG_SESSION_TYPE=wayland"]})
        );
        assert_eq!(
            Request::CancelSession.to_json(),
            json!({"type": "cancel_session"})
        );
    }

    #[test]
    fn what_a_person_typed_is_not_printed() {
        let shown = format!(
            "{:?}",
            Request::PostAuthMessageResponse {
                response: Some("hunter2".to_owned())
            }
        );
        assert!(!shown.contains("hunter2"), "{shown}");
    }

    #[test]
    fn replies_decode_to_their_kinds() {
        assert_eq!(decode(br#"{"type":"success"}"#), Reply::Success);
        assert_eq!(
            decode(br#"{"type":"error","error_type":"auth_error","description":"pam_authenticate: AUTH_ERR"}"#),
            Reply::Error {
                kind: ErrorKind::Auth,
                description: "pam_authenticate: AUTH_ERR".to_owned()
            }
        );
        assert_eq!(
            decode(br#"{"type":"error","error_type":"error","description":"no such user"}"#),
            Reply::Error {
                kind: ErrorKind::Other,
                description: "no such user".to_owned()
            }
        );
        for (word, kind) in [
            ("visible", MessageKind::Visible),
            ("secret", MessageKind::Secret),
            ("info", MessageKind::Info),
            ("error", MessageKind::Error),
        ] {
            assert_eq!(
                decode(
                    format!(
                        r#"{{"type":"auth_message","auth_message_type":"{word}","auth_message":"Password: "}}"#
                    )
                    .as_bytes()
                ),
                Reply::AuthMessage {
                    kind,
                    text: "Password: ".to_owned()
                }
            );
        }
    }

    #[test]
    fn only_a_visible_or_secret_message_asks_for_an_answer() {
        assert!(MessageKind::Visible.asks() && MessageKind::Secret.asks());
        assert!(!MessageKind::Info.asks() && !MessageKind::Error.asks());
    }

    #[test]
    fn what_is_not_greetds_is_unexpected() {
        assert_eq!(decode(b"not json"), Reply::Unexpected);
        assert_eq!(decode(br#"{"type":"surprise"}"#), Reply::Unexpected);
        assert_eq!(
            decode(br#"{"type":"error","error_type":"odd","description":"x"}"#),
            Reply::Unexpected
        );
        assert_eq!(
            decode(br#"{"type":"auth_message","auth_message_type":"odd","auth_message":"x"}"#),
            Reply::AuthMessage {
                kind: MessageKind::Info,
                text: "x".to_owned()
            },
            "an unknown message type asks for no answer"
        );
    }

    #[test]
    fn a_frame_is_read_whole_and_the_end_between_frames_is_none() {
        let mut bytes = frame(&json!({"type": "success"}));
        bytes.extend(frame(&json!({"type": "success"})));
        let mut reader = io::Cursor::new(bytes);
        assert_eq!(
            read_reply(&mut reader).expect("a read"),
            Some(Reply::Success)
        );
        assert_eq!(
            read_reply(&mut reader).expect("a read"),
            Some(Reply::Success)
        );
        assert_eq!(read_reply(&mut reader).expect("a read"), None);
    }

    #[test]
    fn a_frame_cut_short_or_too_long_is_an_error() {
        let mut cut = frame(&json!({"type": "success"}));
        cut.truncate(cut.len() - 2);
        assert!(read_reply(&mut io::Cursor::new(cut)).is_err());
        assert!(read_reply(&mut io::Cursor::new(vec![1, 0])).is_err());
        let huge = ((MAX_FRAME + 1) as u32).to_ne_bytes().to_vec();
        assert!(read_reply(&mut io::Cursor::new(huge)).is_err());
    }

    #[test]
    fn an_answer_is_encoded_straight_into_the_frame_as_the_same_json() {
        for answer in ["plain", "with \"quotes\" and \\ and \n", "ünïcode ✓"] {
            let request = Request::PostAuthMessageResponse {
                response: Some(answer.to_owned()),
            };
            let frame = request.encode();
            let length = u32::from_ne_bytes(frame[..4].try_into().unwrap()) as usize;
            assert_eq!(length, frame.len() - 4);
            let body: Value = serde_json::from_slice(&frame[4..]).unwrap();
            assert_eq!(body, request.to_json());
            assert_eq!(body["response"], answer);
        }
    }
}
