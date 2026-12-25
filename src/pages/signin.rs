//! The pages before the sign-in: signing in and out, and what is behind a one-time link.

use maud::{Html, html};

use super::{
    Page, icons,
    parts::{Credentials, Passkey, avatar, does, does_now, leads, row, status},
};
use crate::{
    config::Config,
    devices::SignedIn,
    links::Link,
    people::Person,
    web::http::{Fields, escape},
    when,
};

const PASSKEY: &str = "Fingerprint, face or screen lock";
const PASSWORD: &str = "With your email, in any browser";

pub struct SignIn<'a> {
    /// The application that sent them here.
    pub app: Option<&'a str>,
    /// Where they go once they are in.
    pub next: &'a str,
    /// Who is signed in already, and has to show it once more.
    pub again: Option<&'a Person>,
    /// They are on their way to the admin pages.
    pub admin: bool,
    /// Nothing else will do, there or before a change to how an administrator signs in.
    pub only_passkey: bool,
    /// Whom the network they come from signs in.
    pub network: Option<String>,
    /// The way back to the application without signing in.
    pub cancel: Option<String>,
    /// They are likely to use a password, or have asked for it.
    pub password: bool,
    pub email: &'a str,
    /// What was wrong with the last try.
    pub trouble: Option<&'a str>,
}

/// A card may hold a list of ways to go on and a form for one of them, and shows one of the two at
/// a time. This turns to the other one; without a script, `href` does.
fn turn(to: &str, class: &str, href: &str, label: &str) -> Html {
    html! { a class=(class) href=(href) data-turn=(to) { (label) } }
}

pub fn sign_in(config: &Config, ask: &SignIn) -> Page {
    let title = match ask.again {
        Some(person) => format!("Confirm it’s you, {}", person.name),
        None if ask.network.is_some() => "Choose an account".into(),
        None => "Sign in".into(),
    };
    let line = match (ask.again, ask.app) {
        _ if ask.admin => "Admin pages ask for a passkey every 12 hours.".into(),
        (Some(_), Some(app)) => format!("{app} asks you to sign in once more."),
        (Some(_), None) => "You’re about to change how you sign in.".into(),
        (None, Some(app)) => format!("to continue to {app}"),
        (None, None) if ask.network.is_some() => format!("to continue to {}", config.rp_name),
        (None, None) => format!("with your {} account", config.rp_name),
    };
    let ways = match &ask.network {
        Some(name) => by_network(ask, name),
        None => by_themselves(ask),
    };
    Page::outside(title, html! { p { (line) } }, ways, otherwise(ask))
}

/// This page again, with another way to sign in.
fn by(ask: &SignIn, way: &str) -> String {
    let again = if ask.again.is_some() { "&again=1" } else { "" };
    format!("/login?by={way}&next={}{again}", escape(ask.next))
}

fn by_network(ask: &SignIn, name: &str) -> Html {
    let them = html! { button.whole.act type="submit" data-busy="Signing in…" { (name) } };
    let another = does(&by(ask, "other"), "Use another account");
    html! {
        form method="post" action="/login/network" data-send data-way {
            input type="hidden" name="next" value=(ask.next);
            ul.rows {
                (row(them).icon(avatar(name)).about("You’re on a trusted network"))
                (row(another).icon(icons::PERSON).about("With a passkey or a password"))
            }
            (status(None))
        }
    }
}

fn by_themselves(ask: &SignIn) -> Html {
    // Someone known is only asked for what they have.
    let has = |this: fn(&Person) -> bool, other: fn(&Person) -> bool| {
        ask.again.is_none_or(|person| this(person) || !other(person))
    };
    let has_passkey = |person: &Person| person.passkeys > 0;
    let passkey = ask.only_passkey || has(has_passkey, Person::has_password);
    let password = !ask.only_passkey && has(Person::has_password, has_passkey);
    let form = password && (ask.password || !passkey);

    let use_passkey = Passkey {
        label: "Use your passkey",
        makes: false,
        at: "/login/passkey",
        next: Some(ask.next),
    };
    let use_password = turn("password", "whole act", &by(ask, "password"), "Enter your password");
    let whose = ask.again.and_then(|person| person.email.as_deref()).unwrap_or("With your email");
    html! {
        @if passkey {
            div #ways data-way hidden[form] {
                ul.rows {
                    (row(use_passkey).icon(icons::PASSKEY).about(PASSKEY))
                    @if password { (row(use_password).icon(icons::PASSWORD).about(whose)) }
                }
                @if !password { (needs_script()) }
                (status(None))
            }
        }
        @if password {
            form #password method="post" action="/login" data-send data-way hidden[!form] {
                input type="hidden" name="next" value=(ask.next);
                @if ask.again.is_some() { input type="hidden" name="again" value="1"; }
                (Credentials {
                    email: ask.email,
                    known: ask.again.is_some() && !ask.email.is_empty(),
                    new: false,
                    focus: form,
                    trouble: ask.trouble,
                })
                // Whoever is signed in already stays so for as long as before.
                @if ask.again.is_none() {
                    label.check { input type="checkbox" name="keep"; span { "Keep me signed in" } }
                }
                div.actions {
                    button.filled type="submit" data-busy="Signing in…" { "Sign in" }
                    @if passkey { (turn("ways", "text", &by(ask, "other"), "Try another way")) }
                }
            }
        }
    }
}

/// What is left to someone who can't sign in here, or doesn't want to.
fn otherwise(ask: &SignIn) -> Html {
    let back = ask.cancel.as_ref().zip(ask.app);
    html! {
        @if ask.only_passkey {
            @if ask.again.is_none_or(|person| person.passkeys == 0) {
                p { "No passkey yet? Ask for a link." }
            }
        } @else if ask.again.is_none() {
            p { "New here, or can’t sign in? Ask for a link." }
        }
        @if let Some((cancel, app)) = back {
            a href=(cancel) { "Back to " (app) }
        } @else if ask.again.is_some() && !ask.admin {
            a href="/account" { "Back to your account" }
        }
    }
}

/// Where there is no way but a passkey.
fn needs_script() -> Html {
    html! { noscript { "Passkeys need JavaScript, which is turned off here." } }
}

/// The page behind a one-time link. `here` is who is signed in on this browser already.
pub fn join(
    config: &Config,
    person: &Person,
    link: &Link,
    token: &str,
    here: Option<&Person>,
    password: bool,
) -> Page {
    let at = |way: &str| format!("/join/{token}/{way}");
    let passkey =
        Passkey { label: "Create a passkey", makes: true, at: &at("passkey"), next: None };
    let set_password = turn("password", "whole act", "?by=password", "Set a password");
    // An administrator needs a passkey, and can set a password once they have it.
    let admin = person.is_admin();
    let password = password && !admin;
    let line = html! {
        p {
            @if admin { "You’ll sign in to " (config.rp_name) " with a passkey." }
            @else { "Choose how you’ll sign in to " (config.rp_name) "." }
        }
        @if let Some(other) = here.filter(|here| here.id != person.id) {
            p { (other.name) " is signed in here, and will be signed out." }
        }
    };
    let ways = html! {
        div #ways data-way hidden[password] {
            ul.rows {
                (row(passkey).icon(icons::PASSKEY).about(PASSKEY))
                @if !admin {
                    (row(set_password).icon(icons::PASSWORD).about(PASSWORD))
                    (row(does_now(&at("device"), "Skip for now"))
                        .icon(icons::ON)
                        .about("Only this device stays signed in"))
                }
            }
            @if admin { (needs_script()) }
            (status(None))
        }
        @if !admin {
            form #password method="post" action=(at("password")) data-send data-way hidden[!password] {
                (Credentials {
                    email: person.email.as_deref().unwrap_or_default(),
                    known: false,
                    new: true,
                    focus: password,
                    trouble: None,
                })
                div.actions {
                    button.filled type="submit" data-busy="Saving…" { "Save" }
                    (turn("ways", "text", "?by=other", "Try another way"))
                }
            }
        }
    };
    let foot = html! { p { "This link works once, until " (when::time(link.expires_at)) "." } };
    Page::outside(format!("Welcome, {}", person.name), line, ways, foot)
}

pub fn welcome(config: &Config, here: &SignedIn) -> Page {
    let SignedIn { person, device } = here;
    // What they can still add while it is certain that it is them.
    let passkey = here.is_fresh() && person.passkeys == 0;
    let password = here.is_fresh() && !person.has_password();
    let make_passkey = Passkey {
        label: "Create a passkey",
        makes: true,
        at: "/account/passkeys",
        next: Some("/welcome"),
    };
    let set_password = does("/account/password", "Set a password");
    let why = if passkey { PASSWORD } else { "For when your passkey isn’t at hand" };
    let on = html! {
        div data-way {
            @if passkey || password {
                ul.rows {
                    @if passkey { (row(make_passkey).icon(icons::PASSKEY).about(PASSKEY)) }
                    @if password { (row(set_password).icon(icons::PASSWORD).about(why)) }
                }
                (status(None))
            }
            div.actions {
                a.filled href=(config.home) { "Continue" }
                a.text href="/account" { "Your account" }
            }
        }
    };
    // The day stays in one piece.
    let until = when::date(device.expires_at).replace(' ', "\u{a0}");
    let line = html! {
        p { "This device stays signed in until " (until) "." }
        @if passkey && password { p { "To sign in on other devices, add one of these." } }
    };
    Page::outside(format!("You’re signed in, {}", person.name), line, on, "")
}

/// Asks how much of a sign-out they mean, when an application led them here for one.
pub fn sign_out(config: &Config, app: Option<&str>, request: &Fields) -> Page {
    let carried = ["id_token_hint", "client_id", "post_logout_redirect_uri", "state"];
    let line = html! {
        @if let Some(app) = app { p { "You’re signed out of " (app) " already." } }
    };
    let leave = html! { button.whole.act type="submit" name="all" value="1" { "Sign out" } };
    let stay = html! { button.whole.act type="submit" { "Stay signed in" } };
    let answer = html! {
        form method="post" action="/session/end/confirm" {
            @for name in carried {
                @if let Some(value) = request.get(name) {
                    input type="hidden" name=(name) value=(value);
                }
            }
            ul.rows {
                (row(leave).icon(icons::SIGN_OUT).about(format!("Of every app on {}", config.rp_name)))
                (row(stay).icon(icons::STAY).about("Other apps let you in as before"))
            }
        }
    };
    Page::outside("Sign out everywhere?", line, answer, "")
}

/// After signing out: of everything, or of one app while this device stays signed in.
pub fn signed_out(config: &Config, still_here: bool) -> Page {
    let (title, line, again, label) = if still_here {
        let line = "This device is still signed in, so apps let you in again without asking.";
        ("Signed out of the app", line, "/account", "Your account")
    } else {
        ("You’re signed out", "This device has forgotten you.", "/login", "Sign in again")
    };
    let home = format!("Go to {}", config.rp_name);
    let on = html! {
        ul.rows {
            (row(leads(again, label)).icon(icons::PERSON))
            (row(leads(&config.home, &home)).icon(icons::START))
        }
    };
    Page::outside(title, html! { p { (line) } }, on, "")
}
