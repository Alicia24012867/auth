//! What the pages look like. The sign-in pages are cards before a painted door, which opens to
//! whoever is signed in; the account and admin pages lie behind it.

pub mod account;
pub mod admin;
pub mod icons;
pub mod signin;

use axum::response;
use maud::{DOCTYPE, Html, html};

use crate::{config::Config, people::Person, web::assets::lasting, when};

/// How the door in the painting stands. One that opens or closes does so as the page comes.
#[derive(Clone, Copy)]
pub enum Door {
    Shut,
    Opens,
    Open,
    Closes,
}

impl Door {
    fn name(self) -> &'static str {
        match self {
            Door::Shut => "shut",
            Door::Opens => "opens",
            Door::Open => "open",
            Door::Closes => "closes",
        }
    }
}

pub enum Place {
    /// Before the door, with a card.
    Outside(Door),
    /// Behind it, where everyone has a page of their own; administrators see the way to theirs.
    Account {
        admin: bool,
    },
    Admin,
}

pub struct Page {
    pub title: String,
    pub place: Place,
    pub body: Html,
}

impl Page {
    fn outside(title: impl Into<String>, door: Door, body: Html) -> Page {
        Page { title: title.into(), place: Place::Outside(door), body }
    }

    /// The whole page, as a browser gets it.
    pub fn show(self, config: &Config) -> response::Html<String> {
        let outside = matches!(self.place, Place::Outside(_));
        // The browser's own bar takes the colour at the top of the page.
        let (by_day, by_night) =
            if outside { ("#58a3fc", "#010f42") } else { ("#8abffd", "#051c61") };
        let markup = html! {
            (DOCTYPE)
            html lang="en" class=(if outside { "at-door" } else { "inside" }) {
                head {
                    meta charset="utf-8";
                    meta name="viewport"
                        content="width=device-width, initial-scale=1, viewport-fit=cover";
                    meta name="color-scheme" content="light dark";
                    meta name="theme-color" content=(by_day) media="(prefers-color-scheme: light)";
                    meta name="theme-color" content=(by_night) media="(prefers-color-scheme: dark)";
                    meta name="robots" content="noindex, nofollow";
                    title { (self.title) " · " (config.rp_name) }
                    link rel="icon" href=(lasting("favicon.svg")) type="image/svg+xml";
                    link rel="stylesheet" href=(lasting("style.css"));
                    script src=(lasting("auth.js")) defer {}
                }
                body {
                    (sky(&self.place))
                    (header(config, &self.place))
                    main.page { (self.body) }
                }
            }
        };
        response::Html(markup.into_string())
    }
}

/// One of the pictures of public/, by day or by night as the system is set.
fn picture(name: &str, first: bool) -> Html {
    let at = |time: &str, kind: &str| lasting(&format!("{name}-{time}.{kind}"));
    html! {
        picture class=(name) {
            source srcset=(at("night", "avif")) type="image/avif"
                media="(prefers-color-scheme: dark)";
            source srcset=(at("night", "webp")) type="image/webp"
                media="(prefers-color-scheme: dark)";
            source srcset=(at("day", "avif")) type="image/avif";
            img src=(at("day", "webp")) alt="" fetchpriority=(if first { "high" } else { "low" });
        }
    }
}

/// What is behind a page. Outside it is a door in the clouds, shut to whoever isn't signed in.
/// Over the painted door lies a real one: its leaf turns on its hinges, and beyond it other doors
/// stand on islands in the sky, as many as there are apps to come. The pages behind the door have
/// those islands over them.
fn sky(place: &Place) -> Html {
    html! {
        div.sky aria-hidden="true" {
            @if let Place::Outside(door) = place {
                div.painting data-door=(door.name()) {
                    (picture("door", true))
                    b.spill {}
                    div.doorway { (picture("beyond", false)) b {} (picture("leaf", false)) }
                    div.gust { i {} i {} i {} i {} i {} i {} i {} }
                }
            } @else {
                (picture("islands", true))
            }
            i {} i {} i {} i {} i {}
        }
    }
}

fn header(config: &Config, place: &Place) -> Html {
    let at = |here: bool| here.then_some("true");
    html! {
        header.site-header {
            div.edge {}
            div.header-inner {
                a.brand href="/" {
                    span.brand-symbol { (icons::star()) }
                    span { (config.brand()) span.brand-dot { "." } }
                }
                @if let Place::Outside(_) = place {
                    span.brand-note { "Accounts" }
                } @else {
                    nav.ways {
                        a href="/account" aria-current=[at(matches!(place, Place::Account { .. }))] { "Account" }
                        @if !matches!(place, Place::Account { admin: false }) {
                            a href="/admin" aria-current=[at(matches!(place, Place::Admin))] { "Admin" }
                        }
                        form method="post" action="/logout" {
                            button type="submit" { (icons::LEAVE) span { "Sign out" } }
                        }
                    }
                }
            }
        }
    }
}

fn eyebrow(text: &str) -> Html {
    html! { p.eyebrow { span {} (text) } }
}

/// What went wrong, on a page of its own.
pub fn trouble(message: &str) -> Page {
    let body = html! {
        section.card {
            (eyebrow("Sorry"))
            h1 { "That didn’t work" }
            p { (message) }
            div.actions { a.button.button-ghost href="/" { "To the front door" } }
        }
    };
    Page::outside("Sorry", Door::Shut, body)
}

/// A moment, as people say it, with the exact time to look at.
fn moment(at: i64, words: &str) -> Html {
    html! { time datetime=(when::machine(at)) title=(when::time(at)) { (words) } }
}

fn ago(at: i64) -> Html {
    moment(at, &when::ago(at))
}

/// Where the script says how it goes with the buttons and forms beside it.
fn status() -> Html {
    html! { p.status data-status role="status" aria-live="polite" {} }
}

/// A button that makes a passkey, or signs in with one.
struct PasskeyButton<'a> {
    label: Html,
    /// Whether it makes one.
    makes: bool,
    /// The address that asks for it: /options and /verify under this one.
    at: &'a str,
    next: Option<&'a str>,
    class: &'a str,
}

impl PasskeyButton<'_> {
    fn show(&self) -> Html {
        html! {
            button class=(self.class) type="button" data-passkey=(if self.makes { "make" } else { "use" })
                data-at=(self.at) data-next=[self.next] {
                (icons::KEY) span { (self.label) }
            }
            p.note data-no-passkey hidden {
                "This browser can’t use passkeys. Open the page in Safari, Chrome, Edge or Firefox."
            }
        }
    }
}

/// The fields for an email and a password. A new password comes with a hint.
fn credentials(email: &str, new: bool) -> Html {
    let (mail, word) =
        if new { ("email", "new-password") } else { ("username webauthn", "current-password") };
    html! {
        label.field {
            span { "Email" }
            input name="email" type="email" value=(email) autocomplete=(mail) required
                maxlength="120" autocapitalize="none" spellcheck="false";
        }
        div.field {
            label for="password" { @if new { "New password" } @else { "Password" } }
            div.secret {
                input #password name="password" type="password" autocomplete=(word) required
                    maxlength="128" aria-describedby=[new.then_some("password-hint")];
                button type="button" data-peek hidden aria-pressed="false"
                    aria-label="Show the password" { (icons::EYE) }
            }
            @if new { p.note #password-hint { (crate::web::signin::password_hint()) } }
        }
    }
}

/// Someone's own little door, with their initial on it, in one of a few colours that stays theirs.
fn avatar(person: &Person) -> Html {
    let first = person.name.chars().next().unwrap_or('?');
    let hue = person.id.bytes().fold(0u32, |sum, byte| sum.wrapping_mul(31) + u32::from(byte)) % 6;
    // The font for titles has no letters beyond these.
    let plain = if first > '\u{24F}' { " plain" } else { "" };
    let class = format!("avatar hue-{hue}{plain}");
    html! { span class=(class) aria-hidden="true" { (first.to_uppercase()) } }
}

/// A part of a page behind the door.
fn panel(class: &str, title: &str, head: Html, body: Html) -> Html {
    html! {
        section class=(format!("panel {class}")) {
            div.panel-head { h2 { (title) } (head) }
            (body)
        }
    }
}
