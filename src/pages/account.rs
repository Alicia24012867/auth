//! Where everyone looks after how they sign in, and where.

use maud::{Html, html};

use super::{Page, PasskeyButton, Place, ago, avatar, credentials, icons, panel, status};
use crate::{
    devices::{Device, Proof, SignedIn},
    events::Event,
    pages::admin::history,
    passkeys::Passkey,
    when,
};

pub fn device_icon(label: &str) -> Html {
    let small = ["iPhone", "iPad", "Android"].iter().any(|name| label.ends_with(name));
    if small { icons::PHONE } else { icons::LAPTOP }
}

/// How a device came to be signed in.
pub fn came_by(proof: Proof) -> &'static str {
    match proof {
        Proof::Passkey => "by passkey",
        Proof::Password => "by password",
        Proof::Link => "by letter",
        Proof::Network => "by its network",
    }
}

/// A button that asks to be pressed twice, once there is a script to see to it.
pub fn small_button(action: &str, label: &str) -> Html {
    html! {
        form method="post" action=(action) {
            button.text-button type="submit" data-sure { (label) }
        }
    }
}

pub fn passkey_line(passkey: &Passkey, action: &str) -> Html {
    html! {
        li {
            span.badge { (icons::KEY) }
            div {
                strong { (passkey.label) }
                span {
                    @match passkey.used_at {
                        Some(at) => { "Used " (ago(at)) }
                        None => { "Made " (ago(passkey.created_at)) }
                    }
                    @if passkey.synced { " · on all your devices" }
                }
            }
            (small_button(action, "Remove"))
        }
    }
}

pub fn account(
    here: &SignedIn,
    passkeys: &[Passkey],
    devices: &[Device],
    events: &[Event],
) -> Page {
    let SignedIn { person, device } = here;
    let fresh = device.is_fresh();
    // Without a passkey or a password, there is nothing to show once more.
    let stuck = !fresh && !person.has_key();
    let has_password = person.has_password();
    let email = person.email.as_deref().unwrap_or_default();
    let signs_in = html! {
        ul.items {
            @for passkey in passkeys {
                (passkey_line(passkey, &format!("/account/passkeys/{}/delete", passkey.id)))
            }
            @if passkeys.is_empty() {
                li.empty {
                    span.badge { (icons::KEY) }
                    div {
                        strong { "No passkey yet" }
                        span { "With one, your fingerprint or face signs you in." }
                    }
                }
            }
            li.empty[!has_password] {
                span.badge { (icons::LOCK) }
                div {
                    @if let Some(at) = person.password_at.filter(|_| has_password) {
                        strong { (email) }
                        span { "Password set " (ago(at)) }
                    } @else {
                        strong { "No password yet" }
                        span { "With an email and a password, you can sign in in any browser." }
                    }
                }
                @if has_password { (small_button("/account/password/delete", "Remove")) }
            }
        }
        @if stuck {
            p.note { "To add a passkey or a password here, ask for a new letter: it shows that it’s you." }
        } @else {
            div.way {
                div.actions {
                    (PasskeyButton {
                        label: html! { "Add a passkey" },
                        makes: true,
                        at: "/account/passkeys",
                        next: Some("/account"),
                        class: "button button-ghost",
                    }.show())
                    @if !fresh {
                        a.button.button-ghost href="/login?again=1&next=%2Faccount" {
                            (icons::LOCK) @if has_password { "Change the password" } @else { "Set a password" }
                        }
                    }
                }
                (status())
            }
            @if fresh {
                details.more {
                    summary { (icons::LOCK) @if has_password { "Change the email or password" } @else { "Set an email and a password" } }
                    form.way.fields method="post" action="/account/password" data-send {
                        input type="hidden" name="next" value="/account";
                        (credentials(email, true))
                        @if has_password { p.note { "This signs you out everywhere but here." } }
                        button.button.button-primary type="submit" { "Save" }
                        (status())
                    }
                }
            }
        }
    };
    let signed_in = html! {
        ul.items {
            @for other in devices {
                li {
                    span.badge { (device_icon(&other.label)) }
                    div {
                        strong {
                            (other.label)
                            @if other.id == device.id { em.chip.chip-here { "this one" } }
                        }
                        span {
                            "Seen " (ago(other.seen_at)) " · since " (when::date(other.created_at)) ", "
                            (came_by(other.proof))
                        }
                    }
                    @if other.id != device.id {
                        (small_button(&format!("/account/devices/{}/delete", other.id), "Sign out"))
                    }
                }
            }
        }
        @if devices.len() > 1 {
            div.actions {
                form method="post" action="/account/devices/delete" {
                    button.button.button-ghost type="submit" data-sure { "Sign out everywhere else" }
                }
            }
        }
    };
    let body = html! {
        div.title {
            (avatar(person))
            div {
                h1 { (person.name) }
                p {
                    @if person.groups.is_empty() { "In no groups yet" }
                    @else { "In " (person.groups.join(", ")) }
                }
            }
        }
        div.board {
            (panel("half", "How you sign in", html! {}, signs_in))
            (panel("half", "Where you’re signed in", html! {}, signed_in))
            (panel("", "Lately", html! {}, history(events, false)))
        }
    };
    let place = Place::Account { admin: person.is_admin() };
    Page { title: person.name.clone(), place, body }
}
