//! An application sends someone here to sign in, and they go back to it with a code.

use anyhow::Result;
use axum::{extract::State, http::Uri, response::Response};
use rusqlite::params;
use url::Url;

use super::SCOPES;
use crate::{
    Auth, Service,
    apps::{self, App},
    db::{HOUR, MINUTE, now},
    devices::{Proof, SignedIn},
    events::{self, Note},
    secrets,
    web::{
        self,
        http::{Answer, Failure, Fields, Form, escape, go},
        visitor::Visitor,
    },
};

/// An application's request, once it is known to come from one of ours and to lead back there.
/// Until then nothing may be sent to the address it names.
pub struct Request {
    pub app: App,
    redirect_uri: String,
    state: Option<String>,
    fields: Fields,
    /// The whole request, to come back to after signing in.
    query: String,
}

/// Says when a request that wants a new proof first came, in this service's own hand.
const SINCE: &str = "_since";

impl Request {
    pub fn read(auth: &Service, query: &str) -> Result<Request, Failure> {
        let fields = Fields::read(query.as_bytes());
        if let Some(name) = fields.repeated() {
            return Err(Failure::bad(format!("The app sent “{name}” more than once.")));
        }
        let id = fields.get("client_id").unwrap_or_default();
        let Some(app) = auth.db.with(|db| apps::find(db, id))? else {
            return Err(Failure::bad("This app isn’t registered here."));
        };
        let redirect_uri = fields.get("redirect_uri").unwrap_or_default().to_owned();
        if !app.may_redirect_to(&redirect_uri) {
            return Err(Failure::bad(format!(
                "{} asked to lead back to an address that isn’t registered for it.",
                app.settings.name
            )));
        }
        Ok(Request {
            app,
            redirect_uri,
            state: fields.get("state").map(str::to_owned),
            query: query.to_owned(),
            fields,
        })
    }

    /// The request that a path on this service holds, if it is one: `/auth?…`.
    pub fn in_path(auth: &Service, path: &str) -> Option<Request> {
        Request::read(auth, path.strip_prefix("/auth?")?).ok()
    }

    fn back(&self, auth: &Service, results: &[(&str, &str)]) -> String {
        let mut url = Url::parse(&self.redirect_uri).expect("checked when it was registered");
        let mut query = url.query_pairs_mut();
        for (name, value) in results {
            query.append_pair(name, value);
        }
        if let Some(state) = &self.state {
            query.append_pair("state", state);
        }
        // RFC 9207: an application that knows several providers can tell whose answer this is.
        query.append_pair("iss", &auth.config.issuer);
        drop(query);
        url.into()
    }

    fn refuse(&self, auth: &Service, error: &str, description: &str) -> Response {
        go(&self.back(auth, &[("error", error), ("error_description", description)]))
    }

    /// Where someone goes who would rather not sign in.
    pub fn cancelled(&self, auth: &Service) -> String {
        let error = "access_denied";
        self.back(auth, &[("error", error), ("error_description", "Sign-in was cancelled")])
    }

    /// What is wrong with the rest of the request, for the application to hear.
    fn trouble(&self) -> Option<(&'static str, &'static str)> {
        let get = |name| self.fields.get(name);
        if get("request").is_some() {
            return Some(("request_not_supported", "Send the parameters themselves"));
        }
        if get("request_uri").is_some() {
            return Some(("request_uri_not_supported", "Send the parameters themselves"));
        }
        if get("response_type") != Some("code") {
            return Some(("unsupported_response_type", "The only response_type here is code"));
        }
        if get("response_mode").is_some_and(|mode| mode != "query") {
            return Some(("invalid_request", "The only response_mode here is query"));
        }
        if !self.scope().split(' ').any(|scope| scope == "openid") {
            return Some(("invalid_scope", "The scope needs openid"));
        }
        // S256 gives 32 bytes, so 43 letters.
        let is_hash = |challenge: &str| secrets::decode(challenge).is_some_and(|h| h.len() == 32);
        if get("code_challenge_method") != Some("S256")
            || !get("code_challenge").is_some_and(is_hash)
        {
            return Some(("invalid_request", "PKCE is needed, with S256"));
        }
        if get("max_age").is_some_and(|age| age.parse::<u32>().is_err()) {
            return Some(("invalid_request", "max_age is a number of seconds"));
        }
        if self.prompts("none") && get("prompt") != Some("none") {
            return Some(("invalid_request", "prompt=none stands alone"));
        }
        None
    }

    /// The scopes asked for that exist here.
    fn scope(&self) -> String {
        let asked = self.fields.get("scope").unwrap_or_default();
        let known: Vec<_> = asked.split(' ').filter(|scope| SCOPES.contains(scope)).collect();
        known.join(" ")
    }

    fn prompts(&self, what: &str) -> bool {
        self.fields.get("prompt").unwrap_or_default().split(' ').any(|prompt| prompt == what)
    }

    fn seal(&self, auth: &Service, since: &str) -> String {
        let get = |name| self.fields.get(name).unwrap_or_default();
        let request =
            ["since", since, &self.app.id, get("state"), get("nonce"), get("code_challenge")];
        secrets::seal(&auth.keys.seal, &request.join("\n"))
    }

    /// Whether they have shown who they are lately enough for this request. The application may
    /// want a proof from after it asked, which the time this service wrote on the request tells.
    fn is_content_with(&self, auth: &Service, signed_in: &SignedIn) -> bool {
        let age = self.fields.get("max_age").and_then(|age| age.parse::<i64>().ok());
        let now_please = self.prompts("login") || self.prompts("select_account");
        if !now_please && age.is_none() {
            return true;
        }
        // Whoever came in by the network alone has shown nothing.
        if signed_in.device.proof == Proof::Network {
            return false;
        }
        let proven_at = signed_in.device.proven_at;
        if let Some((since, seal)) = self.fields.get(SINCE).and_then(|text| text.split_once('.')) {
            let genuine = secrets::same(seal, self.seal(auth, since));
            let since = since.parse().unwrap_or(i64::MAX);
            if genuine && now() - since < HOUR && proven_at >= since {
                return true;
            }
        }
        !now_please && age.is_none_or(|age| now() - proven_at <= age)
    }

    /// The page to sign in on, which comes back here.
    fn sign_in_page(&self, auth: &Service, again: bool) -> String {
        if !again {
            return format!("/login?next={}", escape(&format!("/auth?{}", self.query)));
        }
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (name, value) in form_urlencoded::parse(self.query.as_bytes()) {
            if name != SINCE {
                query.append_pair(&name, &value);
            }
        }
        let since = now().to_string();
        query.append_pair(SINCE, &format!("{since}.{}", self.seal(auth, &since)));
        format!("/login?again=1&next={}", escape(&format!("/auth?{}", query.finish())))
    }
}

pub async fn authorize(State(auth): State<Auth>, visitor: Visitor, uri: Uri) -> Answer {
    let request = Request::read(&auth, uri.query().unwrap_or_default())?;
    if let Some((error, description)) = request.trouble() {
        return Ok(request.refuse(&auth, error, description));
    }
    let silent = request.prompts("none");
    let entered = web::enter(&auth, &visitor)?;
    let Some(signed_in) = &entered.signed_in else {
        if silent {
            return Ok(request.refuse(&auth, "login_required", "No one is signed in"));
        }
        return Ok(go(&request.sign_in_page(&auth, false)));
    };
    if !request.is_content_with(&auth, signed_in) {
        if silent {
            return Ok(request.refuse(&auth, "login_required", "They must sign in again"));
        }
        return Ok(go(&request.sign_in_page(&auth, true)));
    }

    let code = secrets::random(32);
    auth.db.change(|db| {
        let sid: String = db.query_row(
            "INSERT INTO app_sessions (sid, device_id, person_id, app_id, created_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (device_id, app_id) DO UPDATE SET app_id = app_id RETURNING sid",
            params![
                secrets::random(16),
                signed_in.device.id,
                signed_in.person.id,
                request.app.id,
                now()
            ],
            |row| row.get(0),
        )?;
        db.execute(
            "INSERT INTO codes (hash, sid, redirect_uri, challenge, scope, nonce, expires_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
                secrets::hash(&code),
                sid,
                request.redirect_uri,
                request.fields.get("code_challenge"),
                request.scope(),
                request.fields.get("nonce"),
                now() + MINUTE
            ],
        )?;
        let person = Some(signed_in.person.id.as_str());
        let app = Some(request.app.id.as_str());
        let note = Note { person, detail: app, visitor: Some(&visitor), ..Note::default() };
        events::log(db, "app", &note)
    })?;
    let answer = go(&request.back(&auth, &[("code", &code)]));
    Ok(entered.with(answer))
}

/// Browsers don't send this service's cookie with a form of another site, so the request goes on
/// as an address.
pub async fn by_form(Form(form): Form) -> Response {
    go(&format!("/auth?{}", form.query()))
}
