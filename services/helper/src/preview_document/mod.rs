//! `bingux-helper preview-document`: read local document metadata and render single preview pages in memory.
//!
//! The search surface runs `bingux-helper preview-document serve`, a persistent worker that answers lines of JSON on its pipes
//! (see [`service`]); each request it takes runs again as a short-lived process of this binary, so a malformed file or a hung
//! converter costs that process and nothing else:
//!
//! ```text
//! bingux-helper preview-document serve
//! bingux-helper preview-document info  FILE            what the file is: kind, size, dates, pages, text, table
//! bingux-helper preview-document page  FILE N WIDTH    page N as a PNG data URL, WIDTH pixels wide
//! bingux-helper preview-document table FILE [NAME OFFSET]   a table of a database file
//! bingux-helper preview-document warm  FILE WIDTH      info and the first two pages, for preloading
//! ```
//!
//! The one-shot modes print one JSON object: the answer, or `{"error": "..."}` with a sentence a person can read.

mod document;
mod extra;
mod formats;
mod image_info;
mod limits;
mod reader_html;
mod service;
mod text;

use std::path::Path;

use serde_json::{Value, json};

/// A failure with a message that is safe to show to the user.
#[derive(Debug)]
pub struct Failure(pub String);

pub type Outcome<T> = Result<T, Failure>;

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<gio::glib::Error> for Failure {
    fn from(error: gio::glib::Error) -> Self {
        Self(error.message().to_owned())
    }
}

impl From<serde_json::Error> for Failure {
    fn from(error: serde_json::Error) -> Self {
        Self(error.to_string())
    }
}

pub fn fail<T>(message: impl Into<String>) -> Outcome<T> {
    Err(Failure::new(message))
}

/// Runs the helper: `arguments` are those after `preview-document`. The one-shot modes always exit 0 and say what went wrong in
/// the JSON; a bad command line is the only failure that is not.
pub fn run(arguments: Vec<String>) -> std::process::ExitCode {
    if arguments == ["serve"] {
        service::serve();
        return std::process::ExitCode::SUCCESS;
    }
    formats::guard_children();
    let answer = one_shot(&arguments).unwrap_or_else(|error| json!({"error": error.0}));
    println!("{answer}");
    std::process::ExitCode::SUCCESS
}

fn one_shot(arguments: &[String]) -> Outcome<Value> {
    let [mode, filename, rest @ ..] = arguments else {
        return fail("Unknown preview request.");
    };
    let path = Path::new(filename);
    let number = |index: usize| -> Outcome<i64> {
        rest.get(index)
            .and_then(|text| text.trim().parse().ok())
            .map_or_else(|| fail("Unknown preview request."), Ok)
    };
    match mode.as_str() {
        "warm" => {
            let width = number(0)?;
            let mut info = document::metadata(path)?;
            let kind = info["kind"].as_str().unwrap_or_default().to_owned();
            let mut pages = Vec::new();
            if matches!(kind.as_str(), "pdf" | "image" | "animation") {
                let count = info["pages"].as_array().map_or(0, Vec::len).min(2);
                for page in 0..count {
                    pages.push(document::render(path, page as i64, width)?);
                }
                if kind == "animation"
                    && let Some(first) = pages.first()
                {
                    info["poster"] = first["image"].clone();
                }
            } else if kind == "video"
                && let Ok(poster) = formats::video_poster(path)
            {
                info["poster"] = Value::String(poster);
            }
            Ok(json!({"info": info, "pages": pages}))
        }
        "info" => document::metadata(path),
        "table" => formats::database(
            path,
            rest.first().map(String::as_str),
            if rest.len() > 1 { number(1)? } else { 0 },
        ),
        "page" => document::render(path, number(0)?, number(1)?),
        _ => fail("Unknown preview request."),
    }
}
