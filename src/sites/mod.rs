//! Websites without a server of their own, such as blog.nymphilia.com. This service does for them
//! what a server would do about signing in: Caddy hands it what they ask for under /api/auth/,
//! /api/me and /api/private/, on their own addresses (deploy/auth.caddy).
//!
//! A site is an application like any other. Whoever signs in is sent to /auth and comes back with a
//! code, which is traded in right here for a session, a cookie of the site. The session hangs on
//! the device and the person, as everything does that applications hold, and ends with them.
//!
//! - documents.rs: what a site shows only to some.

mod documents;

use anyhow::Result;
use axum::{
    Extension, Json, Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    Auth, Service,
    apps::{self, App, Settings},
    config::Site,
    db::{HOUR, YEAR, now},
    devices::{self, Keep, SignedIn},
    oidc::token::{self, Grant, Trade},
    people::Person,
    secrets,
    web::{
        self,
        http::{
            Answer, Failure, Query, Trouble, cookie, escape, go, is_local_path, no_cookie,
            with_cookie,
        },
        signin::end_device,
        visitor::{SESSION, SIGNING_IN, STAYS_OUT, Visitor},
    },
};

const CALLBACK: &str = "/api/auth/callback";

/// Makes each site the application that it is, and forgets those that aren't there any more.
pub fn register(db: &Connection, sites: &[Site]) -> Result<()> {
    for app in apps::list(db)? {
        if app.settings.site && !sites.iter().any(|site| site.host() == app.id) {
            apps::delete(db, &app.id)?;
        }
    }
    for site in sites {
        let settings = Settings {
            name: site.host().into(),
            redirect_uris: vec![site.url(CALLBACK)],
            post_logout_redirect_uris: vec![site.url("/")],
            confidential: true,
            site: true,
            ..Settings::default()
        };
        // No one hears its secret, so its codes are of no use anywhere but here.
        apps::save(db, &App { id: site.host().into(), settings }, false)?;
    }
    Ok(())
}

/// What is answered on the host of a site. The outermost router (web/mod.rs) says which one it is.
pub fn router(auth: Auth) -> Router {
    Router::new()
        .route("/api/auth/login", get(sign_in))
        .route(CALLBACK, get(come_back))
        .route("/api/auth/logout", post(sign_out))
        .route("/api/me", get(me))
        .route("/api/private/document", get(documents::document))
        .route("/api/private/files/{name}", get(documents::file))
        .fallback(async || Failure::missing("address"))
        .method_not_allowed_fallback(async || {
            Failure::say(StatusCode::METHOD_NOT_ALLOWED, "This address can’t do that.")
        })
        .layer(from_fn(guard))
        .with_state(auth)
}

/// Around every request. What is wrong is said as the scripts of a site read it.
async fn guard(request: Request, next: Next) -> Response {
    let mut answer = web::patiently(next.run(request)).await;
    if let Some(trouble) = answer.extensions_mut().remove::<Trouble>() {
        let status = answer.status();
        let error = match status {
            StatusCode::UNAUTHORIZED => "unauthorized",
            StatusCode::FORBIDDEN => "forbidden",
            StatusCode::NOT_FOUND => "not_found",
            status if status.is_client_error() => "bad_request",
            _ => "server_error",
        };
        let said = json!({ "error": error, "message": trouble.error });
        answer = (status, Json(said)).into_response();
    }
    for (name, value) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        answer.headers_mut().entry(name).or_insert(HeaderValue::from_static(value));
    }
    answer
}

/// A sign-in under way. It goes to /auth and comes back as the `state` of the request, sealed.
#[derive(Serialize, Deserialize)]
struct Way {
    /// The page of the site where it leads.
    next: String,
    nonce: String,
    /// The hash of the mark that the browser got where it began.
    browser: String,
    /// It has come back to another browser once already.
    again: bool,
}

impl Way {
    fn seal(auth: &Service, site: &Site, text: &str) -> String {
        secrets::seal(&auth.keys.seal, &format!("way\n{}\n{text}", site.origin))
    }

    fn state(&self, auth: &Service, site: &Site) -> Result<String> {
        let text = secrets::encode(serde_json::to_vec(self)?);
        let seal = Way::seal(auth, site, &text);
        Ok(format!("{text}.{seal}"))
    }

    /// The one that a `state` holds, if it began here.
    fn read(auth: &Service, site: &Site, state: &str) -> Option<Way> {
        let (text, seal) = state.split_once('.')?;
        let genuine = secrets::same(seal, Way::seal(auth, site, text));
        genuine.then(|| serde_json::from_slice(&secrets::decode(text)?).ok())?
    }

    /// What shows, once it comes back, that it is the same one. Only this service can make it, and
    /// only for the browser with the mark.
    fn verifier(&self, auth: &Service, mark: &str) -> String {
        secrets::seal(&auth.keys.seal, &format!("verifier\n{mark}\n{}", self.nonce))
    }
}

/// The mark of a browser where a sign-in began.
fn mark(visitor: &Visitor) -> Option<&str> {
    let mark = visitor.signing_in.as_deref()?;
    secrets::decode(mark).filter(|bytes| bytes.len() == 32).map(|_| mark)
}

fn hash_of(mark: &str) -> String {
    secrets::encode(secrets::hash(mark))
}

/// Sends someone to sign in, and to `next` afterwards.
fn begin(
    auth: &Service,
    site: &Site,
    visitor: &Visitor,
    next: &str,
    again: bool,
) -> Result<Response> {
    // Several pages of a browser may do this at once, so one that has a mark keeps it.
    let mark = mark(visitor).map_or_else(|| secrets::random(32), str::to_owned);
    let way = Way { next: next.into(), nonce: secrets::random(16), browser: hash_of(&mark), again };
    let challenge = secrets::encode(secrets::hash(&way.verifier(auth, &mark)));
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", site.host())
        .append_pair("redirect_uri", &site.url(CALLBACK))
        .append_pair("response_type", "code")
        .append_pair("scope", "openid profile groups")
        .append_pair("state", &way.state(auth, site)?)
        .append_pair("nonce", &way.nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .finish();
    let answer = go(&auth.config.url(&format!("/auth?{query}")));
    let keep = Keep { value: mark, max_age: Some(HOUR) };
    Ok(with_cookie(answer, cookie(&auth.config, SIGNING_IN, &keep)))
}

async fn sign_in(
    State(auth): State<Auth>,
    Extension(site): Extension<Site>,
    visitor: Visitor,
    Query(way): Query,
) -> Answer {
    let next = way.get("next").filter(|next| is_local_path(next)).unwrap_or("/");
    Ok(begin(&auth, &site, &visitor, next, false)?)
}

async fn come_back(
    State(auth): State<Auth>,
    Extension(site): Extension<Site>,
    visitor: Visitor,
    Query(sent): Query,
) -> Answer {
    let Some(way) = sent.get("state").and_then(|state| Way::read(&auth, &site, state)) else {
        return Err(Failure::bad("This sign-in didn’t begin here."));
    };
    let Some(mark) = mark(&visitor).filter(|mark| secrets::same(hash_of(mark), &way.browser))
    else {
        // It began in another browser, such as WeChat's, or too long ago. So it begins anew in this
        // one, which takes no more than a moment by now, but only once: perhaps this one keeps no
        // cookies at all.
        if way.again {
            return Ok(go(&way.next));
        }
        return Ok(begin(&auth, &site, &visitor, &way.next, true)?);
    };
    // Without a code, they would rather not sign in.
    let kept = match sent.get("code") {
        Some(code) => {
            let verifier = way.verifier(&auth, mark);
            let trade = Trade {
                app_id: site.host(),
                code,
                redirect_uri: &site.url(CALLBACK),
                verifier: &verifier,
                by_browser: true,
            };
            // Always the same for one code, so a browser that comes twice may go by either answer.
            let token = secrets::seal(&auth.keys.seal, &format!("session\n{verifier}\n{code}"));
            auth.db.change(|db| {
                let grant = token::redeem(db, &trade)?;
                let grant = grant.filter(|grant| grant.nonce.as_ref() == Some(&way.nonce));
                grant.map(|grant| open(db, &grant, token)).transpose()
            })?
        }
        None => None,
    };
    let mut answer = go(&way.next);
    if let Some(keep) = kept {
        answer = with_cookie(answer, cookie(&auth.config, SESSION, &keep));
        if visitor.stays_out {
            answer = with_cookie(answer, no_cookie(&auth.config, STAYS_OUT));
        }
    }
    Ok(answer)
}

/// Begins a session, in place of the one before in the same browser.
fn open(db: &Connection, grant: &Grant, token: String) -> Result<Keep> {
    db.execute("DELETE FROM tokens WHERE sid = ? AND kind = 'site'", [&grant.sid])?;
    token::save(db, &token, "site", grant, YEAR)?;
    Ok(Keep::lasting(token, grant.until - now()))
}

/// Who is signed in on the site in this browser.
fn session(db: &Connection, site: &Site, visitor: &Visitor) -> Result<Option<SignedIn>> {
    let Some(token) = &visitor.session else { return Ok(None) };
    let id: Option<String> = db
        .query_row(
            "SELECT s.device_id FROM tokens t JOIN app_sessions s ON s.sid = t.sid
             WHERE t.hash = ? AND t.kind = 'site' AND t.expires_at > ? AND s.app_id = ?",
            params![secrets::hash(token), now(), site.host()],
            |row| row.get(0),
        )
        .optional()?;
    let Some(id) = id else { return Ok(None) };
    match devices::find(db, &id)? {
        Some(device) => devices::still(db, visitor, device),
        None => Ok(None),
    }
}

/// Who reads the site. In a trusted network that is the person chosen for it, whoever else isn't
/// signed in, as long as the site's own pages ask.
fn reader(auth: &Service, site: &Site, visitor: &Visitor) -> Result<Option<Person>> {
    if let Some(here) = auth.db.with(|db| session(db, site, visitor))? {
        return Ok(Some(here.person));
    }
    if visitor.stays_out || !visitor.from_same_origin {
        return Ok(None);
    }
    web::network_person(auth, visitor)
}

async fn me(
    State(auth): State<Auth>,
    Extension(site): Extension<Site>,
    visitor: Visitor,
) -> Answer {
    let Some(person) = reader(&auth, &site, &visitor)? else {
        return Ok(Json(json!({ "user": null })).into_response());
    };
    let mut answer = Json(json!({ "user": {
        "id": person.id,
        "name": person.name,
        "groups": person.groups,
        "admin": person.is_admin(),
    }}))
    .into_response();
    // Caddy asks here on behalf of a server of the site's, and hands these on to it.
    for (name, value) in [
        ("x-reader-id", person.id),
        ("x-reader-name", escape(&person.name).replace('+', "%20")),
        ("x-reader-groups", person.groups.join(",")),
    ] {
        answer.headers_mut().insert(HeaderName::from_static(name), HeaderValue::try_from(value)?);
    }
    Ok(answer)
}

/// Signs this browser out of the site and of everything else. A session of the site alone would
/// come back at the next press of a button, for whoever sits there then.
async fn sign_out(
    State(auth): State<Auth>,
    Extension(site): Extension<Site>,
    visitor: Visitor,
    headers: HeaderMap,
) -> Answer {
    if !web::is_from(&site.origin, &headers) {
        let message = "This request came from another site.";
        return Err(Failure::say(StatusCode::FORBIDDEN, message));
    }
    if let Some(here) = auth.db.with(|db| session(db, &site, &visitor))? {
        end_device(&auth, &visitor, &here)?;
    }
    // The way there makes the browser forget it at this service's own address too.
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", site.host())
        .append_pair("post_logout_redirect_uri", &site.url("/"))
        .finish();
    let redirect = auth.config.url(&format!("/session/end?{query}"));
    let answer = Json(json!({ "redirect": redirect })).into_response();
    let answer = with_cookie(answer, no_cookie(&auth.config, SESSION));
    Ok(with_cookie(answer, cookie(&auth.config, STAYS_OUT, &web::signin::stays_out())))
}
