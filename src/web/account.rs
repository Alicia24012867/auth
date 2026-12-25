//! The account page: how someone signs in, and where they are signed in.

use anyhow::Result;
use axum::{
    Router,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};

use super::{
    enter,
    http::{Answer, Failure, Fields, Form, Signed, escape, go, local_path},
    signin::{ask, busy, refused, signed_in, spend},
    visitor::Visitor,
};
use crate::{
    Auth, Service,
    devices::{self, Proof, SignedIn},
    events::{self, Note},
    links::Link,
    pages, passkeys, passwords,
    people::{self, Person},
};

pub fn routes() -> Router<Auth> {
    Router::new()
        .route("/account", get(account))
        .route("/account/passkeys/options", post(passkey_options))
        .route("/account/passkeys/verify", post(add_passkey))
        .route("/account/passkeys/{id}/delete", post(remove_passkey))
        .route("/account/password", get(password).post(set_password))
        .route("/account/password/delete", post(remove_password))
        .route("/account/devices/delete", post(sign_out_others))
        .route("/account/devices/{id}/delete", post(sign_out_device))
}

async fn account(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let entered = enter(&auth, &visitor)?;
    let Some(here) = &entered.signed_in else {
        return Err(Failure::Go("/login?next=%2Faccount".into()));
    };
    let id = here.person.id.as_str();
    let page = auth.db.with(|db| {
        Ok(pages::account::account(
            here,
            &passkeys::of(db, id)?,
            &devices::of(db, id)?,
            &events::list(db, Some(id), None, 5)?,
            &people::groups(db)?,
        ))
    })?;
    let answer = page.show(&auth.config).into_response();
    Ok(entered.with(answer))
}

/// To show once more who they are, and then on to `next`.
fn show_again(next: &str) -> Failure {
    Failure::Go(format!("/login?again=1&next={}", escape(next)))
}

/// Someone who showed who they are a moment ago. Anyone else shows it again first.
fn proven(auth: &Service, visitor: &Visitor, next: &str) -> Result<SignedIn, Failure> {
    let here = signed_in(auth, visitor, next)?;
    if here.is_fresh() { Ok(here) } else { Err(show_again(next)) }
}

/// Someone who showed who they are at all: the network alone changes nothing.
fn known(auth: &Service, visitor: &Visitor) -> Result<SignedIn, Failure> {
    let here = signed_in(auth, visitor, "/account")?;
    if here.device.proof == Proof::Network {
        return Err(show_again("/account"));
    }
    Ok(here)
}

/// Saves the passkey that a browser made. With a link, it uses that up as well, or does neither.
pub fn save_passkey(
    auth: &Service,
    visitor: &Visitor,
    person: &Person,
    signed: Signed,
    link: Option<&Link>,
) -> Result<(), Failure> {
    auth.db.attempt(|db| {
        let saved =
            auth.passkeys.finish_registration(db, visitor, person, &signed.asked, signed.answer)?;
        saved.map_err(|refusal| refused(&refusal))?;
        if let Some(link) = link {
            spend(db, link)?;
        }
        let kind = if link.is_some() { "setup" } else { "passkey-added" };
        let note = Note { person: Some(&person.id), visitor: Some(visitor), ..Note::default() };
        Ok(events::log(db, kind, &note)?)
    })
}

/// Saves an email and a password to sign in with. With a link, it uses that up as well, or does
/// neither. Whoever knew an old password may be signed in with it, so a new one signs out every
/// device but this.
pub async fn save_password(
    auth: &Service,
    visitor: &Visitor,
    person: &Person,
    form: &Fields,
    link: Option<&Link>,
) -> Result<(), Failure> {
    let email = form.text("email").unwrap_or_default();
    if !people::is_email(email) {
        return Err(Failure::Field("email", "That doesn’t look like an email address.".into()));
    }
    let password = form.get("password").unwrap_or_default();
    if let Some(weakness) = passwords::weakness(password, &[&person.name, email]) {
        return Err(Failure::bad(weakness));
    }
    let hash = auth.passwords.hash(password.to_owned()).await.map_err(busy)?;
    let endings = auth.db.attempt(|db| {
        if people::by_email(db, email)?.is_some_and(|other| other.id != person.id) {
            return Err(Failure::Field("email", "Someone else here uses that email.".into()));
        }
        if let Some(link) = link {
            spend(db, link)?;
        }
        people::set_password(db, &person.id, email, &hash)?;
        let note = Note { person: Some(&person.id), visitor: Some(visitor), ..Note::default() };
        events::log(db, "password-set", &note)?;
        if !person.has_password() {
            return Ok(Vec::new());
        }
        let here = devices::current(db, visitor)?.map(|here| here.device.id);
        Ok(devices::end_all(db, &person.id, here.as_deref())?)
    })?;
    auth.tell(endings);
    Ok(())
}

async fn passkey_options(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let here = proven(&auth, &visitor, "/account")?;
    Ok(ask(auth.db.with(|db| auth.passkeys.start_registration(db, &here.person))?))
}

async fn add_passkey(State(auth): State<Auth>, visitor: Visitor, signed: Signed) -> Answer {
    let here = proven(&auth, &visitor, "/account")?;
    let next = go(local_path(signed.next.as_deref()));
    save_passkey(&auth, &visitor, &here.person, signed, None)?;
    Ok(next)
}

/// No one takes away their only way to sign in: they would need a new link, or, as the only
/// administrator, the server's shell.
fn last_way(what: &str) -> Failure {
    let message =
        format!("This is your only way to sign in. Add another before you remove {what}.");
    Failure::say(StatusCode::CONFLICT, message)
}

/// Without their last passkey, an administrator can't open the admin pages again.
pub fn last_passkey() -> Failure {
    let message = "This is your only passkey. Add another before you remove it.";
    Failure::say(StatusCode::CONFLICT, message)
}

async fn remove_passkey(
    State(auth): State<Auth>,
    visitor: Visitor,
    Path(id): Path<String>,
) -> Answer {
    let SignedIn { person, .. } = proven(&auth, &visitor, "/account")?;
    if person.passkeys == 1 {
        if person.is_admin() {
            return Err(last_passkey());
        }
        if !person.has_password() {
            return Err(last_way("this passkey"));
        }
    }
    auth.db.change(|db| {
        if passkeys::delete(db, &id, &person.id)? {
            let person = Some(person.id.as_str());
            let note = Note { person, visitor: Some(&visitor), ..Note::default() };
            events::log(db, "passkey-removed", &note)?;
        }
        Ok(())
    })?;
    Ok(go("/account"))
}

const PASSWORD: &str = "/account/password";

async fn password(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let here = proven(&auth, &visitor, PASSWORD)?;
    Ok(pages::account::password(&here.person).show(&auth.config).into_response())
}

async fn set_password(State(auth): State<Auth>, visitor: Visitor, Form(form): Form) -> Answer {
    let here = proven(&auth, &visitor, PASSWORD)?;
    save_password(&auth, &visitor, &here.person, &form, None).await?;
    Ok(go("/account"))
}

async fn remove_password(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let SignedIn { person, .. } = proven(&auth, &visitor, "/account")?;
    if person.passkeys == 0 {
        return Err(last_way("your password"));
    }
    auth.db.change(|db| {
        people::remove_password(db, &person.id)?;
        let person = Some(person.id.as_str());
        events::log(
            db,
            "password-removed",
            &Note { person, visitor: Some(&visitor), ..Note::default() },
        )
    })?;
    Ok(go("/account"))
}

async fn sign_out_device(
    State(auth): State<Auth>,
    visitor: Visitor,
    Path(id): Path<String>,
) -> Answer {
    let here = known(&auth, &visitor)?;
    let endings = auth.db.change(|db| {
        let device = devices::find(db, &id)?;
        let Some(device) = device.filter(|device| device.person_id == here.person.id) else {
            return Ok(Vec::new());
        };
        let note = Note {
            person: Some(&here.person.id),
            detail: Some(&device.label),
            visitor: Some(&visitor),
            actor: None,
        };
        events::log(db, "device-removed", &note)?;
        devices::end(db, &device.id)
    })?;
    auth.tell(endings);
    Ok(go("/account"))
}

async fn sign_out_others(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let here = known(&auth, &visitor)?;
    let endings = auth.db.change(|db| {
        let note = Note {
            person: Some(&here.person.id),
            detail: Some("every other device"),
            visitor: Some(&visitor),
            actor: None,
        };
        events::log(db, "device-removed", &note)?;
        devices::end_all(db, &here.person.id, Some(&here.device.id))
    })?;
    auth.tell(endings);
    Ok(go("/account"))
}
