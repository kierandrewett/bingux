//! What a file is and how it reads: its kind and facts, and the pages of a document or a picture.

use std::io::Read;
use std::path::Path;

use base64::Engine;
use gdk_pixbuf::Pixbuf;
use gio::prelude::*;
use serde_json::{Map, Value, json};

use super::limits::check_file;
use super::text::{file_uri, iso_utc, iso_utc_of};
use super::{Outcome, extra, fail, formats, image_info, reader_html};

const MAX_TEXT_BYTES: usize = 256 * 1024;
const TEXT_SUFFIXES: [&str; 37] = [
    ".md",
    ".markdown",
    ".jsx",
    ".tsx",
    ".cpp",
    ".hpp",
    ".go",
    ".rb",
    ".java",
    ".kt",
    ".swift",
    ".bash",
    ".zsh",
    ".scss",
    ".sql",
    ".htm",
    ".txt",
    ".log",
    ".csv",
    ".json",
    ".yaml",
    ".yml",
    ".toml",
    ".ini",
    ".conf",
    ".xml",
    ".html",
    ".css",
    ".js",
    ".ts",
    ".py",
    ".rs",
    ".c",
    ".h",
    ".sh",
    ".nix",
    ".qml",
];

/// The last dot-separated part of a file name, lower-cased and with its dot: `.txt`. A leading dot alone is no suffix.
pub fn suffix(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.rfind('.') {
        Some(index) if index > 0 && index + 1 < name.len() => name[index..].to_lowercase(),
        _ => String::new(),
    }
}

enum Opened {
    Extra,
    Database,
    Media,
    Pdf(poppler::Document),
    Image { width: i32, height: i32 },
    Text,
}

fn content_type(path: &Path, attributes: &str) -> Outcome<gio::FileInfo> {
    Ok(gio::File::for_path(path).query_info(
        attributes,
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    )?)
}

fn open_pdf(path: &Path) -> Outcome<poppler::Document> {
    Ok(poppler::Document::from_file(&file_uri(path), None)?)
}

fn inspect(path: &Path) -> Outcome<Opened> {
    check_file(path)?;
    let suffix = suffix(path);
    if extra::SUFFIXES.contains(&suffix.as_str()) {
        return Ok(Opened::Extra);
    }
    if formats::DATABASE_SUFFIXES.contains(&suffix.as_str()) {
        return Ok(Opened::Database);
    }
    if formats::MEDIA_SUFFIXES.contains(&suffix.as_str()) {
        return Ok(Opened::Media);
    }
    let mime = content_type(path, "standard::content-type")?
        .content_type()
        .map(|mime| mime.to_string())
        .unwrap_or_default();
    if formats::OFFICE_SUFFIXES.contains(&suffix.as_str()) {
        return Ok(Opened::Pdf(open_pdf(&formats::office_pdf(path)?)?));
    }
    if mime == "application/pdf" {
        return Ok(Opened::Pdf(open_pdf(path)?));
    }
    if mime.starts_with("image/") {
        return match Pixbuf::file_info(path) {
            Some((_, width, height)) => Ok(Opened::Image { width, height }),
            None => fail("No preview is available for this image format."),
        };
    }
    if mime.starts_with("text/") || TEXT_SUFFIXES.contains(&suffix.as_str()) {
        return Ok(Opened::Text);
    }
    fail("No preview is available for this file format.")
}

fn merged(mut common: Map<String, Value>, more: Value) -> Value {
    if let Value::Object(more) = more {
        common.extend(more);
    }
    Value::Object(common)
}

pub fn metadata(path: &Path) -> Outcome<Value> {
    let opened = inspect(path)?;
    let stat = std::fs::metadata(path)?;
    let info = content_type(path, "standard::content-type,time::created")?;
    let mime = info
        .content_type()
        .map(|mime| mime.to_string())
        .unwrap_or_default();
    let modified = stat.modified().map(iso_utc_of).unwrap_or_default();
    let mut file = json!({
        "sizeBytes": stat.len(),
        "modified": modified,
        "type": gio::content_type_get_description(&mime).to_string(),
    });
    if info.has_attribute("time::created") && info.attribute_uint64("time::created") > 0 {
        let created = i64::try_from(info.attribute_uint64("time::created")).unwrap_or(0);
        file["created"] = Value::String(iso_utc(created, 0));
    }
    let mut common = Map::new();
    common.insert("file".to_owned(), file);
    match opened {
        Opened::Extra => Ok(merged(common, extra::preview(path)?)),
        Opened::Database => Ok(merged(common, formats::database(path, None, 0)?)),
        Opened::Media => Ok(merged(common, formats::media(path)?)),
        Opened::Pdf(document) => {
            let pages: Vec<Value> = (0..document.n_pages())
                .map(|index| {
                    let (width, height) =
                        document.page(index).map_or((0.0, 0.0), |page| page.size());
                    json!({"width": width, "height": height})
                })
                .collect();
            common.insert("kind".to_owned(), json!("pdf"));
            common.insert("pages".to_owned(), Value::Array(pages));
            Ok(Value::Object(common))
        }
        Opened::Image {
            mut width,
            mut height,
        } => {
            if let Ok(sample) = Pixbuf::from_file_at_scale(path, 16, 16, true)
                && matches!(
                    sample.option("orientation").as_deref(),
                    Some("5" | "6" | "7" | "8")
                )
            {
                std::mem::swap(&mut width, &mut height);
            }
            let animated = suffix(path) == ".gif";
            common.insert(
                "kind".to_owned(),
                json!(if animated { "animation" } else { "image" }),
            );
            common.insert(
                "pages".to_owned(),
                json!([{"width": width, "height": height}]),
            );
            common.insert("image".to_owned(), image_info::metadata(path));
            if animated {
                common.insert("source".to_owned(), Value::String(file_uri(path)));
            }
            Ok(Value::Object(common))
        }
        Opened::Text => text_info(path, common),
    }
}

fn text_info(path: &Path, mut common: Map<String, Value>) -> Outcome<Value> {
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_TEXT_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    if data.contains(&0) {
        return fail("No text preview is available for this file.");
    }
    let truncated = data.len() > MAX_TEXT_BYTES;
    data.truncate(MAX_TEXT_BYTES);
    let mut text = String::from_utf8_lossy(&data).into_owned();
    let suffix = suffix(path);
    let format = match suffix.as_str() {
        ".md" | ".markdown" => "markdown",
        ".html" | ".htm" => "html",
        _ => "plain",
    };
    common.insert("kind".to_owned(), json!("text"));
    common.insert("truncated".to_owned(), json!(truncated));
    common.insert("format".to_owned(), json!(format));
    if format == "markdown" {
        let (body, facts, warning) = extra::frontmatter(&text);
        text = body;
        common.insert("frontmatter".to_owned(), facts);
        common.insert("frontmatterWarning".to_owned(), json!(warning));
    }
    if format == "plain"
        && suffix == ".json"
        && !truncated
        && let Ok(parsed) = serde_json::from_str::<Value>(&text)
        && let Ok(pretty) = serde_json::to_string_pretty(&parsed)
    {
        text = pretty;
    }
    if format != "plain" {
        common.insert(
            "renderedText".to_owned(),
            json!(reader_html::formatted_text(&text, format, path)),
        );
    }
    common.insert("text".to_owned(), json!(text));
    Ok(Value::Object(common))
}

/// Page `page` of a document or the picture, `requested` pixels wide, as `{"image": "data:image/png;base64,..."}`.
pub fn render(path: &Path, page: i64, requested: i64) -> Outcome<Value> {
    let opened = inspect(path)?;
    let width = requested.clamp(64, 2400);
    let pixels = match opened {
        Opened::Pdf(document) => {
            if page < 0 || page >= i64::from(document.n_pages()) {
                return fail("This page is not available.");
            }
            let Some(page) = document.page(page as i32) else {
                return fail("This page is not available.");
            };
            let (page_width, page_height) = page.size();
            if page_width <= 0.0 || page_height <= 0.0 {
                return fail("This page has no visible area.");
            }
            let scale =
                (width as f64 / page_width).min((8_000_000.0 / (page_width * page_height)).sqrt());
            let surface = cairo::ImageSurface::create(
                cairo::Format::ARgb32,
                ((page_width * scale).ceil() as i32).max(1),
                ((page_height * scale).ceil() as i32).max(1),
            )
            .map_err(|error| super::Failure::new(error.to_string()))?;
            {
                let context = cairo::Context::new(&surface)
                    .map_err(|error| super::Failure::new(error.to_string()))?;
                context.set_source_rgb(1.0, 1.0, 1.0);
                context
                    .paint()
                    .map_err(|error| super::Failure::new(error.to_string()))?;
                context.scale(scale, scale);
                page.render(&context);
            }
            let mut png = Vec::new();
            surface
                .write_to_png(&mut png)
                .map_err(|error| super::Failure::new(error.to_string()))?;
            png
        }
        Opened::Image { .. } => {
            let image = Pixbuf::from_file_at_scale(
                path,
                i32::try_from(width).unwrap_or(2400),
                i32::try_from((8_000_000 / width).min(4096)).unwrap_or(4096),
                true,
            )?;
            let image = image.apply_embedded_orientation().unwrap_or(image);
            match image.save_to_bufferv("png", &[]) {
                Ok(png) => png,
                Err(_) => return fail("The image could not be rendered."),
            }
        }
        _ => return fail("This document has no image pages."),
    };
    Ok(
        json!({"image": format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(pixels))}),
    )
}
