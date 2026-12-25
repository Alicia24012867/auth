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

macro_rules! file {
    ($name:literal) => {
        include_bytes!(concat!("../../public/", $name)).as_slice()
    };
}

static ASSETS: LazyLock<HashMap<&'static str, Asset>> = LazyLock::new(|| {
    let files = [
        ("auth.js", "text/javascript; charset=utf-8", file!("auth.js")),
        ("favicon.svg", "image/svg+xml", file!("favicon.svg")),
        ("style.css", "text/css; charset=utf-8", file!("style.css")),
    ];
    files.map(|(name, kind, body)| (name, Asset { body, kind, hash: hash(body) })).into()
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
    (about, asset.body).into_response()
}
