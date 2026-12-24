//! The cards before the door: signing in and out, and the letter by which someone first comes in.

use maud::{Html, html};

use super::{Door, Page, PasskeyButton, credentials, eyebrow, icons, picture, status};
use crate::{
    config::Config, devices::SignedIn, links::Link, people::Person, web::http::Fields, when,
};

pub struct SignIn<'a> {
    /// The application that sent them here.
    pub app: Option<&'a str>,
    /// Where they go once they are in.
    pub next: &'a str,
    /// Who is signed in already, and has to show it once more.
    pub again: Option<&'a str>,
    /// They are on their way to the admin pages, which take only a passkey.
    pub admin: bool,
    /// Whom the network they come from signs in.
    pub network: Option<String>,
    /// The way back to the application without signing in.
    pub cancel: Option<String>,
    pub email: &'a str,
    /// What was wrong with the last try.
    pub trouble: Option<&'a str>,
}

const FIRST: &str = "button button-primary button-wide";
const SECOND: &str = "button button-ghost button-wide";

pub fn sign_in(config: &Config, ask: &SignIn) -> Page {
    let title = match (ask.again, ask.app) {
        (Some(name), _) => format!("Is it still you, {name}?"),
        (None, Some(app)) => format!("Sign in to {app}"),
        (None, None) => "Welcome back".into(),
    };
    let lead = match (ask.again, ask.app) {
        _ if ask.admin => "The admin pages ask for your passkey every 12 hours.".into(),
        (Some(_), Some(app)) => format!("{app} asks you to show it once more."),
        (Some(_), None) => "Show it once more before you change how you sign in.".into(),
        _ => format!("One key opens every door on {}.", config.rp_name),
    };
    let body = html! {
        section.card {
            (eyebrow("Sign in"))
            h1 { (title) }
            p { (lead) }
            @if let Some(name) = &ask.network {
                form.way method="post" action="/login/network" data-send {
                    input type="hidden" name="next" value=(ask.next);
                    button class=(FIRST) type="submit" { (icons::CLOUD) span { "Continue as " (name) } }
                    (status())
                }
            }
            div.way {
                (PasskeyButton {
                    label: html! { "Sign in with a passkey" },
                    makes: false,
                    at: "/login/passkey",
                    next: Some(ask.next),
                    class: if ask.network.is_some() { SECOND } else { FIRST },
                }.show())
                (status())
            }
            @if !ask.admin {
                p.or { span { "or with a password" } }
                form.way.fields method="post" action="/login" data-send {
                    input type="hidden" name="next" value=(ask.next);
                    @if ask.again.is_some() { input type="hidden" name="again" value="1"; }
                    (credentials(ask.email, false))
                    div.keep {
                        // Whoever is signed in already stays so for as long as before.
                        @if ask.again.is_none() {
                            label.check {
                                input type="checkbox" name="keep";
                                span { "Keep me signed in" }
                            }
                        }
                        button.button.button-ghost type="submit" { "Sign in" }
                    }
                    p.status.bad[ask.trouble.is_some()] data-status role="alert" {
                        @if let Some(trouble) = ask.trouble { (trouble) }
                    }
                }
                @if ask.again.is_none() {
                    div.aside {
                        (icons::MAIL)
                        p {
                            strong { "New here, or locked out?" }
                            " A letter lets you in. Ask whoever runs " (config.rp_name) " for one."
                        }
                    }
                }
            }
            @if let Some(cancel) = &ask.cancel {
                p.leave { a href=(cancel) { "Cancel and go back" } }
            }
        }
    };
    Page::outside("Sign in", Door::Shut, body)
}

/// Waves run out from the ring of the postmark, each from just beside it at its own height.
fn waves() -> String {
    let wave = |y: f64| {
        let x = 41.5 + (36.5_f64.powi(2) - (y - 38.0).powi(2)).sqrt();
        format!("M{x:.1} {y}q9-7 18 0t18 0 18 0 18 0")
    };
    [14.0, 26.0, 38.0, 50.0, 62.0].map(wave).concat()
}

/// A stamp of the painting, and the mark of the day the letter was written.
fn postage(config: &Config, link: &Link) -> Html {
    let (day, year) = when::postmark(link.created_at);
    let around = format!("{} · ONE KEY FOR ALL ·", config.brand().to_uppercase());
    html! {
        div.postage aria-hidden="true" {
            div.stamp {
                div.stamp-paper {
                    div.stamp-picture { (picture("door", false)) }
                    span { "Sky mail" i {} }
                }
            }
            svg.postmark viewBox="0 0 156 76" {
                g fill="none" stroke="currentColor" {
                    circle cx="38" cy="38" r="36.5" stroke-width="1.4" {}
                    circle cx="38" cy="38" r="22.5" stroke-width="0.9" {}
                    path d=(waves()) stroke-width="1.4" stroke-linecap="round" {}
                }
                path #postmark-ring d="M38 64.5a26.5 26.5 0 1 1 .01 0" fill="none" {}
                g fill="currentColor" {
                    text.postmark-ring {
                        textPath href="#postmark-ring" textLength="160" { (around) }
                    }
                    text x="38" y="37" text-anchor="middle" { (day) }
                    text x="38" y="47" text-anchor="middle" { (year) }
                }
            }
        }
    }
}

/// Two ways to sign in from now on, of which someone may still have to choose.
struct Choices<'a> {
    passkey: bool,
    password: bool,
    /// The addresses for them: /passkey/… and /password under this one.
    passkey_at: String,
    password_at: String,
    next: Option<&'a str>,
    email: &'a str,
}

impl Choices<'_> {
    fn show(&self) -> Html {
        let about = |name: &str, note: &str| html! { strong { (name) } small { (note) } };
        let passkey =
            "Your fingerprint, your face or the lock of your screen. Nothing to remember.";
        let password = "Works in every browser, also where your passkey doesn’t.";
        html! {
            div.choices {
                @if self.passkey {
                    div.choice.way {
                        (PasskeyButton {
                            label: about("A passkey", passkey),
                            makes: true,
                            at: &self.passkey_at,
                            next: self.next,
                            class: "choice-head",
                        }.show())
                        (status())
                    }
                }
                @if self.password {
                    details.choice {
                        summary.choice-head {
                            (icons::LOCK) span { (about("An email and a password", password)) }
                        }
                        form.way.fields method="post" action=(self.password_at) data-send {
                            @if let Some(next) = self.next {
                                input type="hidden" name="next" value=(next);
                            }
                            (credentials(self.email, true))
                            button.button.button-primary type="submit" { "Save them" }
                            (status())
                        }
                    }
                }
            }
        }
    }
}

/// The page behind a one-time link: a letter that came by air. `here` is who is signed in on this
/// browser already.
pub fn letter(
    config: &Config,
    person: &Person,
    link: &Link,
    token: &str,
    here: Option<&Person>,
) -> Page {
    let choices = Choices {
        passkey: true,
        password: true,
        passkey_at: format!("/join/{token}/passkey"),
        password_at: format!("/join/{token}/password"),
        next: None,
        email: person.email.as_deref().unwrap_or_default(),
    };
    let body = html! {
        section.card.letter {
            (postage(config, link))
            (eyebrow("A letter for you"))
            h1 { "Hello, " (person.name) }
            p {
                "This is your key to " (config.rp_name) ". How would you like to sign in from now
                on? Choose one here; you can add the other right after."
            }
            @if let Some(other) = here.filter(|here| here.id != person.id) {
                p.warning {
                    (icons::WARNING)
                    span { "This browser is signed in as " (other.name) ", who will be signed out." }
                }
            }
            (choices.show())
            @if !person.is_admin() {
                form.way.later method="post" action={ "/join/" (token) "/device" } data-send {
                    button.text-button type="submit" { "Decide later, and just sign in on this device" }
                    (status())
                }
            }
            p.note { "The letter works once, until " (when::time(link.expires_at)) "." }
        }
    };
    Page::outside("A letter for you", Door::Shut, body)
}

pub fn welcome(config: &Config, here: &SignedIn) -> Page {
    let SignedIn { person, device } = here;
    let choices = Choices {
        passkey: person.passkeys == 0,
        password: !person.has_password(),
        passkey_at: "/account/passkeys".into(),
        password_at: "/account/password".into(),
        next: Some("/welcome"),
        email: person.email.as_deref().unwrap_or_default(),
    };
    let more = device.is_fresh() && (choices.passkey || choices.password);
    let body = html! {
        section.card {
            (eyebrow("Signed in"))
            h1 { "You’re in, " (person.name) }
            p { "This device stays signed in until " (when::date(device.expires_at)) "." }
            div.actions {
                a.button.button-primary.button-wide href=(config.home) {
                    "Continue to " (config.rp_name)
                }
            }
            @if more {
                p.or {
                    span {
                        @if person.has_key() { "add another way to sign in" }
                        @else { "and next time?" }
                    }
                }
                @if !person.has_key() {
                    p { "On another device, or once this one forgets you, you’ll need a way to sign in yourself." }
                }
                (choices.show())
            }
            p.leave { a href="/account" { "Your account" } }
        }
    };
    Page::outside("Signed in", Door::Opens, body)
}

/// Asks how much of a sign-out they mean, when an application led them here for one.
pub fn sign_out(config: &Config, app: Option<&str>, request: &Fields) -> Page {
    let carried = ["id_token_hint", "client_id", "post_logout_redirect_uri", "state"];
    let body = html! {
        section.card {
            (eyebrow("Sign out"))
            h1 { "Sign out of everything?" }
            p {
                @if let Some(app) = app { "You’re signed out of " (app) " already. " }
                "This device can also forget you, and sign you out of every app on "
                (config.rp_name) "."
            }
            form.way method="post" action="/session/end/confirm" {
                @for name in carried {
                    @if let Some(value) = request.get(name) {
                        input type="hidden" name=(name) value=(value);
                    }
                }
                div.actions {
                    button.button.button-primary type="submit" name="all" value="1" { "Sign out of everything" }
                    button.button.button-ghost type="submit" { "Stay signed in here" }
                }
            }
        }
    };
    Page::outside("Sign out", Door::Open, body)
}

/// After signing out: of everything, or of one app while this device stays signed in.
pub fn signed_out(config: &Config, still_here: bool) -> Page {
    let (title, message, door) = if still_here {
        let message = "This device is still signed in, so apps let you in again without asking.";
        ("Signed out of the app", message, Door::Open)
    } else {
        ("See you soon", "You’re signed out, and this device no longer knows you.", Door::Closes)
    };
    let body = html! {
        section.card {
            (eyebrow("Signed out"))
            h1 { (title) }
            p { (message) }
            div.actions {
                a.button.button-ghost href=(config.home) { "Back to " (config.rp_name) }
                @if still_here { a.button.button-ghost href="/account" { "Your account" } }
                @else { a.button.button-ghost href="/login" { "Sign in again" } }
            }
        }
    };
    Page::outside("Signed out", door, body)
}
