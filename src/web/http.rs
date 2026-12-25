//! What every page needs of HTTP: forms, cookies, and answers when something is wrong.

use std::{collections::HashMap, convert::Infallible};

use axum::{
    body::Bytes,
    extract::{FromRequest, FromRequestParts, Request},
    http::{HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use serde_json::Value;

use super::visitor::{STAYS_OUT, cookie_name};
use crate::{config::Config, devices::Keep};

/// Why a request isn't answered as asked.
#[derive(Debug)]
pub enum Failure {
    /// Something to tell the person.
    Say(StatusCode, String),
    /// What is wrong with one field of a form, by its name.
    Field(&'static str, String),
    /// They are sent elsewhere, such as to sign in first.
    Go(String),
    /// Something is wrong with the service itself. The log says what, the page doesn't.
    Broken(anyhow::Error),
}

impl Failure {
    pub fn say(status: StatusCode, message: impl Into<String>) -> Failure {
        Failure::Say(status, message.into())
    }

    pub fn bad(message: impl Into<String>) -> Failure {
        Failure::say(StatusCode::BAD_REQUEST, message)
    }

    pub fn missing(what: &str) -> Failure {
        Failure::say(StatusCode::NOT_FOUND, format!("There is no such {what}."))
    }
}

impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(error: E) -> Failure {
        Failure::Broken(error.into())
    }
}

pub type Answer = Result<Response, Failure>;

/// Left on an answer for the outermost layer (web/mod.rs), which knows whether to put it on a page
/// or hand it to a script.
#[derive(Clone, Serialize)]
pub struct Trouble {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<&'static str>,
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let (status, field, error) = match self {
            Failure::Go(place) => return go(&place),
            Failure::Say(status, message) => (status, None, message),
            Failure::Field(name, message) => (StatusCode::BAD_REQUEST, Some(name), message),
            Failure::Broken(error) => {
                eprintln!("error: {error:?}");
                let message = "Something went wrong here. Please try again.";
                (StatusCode::INTERNAL_SERVER_ERROR, None, message.into())
            }
        };
        let mut answer = status.into_response();
        answer.extensions_mut().insert(Trouble { error, field });
        answer
    }
}

/// To another address, which is fetched with GET whatever this request was.
pub fn go(place: &str) -> Response {
    match HeaderValue::from_str(place) {
        Ok(place) => (StatusCode::SEE_OTHER, [(header::LOCATION, place)]).into_response(),
        Err(_) => Failure::bad("That address can’t be opened.").into_response(),
    }
}

/// Hands a browser a cookie that no script sees, and no other host unless they share it.
pub fn cookie(config: &Config, name: &str, keep: &Keep) -> HeaderValue {
    let mut line =
        format!("{}={}; Path=/; HttpOnly; SameSite=Lax", cookie_name(config, name), keep.value);
    if let Some(seconds) = keep.max_age {
        line += &format!("; Max-Age={seconds}");
    }
    if config.secure() {
        line += "; Secure";
    }
    if name == STAYS_OUT {
        line += &format!("; Domain={}", config.rp_id);
    }
    HeaderValue::from_str(&line).expect("cookies here are plain letters")
}

pub fn no_cookie(config: &Config, name: &str) -> HeaderValue {
    cookie(config, name, &Keep { value: String::new(), max_age: Some(0) })
}

pub fn with_cookie(mut answer: Response, line: HeaderValue) -> Response {
    answer.headers_mut().append(header::SET_COOKIE, line);
    answer
}

/// The fields of a form or an address, each by its name.
#[derive(Debug, Default)]
pub struct Fields(HashMap<String, Vec<String>>);

impl Fields {
    pub fn read(text: &[u8]) -> Fields {
        let mut fields: HashMap<String, Vec<String>> = HashMap::new();
        for (name, value) in form_urlencoded::parse(text) {
            fields.entry(name.into_owned()).or_default().push(value.into_owned());
        }
        Fields(fields)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name)?.first().map(String::as_str)
    }

    /// A field with something in it, without the spaces around it.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.get(name).map(str::trim).filter(|value| !value.is_empty())
    }

    pub fn all(&self, name: &str) -> &[String] {
        self.0.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// All of it, for an address.
    pub fn query(&self) -> String {
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (name, values) in &self.0 {
            query.extend_pairs(values.iter().map(|value| (name, value)));
        }
        query.finish()
    }

    /// A name that comes more than once, which OAuth doesn't allow.
    pub fn repeated(&self) -> Option<&str> {
        self.0.iter().find(|(_, values)| values.len() > 1).map(|(name, _)| name.as_str())
    }
}

/// What an address says behind its question mark.
pub struct Query(pub Fields);

impl<S: Sync> FromRequestParts<S> for Query {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Query, Infallible> {
        Ok(Query(Fields::read(parts.uri.query().unwrap_or_default().as_bytes())))
    }
}

async fn body<S: Send + Sync>(request: Request, state: &S) -> Result<Bytes, Failure> {
    Bytes::from_request(request, state)
        .await
        .map_err(|error| Failure::say(error.status(), "That was more than a page here sends."))
}

/// A form that was sent.
pub struct Form(pub Fields);

impl<S: Send + Sync> FromRequest<S> for Form {
    type Rejection = Failure;

    async fn from_request(request: Request, state: &S) -> Result<Form, Failure> {
        Ok(Form(Fields::read(&body(request, state).await?)))
    }
}

/// A browser's answer about a passkey, which the pages' script sends.
pub struct Signed {
    /// The id under which it was asked.
    pub asked: String,
    pub answer: Value,
    /// Where to go afterwards.
    pub next: Option<String>,
}

impl<S: Send + Sync> FromRequest<S> for Signed {
    type Rejection = Failure;

    async fn from_request(request: Request, state: &S) -> Result<Signed, Failure> {
        let mut sent: Value = serde_json::from_slice(&body(request, state).await?)
            .map_err(|_| Failure::bad("That was not what this page sends."))?;
        let mut take = |name| sent.get_mut(name).map(Value::take).unwrap_or_default();
        let text = |value: Value| value.as_str().map(str::to_owned);
        Ok(Signed {
            asked: text(take("asked")).unwrap_or_default(),
            answer: take("answer"),
            next: text(take("next")),
        })
    }
}

/// Whether an address stays on the host that leads to it.
pub fn is_local_path(path: &str) -> bool {
    // Browsers drop tabs and line breaks from addresses, so "/<tab>/evil.example" would become
    // "//evil.example", another site: no control characters at all, and no second slash.
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.starts_with("/\\")
        && path.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Only paths on this service may follow a sign-in; anything else goes to the account page.
pub fn local_path(value: Option<&str>) -> &str {
    value.filter(|path| is_local_path(path)).unwrap_or("/account")
}

pub fn escape(text: &str) -> String {
    form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_leads_only_to_pages_here() {
        for elsewhere in [
            "//evil.example/",
            "/\\evil.example",
            "https://evil.example/",
            "javascript:alert(1)",
            "/\t/evil.example",
            "/\n/evil.example",
            "/a\r\nSet-Cookie: x=y",
            "",
        ] {
            assert_eq!(local_path(Some(elsewhere)), "/account", "{elsewhere:?}");
        }
        assert_eq!(local_path(None), "/account");
        assert_eq!(local_path(Some("/auth?client_id=blog&x=%2F")), "/auth?client_id=blog&x=%2F");
    }
}
