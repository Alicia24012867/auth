//! What happened, in words.

use maud::{Html, ToHtml, html};

use super::parts::{DOT, ago, moment, part, row};
use crate::{events::Event, when};

/// The newest events and how long ago each was, with `more` below them. With `named`, a line says
/// to whom it happened.
pub fn lately(events: &[Event], named: bool, more: impl ToHtml) -> Html {
    html! { ul.rows { (lines(events, named, |event| ago(event.at))) (more) } }
}

/// A part of the page for each day, with the time of each event.
pub fn by_day(events: &[Event], named: bool) -> Html {
    let at = |event: &Event| moment(event.at, &when::clock(event.at));
    let list = |events| html! { ul.rows { (lines(events, named, at)) } };
    html! {
        @for events in events.chunk_by(|one, next| when::day(one.at) == when::day(next.at)) {
            (part(&when::day(events[0].at), "", list(events)))
        }
        @if events.is_empty() { (list(events)) }
    }
}

fn lines(events: &[Event], named: bool, at: impl Fn(&Event) -> Html) -> Html {
    html! {
        @if events.is_empty() { (row("").about("Nothing yet")) }
        // What happened again and again takes one line, with the last time it did.
        @for same in events.chunk_by(is_same) {
            @let words = html! {
                (words(&same[0], named))
                @if same.len() > 1 { ", " (same.len()) " times" }
            };
            (row(words).about(circumstances(&same[0])).end(at(&same[0])))
        }
    }
}

fn is_same(one: &Event, next: &Event) -> bool {
    let about = |event: &Event| {
        let Event { kind, person_id, actor, detail, ip, device, .. } = event;
        (kind.clone(), person_id.clone(), actor.clone(), detail.clone(), ip.clone(), device.clone())
    };
    about(one) == about(next)
}

/// On which device it was, from where, and who did it, if it was an administrator.
fn circumstances(event: &Event) -> String {
    let actor = event.actor.as_ref().map(|actor| format!("by {actor}"));
    [event.device.clone(), event.ip.clone(), actor]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(DOT)
}

fn words(event: &Event, named: bool) -> Html {
    let words = said(event);
    html! {
        @if named && let Some(id) = &event.person_id {
            @match &event.person {
                Some(name) => a href={ "/admin/people/" (id) } { (name) },
                None => "Someone since deleted",
            }
            " " (words)
        } @else {
            (capital(&words))
        }
    }
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

/// An event in words that follow someone's name.
fn said(event: &Event) -> String {
    let what = event.detail.as_deref().unwrap_or("something");
    let by_another = event.actor.is_some();
    let words = match event.kind.as_str() {
        "app" => return format!("signed in to {what}"),
        "passkey" => "signed in with a passkey",
        "password" => "signed in with a password",
        "network" => return format!("signed in from the network {what}"),
        "invite" | "link" => "signed in with a link",
        "setup" => "created a passkey with a link",
        "passkey-added" => "added a passkey",
        "passkey-removed" if by_another => "had a passkey removed",
        "passkey-removed" => "removed a passkey",
        "password-set" => "set an email and a password",
        "password-removed" if by_another => "had the password removed",
        "password-removed" => "removed the password",
        "locked" => "had five wrong passwords in a row, so tries are paused",
        "sign-out" => "signed out",
        "device-removed" => return format!("was signed out on {what}"),
        "link-created" => "got a link to sign in with",
        "link-withdrawn" => "had a link withdrawn",
        "turned-off" => "was turned off",
        "turned-on" => "was turned on",
        "changed" => "was changed",
        "person-added" => "was added",
        "person-deleted" => return format!("{what} was deleted"),
        "group-added" => return format!("the group {what} was added"),
        "group-deleted" => return format!("the group {what} was deleted"),
        "app-added" => return format!("the app {what} was added"),
        "app-changed" => return format!("the app {what} was changed"),
        "app-secret" => return format!("the app {what} got a new secret"),
        "app-deleted" => return format!("the app {what} was deleted"),
        "network-set" if event.person_id.is_some() => "was chosen for the trusted networks",
        "network-set" => "the trusted networks were turned off",
        other => other,
    };
    words.into()
}
