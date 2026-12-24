//! The admin pages: everything at a glance on the first, and a page for each person and app.

use maud::{Html, html};

use super::{
    Page, Place,
    account::{came_by, device_icon, passkey_line, small_button},
    ago, avatar, icons, moment, panel,
};
use crate::{
    apps::App,
    config::Config,
    devices::Device,
    events::Event,
    links::Link,
    passkeys::Passkey,
    people::{Group, Person},
    web::visitor::Visitor,
    when,
};

/// For how many days a letter may work.
pub const LINK_DAYS: [i64; 3] = [1, 7, 30];

fn page(title: &str, body: Html) -> Page {
    Page { title: title.into(), place: Place::Admin, body }
}

fn back(href: &str, label: &str) -> Html {
    html! { a.back href=(href) { (icons::BACK) (label) } }
}

/// The title of a page in the sky, with a line below it.
fn title(back: Html, title: &str, line: Html) -> Html {
    html! {
        div.title { div { (back) h1 { (title) } p { (line) } } }
    }
}

fn count(number: i64, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

pub struct Overview<'a> {
    pub admin: &'a Person,
    /// Whom the trusted networks sign in.
    pub network: Option<&'a Person>,
    pub visitor: &'a Visitor,
    pub people: &'a [Person],
    pub links: &'a [Link],
    pub groups: &'a [Group],
    pub apps: &'a [App],
    pub devices: i64,
    pub events: &'a [Event],
}

pub fn overview(all: &Overview) -> Page {
    let people = html! {
        ul.items.linked {
            @for person in all.people {
                li.off[person.disabled_at.is_some()] {
                    (avatar(person))
                    div {
                        strong {
                            a href={ "/admin/people/" (person.id) } { (person.name) }
                            @if person.id == all.admin.id { em.chip.chip-here { "you" } }
                            @if person.disabled_at.is_some() { em.chip { "off" } }
                        }
                        span {
                            @match person.seen_at {
                                Some(at) => { "Seen " (ago(at)) }
                                None => { "Never here yet" }
                            }
                        }
                    }
                    (chips(&person.groups))
                    (ways(person))
                }
            }
        }
    };
    let letters = html! {
        @if all.links.is_empty() {
            p.empty-note { "No letters are under way." }
        } @else {
            ul.items { @for link in all.links { (letter_line(link, true)) } }
        }
    };
    let networks = html! {
        p {
            @match all.network {
                Some(person) => {
                    "Whoever comes from a trusted network is signed in as "
                    a href={ "/admin/people/" (person.id) } { (person.name) } "."
                }
                None => { "Trusted networks sign no one in." }
            }
        }
        (whereabouts(all.visitor))
    };
    let apps = html! {
        @if all.apps.is_empty() {
            p.empty-note { "No doors yet: register the first app that signs people in here." }
        } @else {
            ul.items.linked {
                @for app in all.apps {
                    li {
                        span.badge { (icons::DOOR) }
                        div {
                            strong { a href={ "/admin/apps/" (app.id) } { (app.settings.name) } }
                            span { (app.id) }
                        }
                    }
                }
            }
        }
    };
    let groups = html! {
        ul.items {
            @for group in all.groups {
                li {
                    div {
                        strong { (group.label) }
                        span { (group.name) " · " (count(group.members, "person", "people")) }
                    }
                    @if group.name != "admin" {
                        (small_button(&format!("/admin/groups/{}/delete", group.name), "Delete"))
                    }
                }
            }
        }
        details.more {
            summary { (icons::PLUS) "Add a group" }
            form.fields method="post" action="/admin/groups" {
                label.field {
                    span { "Title" }
                    input name="label" required maxlength="40" placeholder="Neighbours" autocomplete="off";
                }
                label.field {
                    span { "Name, as apps see it" }
                    input name="name" required pattern="[a-z][a-z0-9\\-]{0,31}"
                        placeholder="neighbours" autocomplete="off" autocapitalize="none";
                }
                button.button.button-primary type="submit" { "Add" }
            }
        }
    };
    let add = |href: &str, label: &str| {
        html! { a.button.button-ghost.button-small href=(href) { (icons::PLUS) (label) } }
    };
    let more =
        |href: &str, label: &str| html! { a.more-link href=(href) { (label) (icons::NEXT) } };
    let line = html! {
        (count(all.people.len() as i64, "person", "people")) " · "
        (count(all.devices, "device", "devices")) " this month · "
        (count(all.apps.len() as i64, "app", "apps"))
    };
    let body = html! {
        (title(html! {}, "Admin", line))
        div.board {
            div.column.wide {
                (panel("", "People", add("/admin/people/new", "Invite someone"), people))
                (panel("", "Apps", add("/admin/apps/new", "Register an app"), apps))
                (panel("", "Lately", more("/admin/activity", "All of it"), history(all.events, true)))
            }
            div.column {
                (panel("", "Letters", html! {}, letters))
                (panel("", "Networks", more("/admin/networks", "Change"), networks))
                section.panel #groups { div.panel-head { h2 { "Groups" } } (groups) }
            }
        }
    };
    page("Admin", body)
}

fn chips(groups: &[String]) -> Html {
    html! {
        span.chips { @for group in groups { em class=(if group == "admin" { "chip chip-admin" } else { "chip" }) { (group) } } }
    }
}

/// How someone can sign in, in small drawings.
fn ways(person: &Person) -> Html {
    let passkeys = count(person.passkeys, "passkey", "passkeys");
    html! {
        span.ways-in {
            span.missing[person.passkeys == 0] title=(passkeys) { (icons::KEY) }
            @let password = if person.has_password() { "a password" } else { "no password" };
            span.missing[!person.has_password()] title=(password) { (icons::LOCK) }
        }
    }
}

fn letter_line(link: &Link, named: bool) -> Html {
    html! {
        li {
            span.badge { (icons::MAIL) }
            div {
                strong {
                    @if named { a href={ "/admin/people/" (link.person_id) } { "For " (link.person_name) } }
                    @else { "A letter" }
                }
                span { "Opens for " (moment(link.expires_at, &when::left(link.expires_at))) " more" }
            }
            (small_button(&format!("/admin/links/{}/delete", link.id), "Withdraw"))
        }
    }
}

/// Where the present request comes from, as the service sees it.
fn whereabouts(visitor: &Visitor) -> Html {
    let ip = visitor.ip.map_or_else(|| "an unknown address".into(), |ip| ip.to_string());
    html! {
        p.whereabouts.trusted[visitor.network.is_some()] {
            (icons::CLOUD)
            span {
                "You come from " code { (ip) } ", "
                @match &visitor.network {
                    Some(name) => { "in the trusted network " strong { (name) } "." }
                    None => { "which is no trusted network." }
                }
            }
        }
    }
}

pub fn networks(
    visitor: &Visitor,
    people: &[Person],
    chosen: Option<&str>,
    events: &[Event],
) -> Page {
    let choice = html! {
        form.fields method="post" action="/admin/networks" {
            label.field {
                span { "Sign in whoever comes from a trusted network as" }
                select name="person" {
                    option value="" selected[chosen.is_none()] { "No one: ask everyone for a key" }
                    @for person in people.iter().filter(|person| person.disabled_at.is_none()) {
                        option value=(person.id) selected[chosen == Some(person.id.as_str())] { (person.name) }
                    }
                }
            }
            button.button.button-primary type="submit" { "Save" }
        }
        ul.rules {
            li { (icons::CHECK) "Apps let them in at once, without a page in between." }
            li { (icons::CHECK) "It lasts 12 hours at most, and only while they are on that network." }
            li { (icons::CHECK) "It opens no admin page, and changes no passkey, password or email." }
        }
        p.warning {
            (icons::WARNING)
            span {
                "Everyone on these networks counts as that person: also whoever shares the VPN, and
                every program on those servers."
            }
        }
    };
    let list = html! {
        (whereabouts(visitor))
        p.note {
            "Which addresses are trusted is written in Caddy’s settings, in "
            code { "auth-networks.caddy" } ", where only the server’s owner can change it. Add a line there for each new address
            or range."
        }
    };
    let body = html! {
        (title(back("/admin", "Admin"), "Networks", html! { "Addresses that need no key" }))
        div.board {
            (panel("half", "Who comes in", html! {}, choice))
            div.column.half {
                (panel("", "Trusted addresses", html! {}, list))
                (panel("", "Came in lately", html! {}, history(events, true)))
            }
        }
    };
    page("Networks", body)
}

pub fn activity(person: Option<&Person>, events: &[Event], more: Option<i64>) -> Page {
    let whose = person.map(|person| format!("&person={}", person.id)).unwrap_or_default();
    let (href, label) = match person {
        Some(person) => (format!("/admin/people/{}", person.id), person.name.as_str()),
        None => ("/admin".into(), "Admin"),
    };
    let list = html! {
        (history(events, person.is_none()))
        @if let Some(before) = more {
            div.actions {
                a.button.button-ghost href={ "/admin/activity?before=" (before) (whose) } { "Earlier" }
            }
        }
    };
    let body = html! {
        (title(back(&href, label), "Activity", html! { "What happened in the last year" }))
        div.board { section.panel { (list) } }
    };
    page("Activity", body)
}

/// What happened, one line each. With `named`, each line says to whom.
pub fn history(events: &[Event], named: bool) -> Html {
    html! {
        @if events.is_empty() {
            p.empty-note { "Nothing yet." }
        } @else {
            ul.history {
                @for event in events {
                    @let (icon, words) = said(event);
                    li.alarm[event.kind == "locked"] {
                        span.badge { (icon) }
                        div {
                            p {
                                @if named && event.person_id.is_some() {
                                    @match &event.person {
                                        Some(name) => a href={ "/admin/people/" (event.person_id.as_deref().unwrap_or_default()) } { (name) },
                                        None => "Someone since deleted",
                                    }
                                    " " (words)
                                } @else {
                                    (capital(&words))
                                }
                            }
                            span {
                                (ago(event.at))
                                @if let Some(device) = &event.device { " · " (device) }
                                @if let Some(ip) = &event.ip { " · " (ip) }
                                @if let Some(actor) = &event.actor { " · by " (actor) }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

/// An event in words that follow someone's name.
fn said(event: &Event) -> (Html, String) {
    let detail = event.detail.as_deref();
    let what = detail.unwrap_or("something");
    let (icon, words) = match event.kind.as_str() {
        "app" => return (icons::DOOR, format!("went on to {what}")),
        "passkey" => (icons::KEY, "signed in with a passkey"),
        "password" => (icons::LOCK, "signed in with a password"),
        "network" => return (icons::CLOUD, format!("came in from the network {what}")),
        "invite" | "link" => (icons::MAIL, "signed in with a letter"),
        "setup" => (icons::KEY, "made a passkey with a letter"),
        "passkey-added" => (icons::KEY, "added a passkey"),
        "passkey-removed" => (icons::KEY, "lost a passkey"),
        "password-set" => (icons::LOCK, "set an email and a password"),
        "password-removed" => (icons::LOCK, "lost their password"),
        "locked" => (icons::WARNING, "had five wrong passwords in a row, so tries are paused"),
        "sign-out" => (icons::LEAVE, "signed out"),
        "device-removed" => return (icons::LEAVE, format!("was signed out on {what}")),
        "link-created" => (icons::MAIL, "was written a letter"),
        "link-withdrawn" => (icons::MAIL, "had a letter withdrawn"),
        "turned-off" => (icons::SWITCH, "was turned off"),
        "turned-on" => (icons::SWITCH, "was turned on"),
        "changed" => (icons::PERSON, "was changed"),
        "person-added" => (icons::PERSON, "was added"),
        "person-deleted" => return (icons::PERSON, format!("{what} was deleted")),
        "group-added" => return (icons::PERSON, format!("the group {what} was added")),
        "group-deleted" => return (icons::PERSON, format!("the group {what} was deleted")),
        "app-added" => return (icons::DOOR, format!("the app {what} was registered")),
        "app-changed" => return (icons::DOOR, format!("the app {what} was changed")),
        "app-secret" => return (icons::DOOR, format!("the app {what} got a new secret")),
        "app-deleted" => return (icons::DOOR, format!("the app {what} was deleted")),
        "network-set" if event.person_id.is_some() => {
            (icons::CLOUD, "was chosen for the trusted networks")
        }
        "network-set" => (icons::CLOUD, "the trusted networks were turned off"),
        other => return (icons::CLOCK, other.to_owned()),
    };
    (icon, words.into())
}

fn group_boxes(groups: &[Group], chosen: &[String], locked: bool) -> Html {
    html! {
        fieldset.choices-of {
            legend { "Groups" }
            @for group in groups {
                @let fixed = locked && group.name == "admin";
                label.check.pill {
                    input type="checkbox" name="groups" value=(group.name)
                        checked[chosen.contains(&group.name)] disabled[fixed];
                    span { (group.label) }
                }
            }
        }
    }
}

/// How long a letter works. One for an administrator does for a day.
fn days(admin: bool) -> Html {
    html! {
        @if admin {
            p.note { "It works for a day, since it opens every door." }
        } @else {
            label.field {
                span { "It works for" }
                select name="days" {
                    @for days in LINK_DAYS {
                        option value=(days) selected[days == 7] { (count(days, "day", "days")) }
                    }
                }
            }
        }
    }
}

pub fn new_person(groups: &[Group]) -> Page {
    let form = html! {
        form.fields method="post" action="/admin/people" {
            label.field {
                span { "Name" }
                input name="name" required maxlength="60" autocomplete="off" autofocus;
            }
            (group_boxes(groups, &["friends".into()], false))
            (days(false))
            button.button.button-primary type="submit" { (icons::MAIL) "Write the letter" }
        }
    };
    let how = html! {
        ol.steps {
            li { "You get a link: their letter. Send it to them yourself, such as by WeChat." }
            li { "They open it and choose how to sign in: a passkey, an email and a password, or both." }
            li { "From then on they sign in by themselves. The letter is used up." }
        }
        p.note { "A letter for an administrator works for a day at most." }
    };
    let body = html! {
        (title(back("/admin", "Admin"), "Invite someone", html! { "Everyone comes in by a letter" }))
        div.board {
            (panel("half", "Who is it?", html! {}, form))
            (panel("half", "What happens next", html! {}, how))
        }
    };
    page("Invite someone", body)
}

/// A value to copy, which is shown only this once.
fn copy_field(value: &str, label: &str) -> Html {
    html! {
        div.copy-field {
            input readonly value=(value) aria-label=(label);
            button.button.button-primary type="button" data-copy { "Copy" }
        }
    }
}

pub fn link(person: &Person, url: &str, expires_at: i64) -> Page {
    let panel = html! {
        section.panel.once {
            (copy_field(url, "Link"))
            p {
                "Send it to " (person.name) " yourself, such as by WeChat. It works once, until "
                (when::time(expires_at)) "."
            }
            p.note { "The link isn’t shown again. If it gets lost, withdraw it and write a new one." }
        }
    };
    let href = format!("/admin/people/{}", person.id);
    let line = html! { "Whoever opens it comes in as " (person.name) };
    let body = html! {
        (title(back(&href, &person.name), &format!("A letter for {}", person.name), line))
        div.board { (panel) }
    };
    page("A letter", body)
}

pub struct About<'a> {
    pub person: &'a Person,
    /// The administrator looks at their own page.
    pub itself: bool,
    pub groups: &'a [Group],
    pub links: &'a [Link],
    pub devices: &'a [Device],
    pub passkeys: &'a [Passkey],
    pub events: &'a [Event],
}

pub fn person(about: &About) -> Page {
    let About { person, .. } = about;
    let at = format!("/admin/people/{}", person.id);
    let off = person.disabled_at;
    let profile = html! {
        form.fields method="post" action=(at) {
            label.field {
                span { "Name" }
                input name="name" required maxlength="60" value=(person.name) autocomplete="off";
            }
            label.field {
                span { "Email" }
                input name="email" type="email" maxlength="120" autocomplete="off"
                    value=(person.email.as_deref().unwrap_or_default());
            }
            @if person.has_password() {
                p.note { "They sign in with this email. Without it, their password is gone too." }
            }
            (group_boxes(about.groups, &person.groups, about.itself))
            button.button.button-primary type="submit" { "Save" }
        }
    };
    let signs_in = html! {
        ul.items {
            @for passkey in about.passkeys {
                (passkey_line(passkey, &format!("/admin/passkeys/{}/delete", passkey.id)))
            }
            @if let Some(set) = person.password_at.filter(|_| person.has_password()) {
                li {
                    span.badge { (icons::LOCK) }
                    div { strong { "Password" } span { "Set " (ago(set)) } }
                    (small_button(&format!("{at}/password/delete"), "Remove"))
                }
            }
            @if !person.has_key() {
                li.empty {
                    span.badge { (icons::KEY) }
                    div {
                        strong { "No passkey and no password" }
                        span { "They need a letter to come in again." }
                    }
                }
            }
            @for link in about.links { (letter_line(link, false)) }
        }
        @if off.is_none() {
            form.fields.row method="post" action={ (at) "/link" } {
                (days(person.is_admin()))
                button.button.button-ghost type="submit" { (icons::MAIL) "Write a letter" }
            }
        }
    };
    let devices = html! {
        @if about.devices.is_empty() {
            p.empty-note { "Signed in nowhere." }
        } @else {
            ul.items {
                @for device in about.devices {
                    li {
                        span.badge { (device_icon(&device.label)) }
                        div {
                            strong { (device.label) }
                            span {
                                "Seen " (ago(device.seen_at)) " · " (came_by(device.proof))
                                " · until " (when::date(device.expires_at))
                                @if let Some(ip) = &device.ip { " · " (ip) }
                            }
                        }
                        (small_button(&format!("/admin/devices/{}/delete", device.id), "Sign out"))
                    }
                }
            }
            @if about.devices.len() > 1 {
                div.actions {
                    form method="post" action={ (at) "/devices/delete" } {
                        button.button.button-ghost type="submit" data-sure {
                            "Sign out everywhere" @if about.itself { " but here" }
                        }
                    }
                }
            }
        }
    };
    let access = html! {
        @if off.is_some() {
            p { "Turned on again, " (person.name) " can sign in as before. Letters have to be written anew." }
        } @else {
            p { "Turning " (person.name) " off signs them out everywhere at once, and every app hears of it. Nothing is lost." }
        }
        div.actions {
            @if off.is_some() {
                form method="post" action={ (at) "/on" } { button.button.button-primary type="submit" { "Turn on" } }
            } @else {
                form method="post" action={ (at) "/off" } { button.button.button-ghost type="submit" data-sure { "Turn off" } }
            }
            form method="post" action={ (at) "/delete" } { button.button.button-danger type="submit" data-sure { "Delete for good" } }
        }
    };
    let more = html! { a.more-link href={ "/admin/activity?person=" (person.id) } { "All of it" (icons::NEXT) } };
    let body = html! {
        div.title {
            (avatar(person))
            div {
                (back("/admin", "Admin"))
                h1 { (person.name) }
                p {
                    @if let Some(off) = off { "Off since " (when::date(off)) }
                    @else if let Some(seen) = person.seen_at { "Seen " (ago(seen)) " · here since " (when::date(person.created_at)) }
                    @else { "Never here yet · added " (ago(person.created_at)) }
                }
            }
        }
        div.board {
            div.column.half {
                (panel("", "Who", html! {}, profile))
                @if !about.itself { (panel("", "Access", html! {}, access)) }
            }
            div.column.half {
                (panel("", "How they sign in", html! {}, signs_in))
                (panel("", "Where they’re signed in", html! {}, devices))
                (panel("", "Lately", more, history(about.events, false)))
            }
        }
    };
    page(&person.name, body)
}

pub fn app_form(config: &Config, app: Option<&App>) -> Page {
    let settings = app.map(|app| app.settings.clone()).unwrap_or_default();
    let new = app.is_none();
    let id = app.map(|app| app.id.as_str()).unwrap_or_default();
    let at = if new { "/admin/apps".into() } else { format!("/admin/apps/{id}") };
    let form = html! {
        form.fields method="post" action=(at) {
            label.field {
                span { "Name, as people see it" }
                input name="name" required maxlength="60" value=(settings.name)
                    placeholder=(config.rp_name) autocomplete="off";
            }
            @if new {
                label.field {
                    span { "Client id, as the app knows it" }
                    input name="id" required pattern="[a-z][a-z0-9\\-]{1,31}" placeholder="blog"
                        autocomplete="off" autocapitalize="none" spellcheck="false";
                }
            }
            label.field {
                span { "Where people go back to, one address a line" }
                textarea name="redirect_uris" rows="2" required spellcheck="false"
                    placeholder="https://…/auth/callback" { (settings.redirect_uris.join("\n")) }
            }
            label.field {
                span { "Where they go after signing out, one address a line" }
                textarea name="post_logout_redirect_uris" rows="2" spellcheck="false" { (settings.post_logout_redirect_uris.join("\n")) }
            }
            label.field {
                span { "Where the app hears of sign-outs" }
                input name="backchannel_logout_uri" type="url" spellcheck="false"
                    value=(settings.backchannel_logout_uri.as_deref().unwrap_or_default());
            }
            fieldset.choices-of.lines {
                legend { "What it is" }
                label.check {
                    input type="checkbox" name="confidential" checked[new || settings.confidential];
                    span { "A server, which can keep a secret" }
                }
                label.check {
                    input type="checkbox" name="refresh" checked[new || settings.refresh_tokens];
                    span { "Stays signed in with refresh tokens" }
                }
                label.check {
                    input type="checkbox" name="native" checked[settings.native];
                    span { "Runs on someone’s own computer, at localhost" }
                }
            }
            button.button.button-primary type="submit" { @if new { "Register" } @else { "Save" } }
        }
    };
    let facts = html! {
        dl.facts {
            @if !new { dt { "Client id" } dd { code { (id) } } }
            dt { "Issuer" } dd { code { (config.issuer) } }
            dt { "Scopes" } dd { code { "openid profile email groups" } }
            dt { "Sign-in" } dd { "Authorization code, with PKCE (S256)" }
        }
        p.note { "The app finds the rest by itself, at the issuer’s " code { "/.well-known/openid-configuration" } "." }
    };
    let change = html! {
        @if settings.confidential {
            p { "A new secret replaces the old one at once, and the app needs it to go on." }
        }
        div.actions {
            @if settings.confidential {
                form method="post" action={ (at) "/secret" } { button.button.button-ghost type="submit" data-sure { "New client secret" } }
            }
            form method="post" action={ (at) "/delete" } { button.button.button-danger type="submit" data-sure { "Delete the app" } }
        }
    };
    let (name, line) = match app {
        Some(app) => (app.settings.name.as_str(), "An app that signs people in here"),
        None => ("Register an app", "Another door for the same key"),
    };
    let body = html! {
        (title(back("/admin", "Admin"), name, html! { (line) }))
        div.board {
            (panel("half", "The app", html! {}, form))
            div.column.half {
                (panel("", "For its settings", html! {}, facts))
                @if !new { (panel("", "Secret and removal", html! {}, change)) }
            }
        }
    };
    page(name, body)
}

pub fn secret(config: &Config, app: &App, secret: &str) -> Page {
    let name = &app.settings.name;
    let panel = html! {
        section.panel.once {
            (copy_field(secret, "Client secret"))
            dl.facts {
                dt { "Client id" } dd { code { (app.id) } }
                dt { "Issuer" } dd { code { (config.issuer) } }
            }
            p.note { "The secret isn’t shown again, and only a hash of it is kept here. Put it into the app’s settings now; if it gets lost, make a new one." }
        }
    };
    let href = format!("/admin/apps/{}", app.id);
    let body = html! {
        (title(back(&href, name), "Client secret", html! { "By which " (name) " shows that it is itself" }))
        div.board { (panel) }
    };
    page("Client secret", body)
}
