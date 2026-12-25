//! Signing in and out, and the one-time links by which people first come in.

use anyhow::Result;
use axum::{
    Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::{
    Entered, account, enter, enter_by_network,
    http::{
        Answer, Failure, Fields, Form, Query, Signed, cookie, escape, go, local_path, no_cookie,
        with_cookie,
    },
    network_person,
    visitor::{self, Visitor},
};
use crate::{
    Auth, Service,
    db::{HOUR, YEAR, now},
    devices::{self, Keep, Proof, SignedIn},
    events::{self, Note},
    links::{self, Link},
    oidc::{
        authorize::Request,
        logout::{self, Leaving},
    },
    pages::{self, signin::SignIn},
    passkeys::Refusal,
    passwords::SHORTEST,
    people::{self, Person},
    secrets,
};

pub fn routes() -> Router<Auth> {
    Router::new()
        .route("/", get(front))
        .route("/healthz", get(health))
        .route("/robots.txt", get(async || "User-agent: *\nDisallow: /\n"))
        .route("/favicon.ico", get(async || go("/static/favicon.svg")))
        .route("/login", get(sign_in_page).post(by_password))
        .route("/login/passkey/options", post(passkey_options))
        .route("/login/passkey/verify", post(by_passkey))
        .route("/login/network", post(by_network))
        .route("/join/{token}", get(join_page))
        .route("/join/{token}/passkey/options", post(link_passkey_options))
        .route("/join/{token}/passkey/verify", post(link_passkey))
        .route("/join/{token}/password", post(link_password))
        .route("/join/{token}/device", post(link_device))
        // Links that the first version made and that are still under way.
        .route("/invite/{token}", get(async |Path(token): Path<String>| go(&join(&token))))
        .route("/setup/{token}", get(async |Path(token): Path<String>| go(&join(&token))))
        .route("/welcome", get(welcome))
        .route("/logout", post(sign_out))
        .route("/signed-out", get(signed_out))
        .route("/session/end/confirm", post(leave))
}

fn join(token: &str) -> String {
    format!("/join/{}", escape(token))
}

async fn front(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let entered = enter(&auth, &visitor)?;
    let place = if entered.signed_in.is_some() { "/account" } else { "/login" };
    Ok(entered.with(go(place)))
}

async fn health(State(auth): State<Auth>) -> Answer {
    auth.db.with(|db| Ok(db.query_row("SELECT 1", [], |_| Ok(()))?))?;
    Ok("ok\n".into_response())
}

impl Entered {
    /// The answer, with the cookie of whoever was signed in on the way to it.
    pub fn with(self, answer: Response) -> Response {
        match self.cookie {
            Some(line) => with_cookie(answer, line),
            None => answer,
        }
    }
}

fn is_admin_page(path: &str) -> bool {
    path == "/admin" || path.starts_with("/admin/")
}

/// The page to sign in on. `way` says where they go from there (`next`), whether they are signed in
/// but have to show it once more (`again`), and whether they have chosen how (`by`).
fn sign_in_form(
    auth: &Service,
    visitor: &Visitor,
    way: &Fields,
    signed_in: Option<&SignedIn>,
    trouble: Option<&str>,
) -> Result<Response> {
    let next = local_path(way.get("next"));
    let request = Request::in_path(auth, next);
    let admin = is_admin_page(next);
    let by = way.get("by");
    // The network shows no one who they are, and opens no admin page.
    let other = admin || way.has("again") || by.is_some() || trouble.is_some();
    let network = if other { None } else { network_person(auth, visitor)? };
    let again = signed_in.filter(|_| way.has("again")).map(|signed_in| &signed_in.person);
    let email = match again {
        Some(person) => person.email.as_deref(),
        None => way.text("email"),
    };
    // A browser where a password signed someone in before is likely to do it that way again, unless
    // it is known to be someone who has none. Without a script, a form that was sent comes back.
    let password = match (by, again) {
        (Some(by), _) => by == "password",
        (None, Some(person)) => person.has_password() && person.passkeys == 0,
        (None, None) => visitor.known.is_some(),
    };
    // Before a change to how they sign in, too, an administrator shows a passkey.
    let only_passkey = admin || (request.is_none() && again.is_some_and(Person::is_admin));
    let page = pages::signin::sign_in(
        &auth.config,
        &SignIn {
            app: request.as_ref().map(|request| request.app.settings.name.as_str()),
            next,
            again,
            admin,
            only_passkey,
            network: network.map(|person| person.name),
            cancel: request.as_ref().map(|request| request.cancelled(auth)),
            password: password || trouble.is_some(),
            email: email.unwrap_or_default(),
            trouble,
        },
    );
    Ok(page.show(&auth.config).into_response())
}

async fn sign_in_page(State(auth): State<Auth>, visitor: Visitor, Query(way): Query) -> Answer {
    let entered = enter(&auth, &visitor)?;
    if let Some(here) = &entered.signed_in
        && !way.has("again")
    {
        let next = local_path(way.get("next"));
        // An administrator may be signed in without a passkey, or not lately with one.
        if !is_admin_page(next) || here.device.has_fresh_passkey() {
            return Ok(entered.with(go(next)));
        }
    }
    let form = sign_in_form(&auth, &visitor, &way, entered.signed_in.as_ref(), None)?;
    Ok(entered.with(form))
}

/// Signs someone in on this browser, and answers with the cookie for it.
fn welcome_in(
    auth: &Service,
    visitor: &Visitor,
    person: &Person,
    proof: Proof,
    keep: bool,
    answer: Response,
) -> Result<Response> {
    let keep = devices::sign_in(auth, visitor, person, proof, keep)?;
    let mut answer = with_cookie(answer, cookie(&auth.config, visitor::DEVICE, &keep));
    if visitor.stays_out {
        answer = with_cookie(answer, no_cookie(&auth.config, visitor::STAYS_OUT));
    }
    Ok(answer)
}

fn note(auth: &Service, visitor: &Visitor, person: &Person, kind: &str) -> Result<()> {
    let note = Note { person: Some(&person.id), visitor: Some(visitor), ..Note::default() };
    auth.db.with(|db| events::log(db, kind, &note))
}

/// Too many tries from one address, whatever they are for, are no person's.
fn count_address(auth: &Service, visitor: &Visitor, what: &str, limit: u32) -> Result<(), Failure> {
    let who = format!("{what} {}", visitor.neighbourhood());
    auth.tries.count(&who, limit).map(|_| ()).map_err(too_many)
}

fn too_many(wait: i64) -> Failure {
    let minutes = (wait + 59) / 60;
    let minutes = if minutes == 1 { "a minute".into() } else { format!("{minutes} minutes") };
    let message = format!("That was tried too often. Please wait {minutes}.");
    Failure::say(StatusCode::TOO_MANY_REQUESTS, message)
}

/// A browser that signed in with a password before has a mark of its own. Its tries are counted
/// apart, so a stranger who tries many passwords can't lock the owner out.
fn known_browser(auth: &Service, visitor: &Visitor, person_id: &str) -> Option<String> {
    let (id, seal) = visitor.known.as_deref()?.split_once('.')?;
    secrets::same(seal, known_seal(auth, id, person_id)).then(|| id.to_owned())
}

fn known_seal(auth: &Service, id: &str, person_id: &str) -> String {
    secrets::seal(&auth.keys.seal, &format!("known\n{id}\n{person_id}"))
}

const WRONG: &str = "That email and password don’t belong together.";

/// The person whose email and password these are. Whatever is wrong, the answer is the same and
/// takes as long, so it doesn't tell who has an account.
async fn check_password(
    auth: &Service,
    visitor: &Visitor,
    email: &str,
    password: &str,
) -> Result<Person, Failure> {
    count_address(auth, visitor, "password", 20)?;
    let person = auth.db.with(|db| people::by_email(db, email))?;
    let known = person.as_ref().and_then(|person| known_browser(auth, visitor, &person.id));
    let tries = match &known {
        Some(id) => format!("known {id}"),
        None => format!("account {}", email.to_lowercase()),
    };
    const LIMIT: u32 = 5;
    let nth = auth.tries.count(&tries, LIMIT).map_err(too_many)?;
    let hash = match &person {
        Some(person) => auth.db.with(|db| people::password_hash(db, &person.id))?,
        None => None,
    };
    let matches = auth.passwords.matches(password.to_owned(), hash).await.map_err(busy)?;
    match person {
        Some(person) if matches && person.disabled_at.is_none() => {
            auth.tries.forget(&tries);
            Ok(person)
        }
        person => {
            if let Some(person) = person.filter(|_| nth == LIMIT) {
                note(auth, visitor, &person, "locked")?;
            }
            Err(Failure::say(StatusCode::UNAUTHORIZED, WRONG))
        }
    }
}

/// Passwords are checked one at a time, and only so many may wait.
pub fn busy(error: anyhow::Error) -> Failure {
    eprintln!("error: {error:#}");
    let message = "Too many people are signing in at once. Please try again in a moment.";
    Failure::say(StatusCode::SERVICE_UNAVAILABLE, message)
}

async fn by_password(State(auth): State<Auth>, visitor: Visitor, Form(form): Form) -> Answer {
    let email = form.text("email").unwrap_or_default();
    let password = form.get("password").unwrap_or_default();
    let person = match check_password(&auth, &visitor, email, password).await {
        Ok(person) => person,
        // Without a script, the form comes back with what is wrong.
        Err(Failure::Say(status, message)) if !visitor.wants_json => {
            let signed_in = auth.db.with(|db| devices::current(db, &visitor))?;
            let page = sign_in_form(&auth, &visitor, &form, signed_in.as_ref(), Some(&message))?;
            return Ok((status, page).into_response());
        }
        Err(failure) => return Err(failure),
    };
    note(&auth, &visitor, &person, "password")?;
    let answer = go(local_path(form.get("next")));
    let keep = form.has("keep");
    let answer = welcome_in(&auth, &visitor, &person, Proof::Password, keep, answer)?;
    let id = secrets::random(12);
    let seal = known_seal(&auth, &id, &person.id);
    let known = Keep { value: format!("{id}.{seal}"), max_age: Some(YEAR) };
    Ok(with_cookie(answer, cookie(&auth.config, visitor::KNOWN, &known)))
}

pub fn refused(refusal: &Refusal) -> Failure {
    Failure::bad(refusal.message())
}

/// The options for a browser to work with, and the name it answers them under.
pub fn ask((asked, options): (String, Value)) -> Response {
    axum::Json(json!({ "asked": asked, "options": options })).into_response()
}

async fn passkey_options(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    count_address(&auth, &visitor, "passkey", 200)?;
    Ok(ask(auth.passkeys.start_sign_in()?))
}

async fn by_passkey(State(auth): State<Auth>, visitor: Visitor, signed: Signed) -> Answer {
    let person = auth.db.attempt(|db| {
        let id = auth.passkeys.finish_sign_in(db, &signed.asked, signed.answer)?;
        let person = people::active(db, &id.map_err(|refusal| refused(&refusal))?)?;
        // Someone who was turned off hears no more than someone unknown.
        person.ok_or_else(|| refused(&Refusal::Unknown))
    })?;
    note(&auth, &visitor, &person, "passkey")?;
    let answer = go(local_path(signed.next.as_deref()));
    Ok(welcome_in(&auth, &visitor, &person, Proof::Passkey, true, answer)?)
}

/// The button of someone who signed out before, and now wants in by the network again.
async fn by_network(State(auth): State<Auth>, visitor: Visitor, Form(form): Form) -> Answer {
    let next = local_path(form.get("next"));
    if auth.db.with(|db| devices::current(db, &visitor))?.is_some() {
        return Ok(go(next));
    }
    let entered = enter_by_network(&auth, &visitor)?;
    if entered.signed_in.is_none() {
        let message = "This network doesn’t sign anyone in. Please use your passkey or password.";
        return Err(Failure::say(StatusCode::FORBIDDEN, message));
    }
    let answer = entered.with(go(next));
    Ok(with_cookie(answer, no_cookie(&auth.config, visitor::STAYS_OUT)))
}

/// The link a token belongs to and its person, if both are still good.
fn open_link(auth: &Service, token: &str) -> Result<(Link, Person), Failure> {
    let found = auth.db.with(|db| {
        let Some(link) = links::open(db, token)? else { return Ok(None) };
        Ok(people::active(db, &link.person_id)?.map(|person| (link, person)))
    })?;
    let message = "This link has been used or has expired. Ask for a new one.";
    found.ok_or_else(|| Failure::say(StatusCode::GONE, message))
}

/// Opening the link doesn't use it: messengers open links by themselves, to show a preview.
async fn join_page(
    State(auth): State<Auth>,
    visitor: Visitor,
    Path(token): Path<String>,
    Query(way): Query,
) -> Answer {
    let (link, person) = open_link(&auth, &token)?;
    let here = auth.db.with(|db| devices::current(db, &visitor))?;
    let here = here.filter(|here| here.device.proof != Proof::Network);
    let here = here.map(|here| here.person);
    let password = way.get("by") == Some("password");
    let page = pages::signin::join(&auth.config, &person, &link, &token, here.as_ref(), password);
    Ok(page.show(&auth.config).into_response())
}

async fn link_passkey_options(State(auth): State<Auth>, Path(token): Path<String>) -> Answer {
    let (_, person) = open_link(&auth, &token)?;
    Ok(ask(auth.db.with(|db| auth.passkeys.start_registration(db, &person))?))
}

/// Uses a link up. If someone else was quicker, nothing that came with it counts.
pub fn spend(db: &Connection, link: &Link) -> Result<(), Failure> {
    if links::spend(db, &link.id)? {
        return Ok(());
    }
    Err(Failure::say(StatusCode::GONE, "This link has just been used. Ask for a new one."))
}

async fn link_passkey(
    State(auth): State<Auth>,
    visitor: Visitor,
    Path(token): Path<String>,
    signed: Signed,
) -> Answer {
    let (link, person) = open_link(&auth, &token)?;
    account::save_passkey(&auth, &visitor, &person, signed, Some(&link))?;
    Ok(welcome_in(&auth, &visitor, &person, Proof::Passkey, true, go("/welcome"))?)
}

/// A link makes a passkey for an administrator and nothing else, since nothing else opens the admin
/// pages. With the passkey, they can set a password as well.
fn no_administrator(person: &Person) -> Result<(), Failure> {
    if !person.is_admin() {
        return Ok(());
    }
    Err(Failure::say(StatusCode::FORBIDDEN, "An administrator needs a passkey."))
}

async fn link_password(
    State(auth): State<Auth>,
    visitor: Visitor,
    Path(token): Path<String>,
    Form(form): Form,
) -> Answer {
    let (link, person) = open_link(&auth, &token)?;
    no_administrator(&person)?;
    account::save_password(&auth, &visitor, &person, &form, Some(&link)).await?;
    Ok(welcome_in(&auth, &visitor, &person, Proof::Password, true, go("/welcome"))?)
}

/// Signs this browser in and leaves the rest for later.
async fn link_device(
    State(auth): State<Auth>,
    visitor: Visitor,
    Path(token): Path<String>,
) -> Answer {
    let (link, person) = open_link(&auth, &token)?;
    no_administrator(&person)?;
    auth.db.attempt(|db| spend(db, &link))?;
    note(&auth, &visitor, &person, "link")?;
    Ok(welcome_in(&auth, &visitor, &person, Proof::Link, true, go("/welcome"))?)
}

/// Who is signed in; anyone else signs in first.
pub fn signed_in(auth: &Service, visitor: &Visitor, here: &str) -> Result<SignedIn, Failure> {
    let signed_in = auth.db.with(|db| devices::current(db, visitor))?;
    signed_in.ok_or_else(|| Failure::Go(format!("/login?next={}", escape(here))))
}

async fn welcome(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let here = signed_in(&auth, &visitor, "/welcome")?;
    Ok(pages::signin::welcome(&auth.config, &here).show(&auth.config).into_response())
}

/// Signs a browser out of everything, and lets the applications know.
pub fn end_device(auth: &Service, visitor: &Visitor, here: &SignedIn) -> Result<()> {
    let endings = auth.db.change(|db| devices::end(db, &here.device.id))?;
    auth.tell(endings);
    note(auth, visitor, &here.person, "sign-out")
}

/// For the rest of the day, the network doesn't sign them back in at once.
pub fn stays_out() -> Keep {
    Keep { value: now().to_string(), max_age: Some(12 * HOUR) }
}

/// Forgets this browser, and tells it to forget as well.
fn forget(auth: &Service, visitor: &Visitor, answer: Response) -> Result<Response> {
    if let Some(here) = auth.db.with(|db| devices::current(db, visitor))? {
        end_device(auth, visitor, &here)?;
    }
    let answer = with_cookie(answer, no_cookie(&auth.config, visitor::DEVICE));
    Ok(with_cookie(answer, cookie(&auth.config, visitor::STAYS_OUT, &stays_out())))
}

async fn sign_out(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    Ok(forget(&auth, &visitor, go("/signed-out"))?)
}

async fn signed_out(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let here = auth.db.with(|db| devices::current(db, &visitor))?;
    let page = pages::signin::signed_out(&auth.config, here.is_some());
    Ok(page.show(&auth.config).into_response())
}

/// An application leads someone here to sign out. They are asked how much of it they mean, which
/// also keeps another site from signing them out behind their back.
pub async fn end_session(
    State(auth): State<Auth>,
    visitor: Visitor,
    Query(fields): Query,
) -> Answer {
    let leaving = Leaving::read(&auth, &fields)?;
    if auth.db.with(|db| devices::current(db, &visitor))?.is_none() {
        // No one is signed in, or no longer: a site has just signed them out (sites/). So there is
        // nothing to ask, and the network doesn't sign them back in either.
        let place = go(leaving.back.as_deref().unwrap_or("/signed-out"));
        return Ok(forget(&auth, &visitor, place)?);
    }
    let app = leaving.app.as_ref().map(|app| app.settings.name.as_str());
    let page = pages::signin::sign_out(&auth.config, app, &fields);
    Ok(page.show(&auth.config).into_response())
}

/// What they answered: everything, or only the application that led them here.
async fn leave(State(auth): State<Auth>, visitor: Visitor, Form(fields): Form) -> Answer {
    let leaving = Leaving::read(&auth, &fields)?;
    let place = go(leaving.back.as_deref().unwrap_or("/signed-out"));
    if fields.has("all") {
        return Ok(forget(&auth, &visitor, place)?);
    }
    let here = auth.db.with(|db| devices::current(db, &visitor))?;
    if let (Some(here), Some(app)) = (here, &leaving.app) {
        auth.db.with(|db| logout::end_app_session(db, &here.device.id, &app.id))?;
    }
    Ok(place)
}

/// The advice beside every field for a new password.
pub fn password_hint() -> String {
    format!("At least {SHORTEST} characters. A few words work well.")
}
