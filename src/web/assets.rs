//! The files the pages load. They are part of the program, so there is nothing to lose beside it.

use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

use axum::{
    extract::{Path, RawQuery},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::secrets;

struct Asset {
    body: Cow<'static, [u8]>,
    kind: &'static str,
    /// Of what is in it.
    hash: String,
}

macro_rules! file {
    ($name:literal) => {
        include_bytes!(concat!("../../public/", $name)).as_slice()
    };
}

static ASSETS: LazyLock<HashMap<&'static str, Asset>> = LazyLock::new(|| {
    let font = file!("playfair-italic.woff2");
    let font_hash = hash(font);
    let style = include_str!("../../public/style.css")
        .replace("playfair-italic.woff2", &format!("playfair-italic.woff2?v={font_hash}"));
    let files = [
        ("auth.js", "text/javascript; charset=utf-8", Cow::Borrowed(file!("auth.js"))),
        ("favicon.svg", "image/svg+xml", Cow::Borrowed(file!("favicon.svg"))),
        ("playfair-italic.woff2", "font/woff2", Cow::Borrowed(font)),
        ("style.css", "text/css; charset=utf-8", Cow::Owned(style.into_bytes())),
    ];
    files
        .map(|(name, kind, body)| {
            let hash = hash(&body);
            (name, Asset { body, kind, hash })
        })
        .into()
});

fn hash(body: &[u8]) -> String {
    let mut hash = secrets::encode(secrets::hash_of(body));
    hash.truncate(16);
    hash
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
    (about, asset.body.as_ref()).into_response()
}
