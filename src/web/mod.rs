//! The pages, and what keeps them safe.
//!
//! - signin.rs: signing in and out, one-time links, and the way back to an application.
//! - account.rs: where everyone looks after how they sign in, and where.
//! - admin.rs: people, links, groups, applications, networks and what happened.
//! - visitor.rs: who is asking. http.rs: forms, cookies and failures. assets.rs: style and script.

pub mod account;
pub mod admin;
pub mod assets;
pub mod http;
pub mod signin;
pub mod visitor;

use std::{net::SocketAddr, time::Duration};

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::json;
use tokio::net::TcpListener;
use tower::ServiceExt;
use url::Url;

use crate::{
    Auth, Service, apps,
    devices::{self, Proof, SignedIn},
    events::{self, Note},
    oidc, pages, people, sites,
    web::{
        http::{Failure, Trouble},
        visitor::Visitor,
    },
};

/// Who is here, and the cookie to hand them if they were signed in just now.
#[derive(Default)]
pub struct Entered {
    pub signed_in: Option<SignedIn>,
    pub cookie: Option<HeaderValue>,
}

/// Who opens this page. Someone from a trusted network, who isn't signed in, is signed in as the
/// person whom the administrator chose for that.
pub fn enter(auth: &Service, visitor: &Visitor) -> Result<Entered> {
    let signed_in = auth.db.with(|db| devices::current(db, visitor))?;
    if signed_in.is_some() || !visitor.opens_page || visitor.stays_out {
        return Ok(Entered { signed_in, cookie: None });
    }
    enter_by_network(auth, visitor)
}

/// Whom the network this visitor comes from may sign in.
pub fn network_person(auth: &Service, visitor: &Visitor) -> Result<Option<people::Person>> {
    if visitor.network.is_none() {
        return Ok(None);
    }
    auth.db.with(|db| match devices::network_person(db)? {
        Some(id) => people::active(db, &id),
        None => Ok(None),
    })
}

pub fn enter_by_network(auth: &Service, visitor: &Visitor) -> Result<Entered> {
    let Some(person) = network_person(auth, visitor)? else { return Ok(Entered::default()) };
    let keep = devices::sign_in(auth, visitor, &person, Proof::Network, false)?;
    let known = Visitor { device: Some(keep.value.clone()), ..visitor.clone() };
    let signed_in = auth.db.with(|db| {
        let detail = visitor.network.as_deref();
        let note = Note { person: Some(&person.id), detail, visitor: Some(visitor), actor: None };
        events::log(db, "network", &note)?;
        devices::current(db, &known)
    })?;
    Ok(Entered { signed_in, cookie: Some(http::cookie(&auth.config, visitor::DEVICE, &keep)) })
}

/// Each host is answered by the routes that are its own: a site's (sites/), or this service's.
pub fn router(auth: Auth) -> Router {
    let (service, sites) = (service(auth.clone()), sites::router(auth.clone()));
    Router::new().fallback(async move |mut request: Request| {
        let host = request.headers().get(header::HOST).and_then(|host| host.to_str().ok());
        let site = auth.config.sites.iter().find(|site| Some(site.host()) == host);
        let Some(site) = site else { return service.oneshot(request).await };
        request.extensions_mut().insert(site.clone());
        sites.oneshot(request).await
    })
}

fn service(auth: Auth) -> Router {
    let pages = signin::routes()
        .merge(account::routes())
        .merge(admin::routes(auth.clone()))
        .layer(from_fn_with_state(auth.clone(), own_pages_only));
    Router::new()
        .merge(pages)
        .merge(oidc::routes())
        .route("/static/{*file}", get(assets::file))
        .fallback(async || Failure::missing("page"))
        .method_not_allowed_fallback(async || {
            Failure::say(StatusCode::METHOD_NOT_ALLOWED, "This page can’t do that.")
        })
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(from_fn_with_state(auth.clone(), guard))
        .with_state(auth)
}

/// On every address of this machine, where Caddy or a browser may ask for it.
pub async fn listen(port: u16) -> Result<TcpListener> {
    let listener = match TcpListener::bind(("::", port)).await {
        Ok(listener) => Ok(listener),
        // Where there is no IPv6.
        Err(_) => TcpListener::bind(("0.0.0.0", port)).await,
    };
    listener.with_context(|| format!("can't listen on port {port}"))
}

/// Answers on `listener` until `stop`, and then finishes what is under way.
pub async fn serve(
    auth: Auth,
    listener: TcpListener,
    stop: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let (stopping, stopped) = tokio::sync::oneshot::channel();
    let service = router(auth).into_make_service_with_connect_info::<SocketAddr>();
    let serving = axum::serve(listener, service).with_graceful_shutdown(async {
        stop.await;
        let _ = stopping.send(());
    });
    // Caddy keeps its connections open, which isn't worth waiting for.
    let long_enough = async {
        let _ = stopped.await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    tokio::select! {
        done = serving => Ok(done?),
        () = long_enough => Ok(()),
    }
}

/// Whether a request that changes something comes from a page of `origin`, where it is sent to.
/// Browsers name the page's origin with every POST, and another site's form or script can't pass
/// for this one.
pub fn is_from(origin: &str, headers: &HeaderMap) -> bool {
    let sent = |name| headers.get(name).map(|value| value.to_str().unwrap_or_default());
    if let Some(sent) = sent("origin") {
        return sent == origin;
    }
    if let Some(site) = sent("sec-fetch-site") {
        return site == "same-origin";
    }
    let referer = sent("referer").and_then(|referer| Url::parse(referer).ok());
    referer.is_some_and(|referer| referer.origin().ascii_serialization() == origin)
}

async fn own_pages_only(State(auth): State<Auth>, request: Request, next: Next) -> Response {
    let changes = !matches!(*request.method(), Method::GET | Method::HEAD);
    if changes && !is_from(&auth.config.issuer, request.headers()) {
        let message = "This request came from another site.";
        return Failure::say(StatusCode::FORBIDDEN, message).into_response();
    }
    next.run(request).await
}

/// The answer, unless it takes longer than anything here does, password hashing in a queue
/// included.
pub async fn patiently(answer: impl Future<Output = Response>) -> Response {
    const PATIENCE: Duration = Duration::from_secs(30);
    tokio::time::timeout(PATIENCE, answer).await.unwrap_or_else(|_| {
        Failure::say(StatusCode::SERVICE_UNAVAILABLE, "That took too long. Please try again.")
            .into_response()
    })
}

/// Around every request: only for this host, not for too long, and answered in the way it asks,
/// with what tells browsers to be careful.
async fn guard(
    State(auth): State<Auth>,
    visitor: Visitor,
    request: Request,
    next: Next,
) -> Response {
    // Every address here is made from the issuer, so nothing is said of another host. The check
    // of the container's health comes to an address of its own.
    let host = request.headers().get(header::HOST).and_then(|host| host.to_str().ok());
    let mine = auth.config.issuer.split_once("://").map(|(_, host)| host);
    if host != mine && request.uri().path() != "/healthz" {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    }
    let mut answer = patiently(next.run(request)).await;
    if let Some(trouble) = answer.extensions_mut().remove::<Trouble>() {
        let status = answer.status();
        answer = if visitor.wants_json {
            (status, Json(trouble)).into_response()
        } else {
            (status, pages::trouble(&trouble.error).show(&auth.config)).into_response()
        };
    } else if visitor.wants_json && answer.status() == StatusCode::SEE_OTHER {
        // A script asked, which takes the person there itself.
        let place = answer.headers_mut().remove(header::LOCATION);
        let place = place.as_ref().and_then(|place| place.to_str().ok()).unwrap_or("/");
        let mut said = Json(json!({ "redirect": place })).into_response();
        for cookie in answer.headers().get_all(header::SET_COOKIE) {
            said.headers_mut().append(header::SET_COOKIE, cookie.clone());
        }
        answer = said;
    }
    protect(&auth, &mut answer);
    answer
}

fn protect(auth: &Service, answer: &mut Response) {
    let headers = answer.headers_mut();
    let mut set = |name, value: &str| {
        if let Ok(value) = HeaderValue::from_str(value) {
            headers.entry(name).or_insert(value);
        }
    };
    set("cache-control", "no-store");
    set("x-content-type-options", "nosniff");
    set("referrer-policy", "same-origin");
    set("x-frame-options", "DENY");
    set("cross-origin-opener-policy", "same-origin");
    set("cross-origin-resource-policy", "same-origin");
    set("permissions-policy", PERMISSIONS);
    // A form here may end in a redirect to an application, which browsers check against this.
    let targets = auth.db.with(apps::origins).unwrap_or_default();
    set("content-security-policy", format!("{POLICY}; form-action 'self' {targets}").trim_end());
}

const PERMISSIONS: &str = "publickey-credentials-create=(self), publickey-credentials-get=(self), \
    clipboard-write=(self), camera=(), microphone=(), geolocation=(), payment=(), usb=()";

const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    img-src 'self'; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'";
