//! What a site shows only to some: its locked documents, with their pictures and attachments.
//!
//! Every build of the site puts them into a folder that no one but this service reads:
//!
//! - manifest.json: the levels, the lowest first; every page, a locked one with its level and its
//!   document; every file, with its type and its level.
//! - documents/, files/: the documents and the files themselves.
//!
//! A level is open to the group of the same name, to the groups of the levels above it, and to
//! administrators. The levels are no one else's business, so nothing here names them.

use std::{collections::HashMap, fs, path::PathBuf};

use anyhow::{Context, Result};
use axum::{
    Extension,
    body::Body,
    extract::{Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use super::reader;
use crate::{
    Auth, Service,
    config::Site,
    people::Person,
    web::{
        http::{Answer, Failure, Query},
        visitor::Visitor,
    },
};

#[derive(Deserialize)]
struct Manifest {
    levels: Vec<String>,
    pages: Vec<Page>,
    files: HashMap<String, File>,
}

#[derive(Deserialize)]
struct Page {
    path: String,
    /// Only a locked page has a level and a document.
    level: Option<String>,
    document: Option<String>,
}

#[derive(Deserialize)]
struct File {
    r#type: String,
    level: String,
}

struct Bundle {
    folder: PathBuf,
    manifest: Manifest,
}

impl Bundle {
    /// The site's folder as it is now. What `documents` names may be a link that a new release of
    /// the site moves, so all that one request reads comes from the folder behind it.
    fn of(site: &Site) -> Result<Bundle> {
        let read = || -> Result<Bundle> {
            let folder = site.documents.canonicalize()?;
            let manifest = serde_json::from_slice(&fs::read(folder.join("manifest.json"))?)?;
            Ok(Bundle { folder, manifest })
        };
        read().with_context(|| format!("the documents of {}", site.origin))
    }

    fn is_open(&self, level: &str, reader: &Person) -> bool {
        let mut from_there_up = self.manifest.levels.iter().skip_while(|known| *known != level);
        reader.is_admin() || from_there_up.any(|level| reader.groups.contains(level))
    }
}

/// Whoever asks for a document has to be someone.
fn someone(auth: &Service, site: &Site, visitor: &Visitor) -> Result<Person, Failure> {
    let reader = reader(auth, site, visitor)?;
    reader.ok_or_else(|| Failure::say(StatusCode::UNAUTHORIZED, "Sign in to read this."))
}

const NOT_FOR_THEM: &str = "This is for other readers.";

pub async fn document(
    State(auth): State<Auth>,
    Extension(site): Extension<Site>,
    visitor: Visitor,
    Query(asked): Query,
) -> Answer {
    let reader = someone(&auth, &site, &visitor)?;
    let Some(path) = asked.get("path").filter(|path| path.starts_with('/')) else {
        return Err(Failure::bad("The path of a page is missing."));
    };
    let bundle = Bundle::of(&site)?;
    let page = bundle.manifest.pages.iter().find(|page| page.path == path);
    let locked = page.and_then(|page| page.level.as_ref().zip(page.document.as_ref()));
    let Some((level, document)) = locked else { return Err(Failure::missing("document")) };
    if !bundle.is_open(level, &reader) {
        return Err(Failure::say(StatusCode::FORBIDDEN, NOT_FOR_THEM));
    }
    let text = fs::read(bundle.folder.join(document)).context("a document of the manifest")?;
    Ok(([(header::CONTENT_TYPE, "application/json")], text).into_response())
}

pub async fn file(
    State(auth): State<Auth>,
    Extension(site): Extension<Site>,
    visitor: Visitor,
    Path(name): Path<String>,
    request: Request,
) -> Answer {
    let reader = someone(&auth, &site, &visitor)?;
    let bundle = Bundle::of(&site)?;
    // Only what the manifest names is looked for, so no name leads out of the folder.
    let Some(file) = bundle.manifest.files.get(&name) else {
        return Err(Failure::missing("file"));
    };
    if !bundle.is_open(&file.level, &reader) {
        return Err(Failure::say(StatusCode::FORBIDDEN, NOT_FOR_THEM));
    }
    let at = bundle.folder.join("files").join(&name);
    // It also answers for a part of a file, without which Safari plays no sound and no film.
    let sending = ServeFile::new_with_mime(at, &file.r#type.parse()?).oneshot(request);
    let mut answer: Response = sending.await?.map(Body::new);
    let headers = answer.headers_mut();
    // A browser keeps it, but asks each time whether it is still this reader's.
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    if ["html", "xml"].iter().any(|kind| file.r#type.contains(kind)) {
        // Opened by itself, a page or a drawing is one of the site's, and could run scripts there.
        let policy = "default-src 'none'; style-src 'unsafe-inline'; sandbox";
        headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(policy));
    }
    Ok(answer)
}
