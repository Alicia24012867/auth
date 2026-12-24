//! The files the pages load. They are part of the program, so there is nothing to lose beside it.

use std::{collections::HashMap, sync::LazyLock};

use axum::{
    extract::{Path, RawQuery},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::secrets;

struct Asset {
    body: &'static [u8],
    kind: &'static str,
    /// Of what is in it.
    hash: String,
}

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_bytes!(concat!("../../public/", $name)).as_slice())),*]
    };
}

static ASSETS: LazyLock<HashMap<&'static str, Asset>> = LazyLock::new(|| {
    let mut assets = HashMap::new();
    let files = files![
        "auth.js",
        "beyond-day.avif",
        "beyond-day.webp",
        "beyond-night.avif",
        "beyond-night.webp",
        "door-day.avif",
        "door-day.webp",
        "door-night.avif",
        "door-night.webp",
        "favicon.svg",
        "fonts/noto-sans-ext.woff2",
        "fonts/noto-sans-quotes.woff2",
        "fonts/noto-sans.woff2",
        "fonts/playfair-italic-ext.woff2",
        "fonts/playfair-italic.woff2",
        "islands-day.avif",
        "islands-day.webp",
        "islands-night.avif",
        "islands-night.webp",
        "leaf-day.avif",
        "leaf-day.webp",
        "leaf-night.avif",
        "leaf-night.webp",
        // Style sheets come last, since they name the files above.
        "style.css",
    ];
    for (name, mut body) in files {
        let kind = match name.rsplit('.').next() {
            Some("css") => {
                body = lasting_urls(&assets, body);
                "text/css; charset=utf-8"
            }
            Some("js") => "text/javascript; charset=utf-8",
            Some("svg") => "image/svg+xml",
            Some("avif") => "image/avif",
            Some("webp") => "image/webp",
            _ => "font/woff2",
        };
        assets.insert(name, Asset { body, kind, hash: hash(body) });
    }
    assets
});

fn hash(body: &[u8]) -> String {
    let mut hash = secrets::encode(secrets::hash_of(body));
    hash.truncate(16);
    hash
}

/// A style sheet whose addresses last, as `lasting` makes them.
fn lasting_urls(assets: &HashMap<&'static str, Asset>, css: &'static [u8]) -> &'static [u8] {
    let css = std::str::from_utf8(css).expect("style sheets are text");
    let mut parts = css.split("url('/static/");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (name, rest) = part.split_once('\'').expect("an address in a style sheet ends");
        let hash = &assets.get(name).unwrap_or_else(|| panic!("no /static/{name}")).hash;
        out += &format!("url('/static/{name}?v={hash}'{rest}");
    }
    // Once in the life of the program.
    out.leak().as_bytes()
}

/// The address of a file, with a hash of what is in it. A browser keeps what it loads from there
/// for good and never asks again: when the file changes, so does its address.
pub fn lasting(name: &str) -> String {
    let asset = ASSETS.get(name).unwrap_or_else(|| panic!("no /static/{name}"));
    format!("/static/{name}?v={}", asset.hash)
}

pub async fn file(
    Path(name): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let Some(asset) = ASSETS.get(name.as_str()) else {
        return (StatusCode::NOT_FOUND, "There is no such file.\n").into_response();
    };
    // A page from before an update asks for what is no longer there. It gets what there is now,
    // but not to keep under that address.
    let lasts = query.is_some_and(|query| query.strip_prefix("v=") == Some(&asset.hash));
    let keep = if lasts { "public, max-age=31536000, immutable" } else { "no-cache" };
    let tag = format!("\"{}\"", asset.hash);
    let known = headers.get(header::IF_NONE_MATCH).is_some_and(|sent| sent == tag.as_str());
    let about =
        [(header::CONTENT_TYPE, asset.kind), (header::CACHE_CONTROL, keep), (header::ETAG, &tag)];
    if known {
        return (StatusCode::NOT_MODIFIED, about).into_response();
    }
    (about, asset.body).into_response()
}
