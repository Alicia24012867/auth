//! Where everyone looks after how they sign in, and where.

use maud::{Html, html};

use super::{
    Page, Tab,
    admin::labels,
    history, icons,
    parts::{self, Credentials, DOT, Row, ago, does, leads, part, row, status, sure_button, title},
};
use crate::{
    devices::{Device, Proof, SignedIn},
    events::Event,
    passkeys::Passkey,
    people::{Group, Person},
};

/// How a device came to be signed in.
fn came_by(proof: Proof) -> &'static str {
    match proof {
        Proof::Passkey => "by passkey",
        Proof::Password => "by password",
        Proof::Link => "by link",
        Proof::Network => "by its network",
    }
}

pub fn passkey_row(passkey: &Passkey, remove: &str) -> Row {
    let about = html! {
        "Passkey" (DOT)
        @match passkey.used_at {
            Some(at) => { "used " (ago(at)) }
            None => { "made " (ago(passkey.created_at)) }
        }
        @if passkey.synced { (DOT) "also on other devices" }
    };
    let remove = sure_button("text", remove, "Remove");
    row(&passkey.label).icon(icons::PASSKEY).about(about).end(remove)
}

/// `name` may lead to where they set another one.
pub fn password_row(name: Html, person: &Person) -> Row {
    let about = html! {
        (person.email.as_deref().unwrap_or_default())
        @if let Some(at) = person.password_at { (DOT) "set " (ago(at)) }
    };
    row(name).icon(icons::PASSWORD).about(about)
}

/// A device, with where it was seen for those who may know.
pub fn device_row(device: &Device, ip: Option<&str>) -> Row {
    let in_hand = ["iPhone", "iPad", "Android"].iter().any(|name| device.label.ends_with(name));
    let about = html! {
        "Seen " (ago(device.seen_at)) (DOT) (came_by(device.proof))
        @if let Some(ip) = ip { (DOT) (ip) }
    };
    row(&device.label).icon(if in_hand { icons::PHONE } else { icons::COMPUTER }).about(about)
}

pub fn account(
    here: &SignedIn,
    passkeys: &[Passkey],
    devices: &[Device],
    events: &[Event],
    groups: &[Group],
) -> Page {
    let SignedIn { person, device } = here;
    let has_password = person.has_password();
    // Otherwise there is nothing to show who they are with once more.
    let can_add = here.is_fresh() || person.can_confirm();
    let nothing = if has_password { "No passkey yet" } else { "No passkey and no password yet" };
    let add_passkey = parts::Passkey {
        label: "Add a passkey",
        makes: true,
        at: "/account/passkeys",
        next: Some("/account"),
    };
    let signs_in = html! {
        div data-way {
            ul.rows {
                @for passkey in passkeys {
                    (passkey_row(passkey, &format!("/account/passkeys/{}/delete", passkey.id)))
                }
                @if has_password { (password_row(leads("/account/password", "Password"), person)) }
                @if can_add {
                    (row(add_passkey).icon(icons::ADD))
                    @if !has_password {
                        (row(does("/account/password", "Add a password")).icon(icons::ADD))
                    }
                } @else {
                    (row(nothing)
                        .icon(icons::LINK)
                        .about("To add one, ask for a new link: it shows that it’s you."))
                }
            }
            (status(None))
        }
    };
    let signed_in = html! {
        ul.rows {
            @for other in devices {
                @let sign_out = format!("/account/devices/{}/delete", other.id);
                @let end = if other.id == device.id {
                    html! { span { "This one" } }
                } else {
                    sure_button("text", &sign_out, "Sign out")
                };
                (device_row(other, None).end(end))
            }
            @if devices.len() > 1 {
                (row(sure_button("whole act", "/account/devices/delete", "Sign out everywhere else"))
                    .icon(icons::SIGN_OUT))
            }
        }
    };
    let about = [person.email.clone().unwrap_or_default(), labels(&person.groups, groups)];
    let about = about.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(DOT);
    let sign_out = html! {
        form method="post" action="/logout" { button.tonal type="submit" { "Sign out" } }
    };
    let title = title(&person.name).person().line(about).action(sign_out);
    let one_way = passkeys.len() + usize::from(has_password) == 1;
    let keep_two = if one_way { "Keep two ways, in case you lose one." } else { "" };
    let body = html! {
        (part("How you sign in", keep_two, signs_in))
        (part("Your devices", "", signed_in))
        (part("Recent activity", "", history::lately(events, false, "")))
    };
    Page::inside(Tab::Account, person.is_admin(), &title, body)
}

/// Where they set an email and a password to sign in with, and take them away again.
pub fn password(person: &Person) -> Page {
    let has_password = person.has_password();
    let (words, about) = if has_password {
        ("Change your password", "This signs you out everywhere but here.")
    } else {
        ("Set a password", "You sign in with it and your email when your passkey isn’t at hand.")
    };
    let title = title(words).under(("/account", "Account")).line(about);
    let remove = sure_button("whole act danger", "/account/password/delete", "Remove the password");
    let body = html! {
        form.card method="post" action="/account/password" data-send data-way {
            (Credentials {
                email: person.email.as_deref().unwrap_or_default(),
                known: false,
                new: true,
                focus: true,
                trouble: None,
            })
            div.actions { button.filled type="submit" data-busy="Saving…" { "Save" } }
        }
        @if has_password && person.passkeys > 0 {
            section { ul.rows { (row(remove).about("You still sign in with your passkey.")) } }
        }
    };
    Page::inside(Tab::Account, person.is_admin(), &title, body)
}
