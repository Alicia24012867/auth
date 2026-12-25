//! The admin pages: people and their groups, apps, trusted networks and what happened, with a page
//! for each person and each app.

use maud::{Html, ToHtml, html};
use url::Url;

use super::{
    Page, Tab,
    account::{device_row, passkey_row, password_row},
    history, icons,
    parts::{
        DOT, Title, ago, avatar, does, does_now, field, leads, moment, part, row, sure_button,
        title,
    },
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

/// For how many days a link may work.
pub const LINK_DAYS: [i64; 3] = [1, 7, 30];

const PEOPLE: (&str, &str) = ("/admin", "People");
const APPS: (&str, &str) = ("/admin/apps", "Apps");

fn page(tab: Tab, title: &Title, body: impl ToHtml) -> Page {
    Page::inside(tab, true, title, body)
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// The button of a form.
fn send(label: &str) -> Html {
    html! { div.actions { button.filled type="submit" { (label) } } }
}

pub struct Everyone<'a> {
    pub admin: &'a Person,
    pub people: &'a [Person],
    /// The links that nobody has used yet.
    pub links: &'a [Link],
    pub groups: &'a [Group],
}

pub fn people(all: &Everyone) -> Page {
    let everyone = html! {
        ul.rows {
            @for person in all.people {
                @let name = html! {
                    (leads(&format!("/admin/people/{}", person.id), &person.name))
                    @if person.id == all.admin.id { " " small { "(you)" } }
                };
                (row(name).icon(avatar(&person.name)).about(state(person, all.links, all.groups)))
            }
        }
    };
    let groups = html! {
        ul.rows {
            @for group in all.groups {
                @let about = html! {
                    (count(group.members as usize, "person", "people")) (DOT) code { (group.name) }
                };
                @let delete = format!("/admin/groups/{}/delete", group.name);
                (row(&group.label).about(about).end(html! {
                    @if group.name != "admin" { (sure_button("text", &delete, "Delete")) }
                }))
            }
            (row(does("/admin/groups/new", "Add a group")))
        }
    };
    let title =
        title("People").action(html! { a.filled href="/admin/people/new" { "Invite someone" } });
    let about = "Apps see their short names, and decide what each may open.";
    page(Tab::People, &title, html! { (everyone) div #groups { (part("Groups", about, groups)) } })
}

/// How it stands with someone, and which groups they are in.
fn state(person: &Person, links: &[Link], groups: &[Group]) -> Html {
    let link = links.iter().find(|link| link.person_id == person.id);
    let labels = labels(&person.groups, groups);
    html! {
        @if let Some(off) = person.disabled_at {
            "Turned off " (ago(off))
        } @else {
            @match (person.seen_at, link) {
                (Some(at), _) => { "Seen " (ago(at)) }
                (None, None) => { "Never here" }
                (None, Some(_)) => { "Invited" }
            }
            @if person.seen_at.is_some() && !person.can_confirm() {
                (DOT) (if person.has_key() { "no passkey yet" } else { "no passkey or password yet" })
            }
            @if let Some(link) = link {
                @if person.seen_at.is_some() { (DOT) "a link" }
                ", " (left(link)) " left"
            }
        }
        @if !labels.is_empty() { (DOT) (labels) }
    }
}

/// For how long a link still works.
fn left(link: &Link) -> Html {
    moment(link.expires_at, &when::left(link.expires_at))
}

pub fn labels(names: &[String], groups: &[Group]) -> String {
    let of = |name: &String| groups.iter().find(|group| group.name == *name);
    names.iter().filter_map(of).map(|group| group.label.as_str()).collect::<Vec<_>>().join(", ")
}

pub fn new_group() -> Page {
    let label = html! {
        input name="label" required maxlength="40" placeholder=" " autocomplete="off" autofocus;
    };
    let name = html! {
        input name="name" required pattern="[a-z][a-z0-9\\-]{0,31}" placeholder="neighbours"
            autocomplete="off" autocapitalize="none" spellcheck="false";
    };
    let form = html! {
        form.card method="post" action="/admin/groups" {
            (field("Title", label, ""))
            (field("Short name", name, "Only a-z, 0-9 and -"))
            (send("Add"))
        }
    };
    let title = title("Add a group")
        .under(PEOPLE)
        .line("Apps see the short name, and decide what the group may open.");
    page(Tab::People, &title, form)
}

pub fn new_person(groups: &[Group]) -> Page {
    let name = html! {
        input name="name" required maxlength="60" placeholder=" " autocomplete="off" autofocus;
    };
    let days = html! {
        select name="days" {
            @for days in LINK_DAYS {
                option value=(days) selected[days == 7] { (count(days as usize, "day", "days")) }
            }
        }
    };
    let form = html! {
        form.card method="post" action="/admin/people" {
            (field("Name", name, ""))
            (group_boxes(groups, &["friends".into()], false))
            (field("The link works for", days, "One day at most for an administrator"))
            (send("Create the link"))
        }
    };
    let title = title("Invite someone")
        .under(PEOPLE)
        .line("You get a link to send them. With it they choose how they’ll sign in.");
    page(Tab::People, &title, form)
}

fn group_boxes(groups: &[Group], chosen: &[String], locked: bool) -> Html {
    html! {
        fieldset {
            legend { "Groups" }
            @for group in groups {
                label.check {
                    input type="checkbox" name="groups" value=(group.name)
                        checked[chosen.contains(&group.name)]
                        disabled[locked && group.name == "admin"];
                    span { (group.label) }
                }
            }
        }
    }
}

/// A value to copy, which is shown only this once.
fn to_copy(name: &str, value: &str, hint: &str) -> Html {
    html! {
        form.card {
            (field(name, html! { input readonly value=(value); }, hint))
            div.actions { button.filled type="button" data-copy { "Copy" } }
        }
    }
}

/// A new link to sign in with.
pub fn link(person: &Person, url: &str, expires_at: i64) -> Page {
    let href = format!("/admin/people/{}", person.id);
    let name = &person.name;
    let title = title(format!("A link for {name}"))
        .under((&href, name))
        .line(format!("Whoever opens it first signs in as {name}, so send it to no one else."));
    let hint = format!("Works once, until {}. It isn’t shown again.", when::time(expires_at));
    page(Tab::People, &title, to_copy("Link", url, &hint))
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
    let About { person, itself, .. } = *about;
    let at = format!("/admin/people/{}", person.id);
    let off = person.disabled_at.is_some();
    let lacks_key = !person.has_key() && about.links.is_empty();
    let why_link = match (about.links.is_empty(), person.has_key(), person.can_confirm()) {
        (true, false, _) => "They need one to sign in",
        // An administrator who has a password alone.
        (true, true, false) => "They need one to create a passkey",
        _ => "",
    };
    let signs_in = html! {
        ul.rows {
            @for passkey in about.passkeys {
                (passkey_row(passkey, &format!("/admin/passkeys/{}/delete", passkey.id)))
            }
            @if person.has_password() {
                (password_row(html! { "Password" }, person)
                    .end(sure_button("text", &format!("{at}/password/delete"), "Remove")))
            }
            @for link in about.links {
                @let withdraw = format!("/admin/links/{}/delete", link.id);
                (row("A link")
                    .icon(icons::LINK)
                    .about(html! { "Works once, " (left(link)) " left" })
                    .end(sure_button("text", &withdraw, "Withdraw")))
            }
            @if !off {
                (row(does_now(&format!("{at}/link"), "Create a link"))
                    .icon(icons::ADD)
                    .about(why_link))
            } @else if lacks_key {
                (row("").about("No passkey and no password"))
            }
        }
    };
    let everywhere = if itself { "Sign out everywhere but here" } else { "Sign out everywhere" };
    let signed_in = html! {
        ul.rows {
            @for device in about.devices {
                @let sign_out = format!("/admin/devices/{}/delete", device.id);
                (device_row(device, device.ip.as_deref())
                    .end(sure_button("text", &sign_out, "Sign out")))
            }
            @if about.devices.len() > 1 {
                (row(sure_button("whole act", &format!("{at}/devices/delete"), everywhere))
                    .icon(icons::SIGN_OUT))
            }
        }
    };
    let access = html! {
        ul.rows {
            @if off {
                (row(does_now(&format!("{at}/on"), "Turn on"))
                    .about("They can sign in again as before."))
            } @else {
                (row(sure_button("whole act", &format!("{at}/off"), "Turn off"))
                    .about("Signs them out everywhere at once. Nothing is lost."))
            }
            (row(sure_button("whole act danger", &format!("{at}/delete"), "Delete for good"))
                .about("There is no way back."))
        }
    };
    // The list below has the links, and the email of whoever signs in with it.
    let links = if person.seen_at.is_some() { &[] } else { about.links };
    let line = html! {
        (state(person, links, about.groups))
        @if let Some(email) = person.email.as_ref().filter(|_| !person.has_password()) {
            (DOT) (email)
        }
    };
    let all = row(does(&format!("/admin/activity?person={}", person.id), "All activity"));
    let title = title(&person.name)
        .under(PEOPLE)
        .person()
        .line(line)
        .action(html! { a.tonal href={ (at) "/edit" } { "Edit" } });
    let body = html! {
        (part("How they sign in", "", signs_in))
        @if !about.devices.is_empty() { (part("Their devices", "", signed_in)) }
        (part("Recent activity", "", history::lately(about.events, false, all)))
        @if !itself { (part("Access", "", access)) }
    };
    page(Tab::People, &title, body)
}

pub fn edit_person(person: &Person, itself: bool, groups: &[Group]) -> Page {
    let at = format!("/admin/people/{}", person.id);
    let name = html! {
        input name="name" required maxlength="60" value=(person.name) placeholder=" "
            autocomplete="off";
    };
    let email = html! {
        input name="email" type="email" maxlength="120" placeholder=" " autocomplete="off"
            value=(person.email.as_deref().unwrap_or_default());
    };
    let hint = if person.has_password() {
        "They sign in with it. Without it, their password is gone too."
    } else {
        ""
    };
    let form = html! {
        form.card method="post" action=(at) {
            (field("Name", name, ""))
            (field("Email", email, hint))
            (group_boxes(groups, &person.groups, itself))
            (send("Save"))
        }
    };
    let title = title(format!("Edit {}", person.name))
        .under((&at, &person.name))
        .line("Apps see the name, the email and the groups.");
    page(Tab::People, &title, form)
}

pub fn apps(config: &Config, apps: &[App]) -> Page {
    let all = html! {
        ul.rows {
            @for app in apps {
                @if app.settings.site {
                    (row(&app.settings.name).about("Built in"))
                } @else {
                    (row(leads(&format!("/admin/apps/{}", app.id), &app.settings.name))
                        .about(host(app)))
                }
            }
            @if apps.is_empty() {
                (row("None yet")
                    .about("Once an app is here, people sign in to it with their account."))
            }
        }
    };
    let title = title("Apps").action(html! { a.filled href="/admin/apps/new" { "Add an app" } });
    page(Tab::Apps, &title, html! { (all) (connecting(config, None, "")) })
}

/// Where an app lives.
fn host(app: &App) -> String {
    let address = app.settings.redirect_uris.first().and_then(|uri| Url::parse(uri).ok());
    let host = address.as_ref().and_then(|address| address.host_str());
    host.map_or_else(|| app.id.clone(), str::to_owned)
}

/// What to write into the settings of an app.
fn connecting(config: &Config, id: Option<&str>, secret: impl ToHtml) -> Html {
    let fact = |name: &str, value: &str| row(name).about(html! { code { (value) } });
    let facts = html! {
        ul.rows {
            @if let Some(id) = id { (fact("Client ID", id)) }
            (secret)
            (fact("Issuer", &config.issuer))
            (fact("Scopes", "openid profile email groups"))
            (row("Sign-in").about("Authorization code, with PKCE (S256)"))
        }
    };
    let title = if id.is_some() { "Connecting the app" } else { "Connecting an app" };
    part(title, "This goes into the app’s own settings. It finds the rest by itself.", facts)
}

pub fn app(config: &Config, app: &App) -> Page {
    let at = format!("/admin/apps/{}", app.id);
    let secret = html! {
        @if app.settings.confidential {
            (row("Client secret")
                .about("A new one replaces it at once, and the app needs it to go on.")
                .end(sure_button("text", &format!("{at}/secret"), "Make a new one")))
        }
    };
    let delete = sure_button("whole act danger", &format!("{at}/delete"), "Delete the app");
    let access = html! {
        ul.rows { (row(delete).about("No one can sign in to it any more.")) }
    };
    let title = title(&app.settings.name)
        .under(APPS)
        .line(host(app))
        .action(html! { a.tonal href={ (at) "/edit" } { "Edit" } });
    let body = html! {
        (connecting(config, Some(&app.id), secret))
        (part("Access", "", access))
    };
    page(Tab::Apps, &title, body)
}

/// Where an app is added, or changed.
pub fn edit_app(app: Option<&App>) -> Page {
    let settings = app.map(|app| app.settings.clone()).unwrap_or_default();
    let new = app.is_none();
    let at = app.map_or_else(|| "/admin/apps".into(), |app| format!("/admin/apps/{}", app.id));
    let name = html! {
        input name="name" required maxlength="60" value=(settings.name) placeholder=" "
            autocomplete="off" autofocus[new];
    };
    let client = html! {
        input name="id" required pattern="[a-z][a-z0-9\\-]{1,31}" placeholder="blog"
            autocomplete="off" autocapitalize="none" spellcheck="false";
    };
    let redirects = html! {
        textarea name="redirect_uris" rows="2" required spellcheck="false"
            placeholder="https://…/auth/callback" { (settings.redirect_uris.join("\n")) }
    };
    let after = html! {
        textarea name="post_logout_redirect_uris" rows="2" spellcheck="false" placeholder=" " {
            (settings.post_logout_redirect_uris.join("\n"))
        }
    };
    let back_channel = html! {
        input name="backchannel_logout_uri" type="url" spellcheck="false" placeholder=" "
            value=(settings.backchannel_logout_uri.as_deref().unwrap_or_default());
    };
    let boxes = [
        ("confidential", new || settings.confidential, "A server, which can keep a secret"),
        ("refresh", new || settings.refresh_tokens, "Stays signed in with refresh tokens"),
        ("native", settings.native, "Runs on someone’s own computer, at localhost"),
    ];
    let form = html! {
        form.card method="post" action=(at) {
            (field("Name", name, "As people see it when they sign in"))
            @if new { (field("Client ID", client, "Only a-z, 0-9 and -")) }
            (field("Redirect URIs", redirects, "Where people go back to, one address a line"))
            (field("Post-logout redirect URIs", after, "Where they go after signing out"))
            (field("Back-channel logout URI", back_channel, "Where the app hears of sign-outs"))
            fieldset {
                legend { "What it is" }
                @for (name, on, label) in boxes {
                    label.check { input type="checkbox" name=(name) checked[on]; span { (label) } }
                }
            }
            (send(if new { "Add" } else { "Save" }))
        }
    };
    let title = match app {
        Some(app) => title(format!("Edit {}", app.settings.name)).under((&at, &app.settings.name)),
        None => title("Add an app").under(APPS),
    };
    let title = title.line("The app’s own documentation says which addresses it needs.");
    page(Tab::Apps, &title, form)
}

pub fn secret(config: &Config, app: &App, secret: &str) -> Page {
    let href = format!("/admin/apps/{}", app.id);
    let title = title("Client secret")
        .under((&href, &app.settings.name))
        .line("Put it into the app’s settings now.");
    let hint = "It isn’t shown again, and only a hash of it is kept here. If it gets lost, make a new one.";
    let body = html! {
        (to_copy("Client secret", secret, hint))
        (connecting(config, Some(&app.id), ""))
    };
    page(Tab::Apps, &title, body)
}

pub fn networks(
    visitor: &Visitor,
    people: &[Person],
    chosen: Option<&str>,
    events: &[Event],
) -> Page {
    let choice = html! {
        select name="person" {
            option value="" selected[chosen.is_none()] { "No one: everyone signs in" }
            @for person in people.iter().filter(|person| person.disabled_at.is_none()) {
                option value=(person.id) selected[chosen == Some(person.id.as_str())] {
                    (person.name)
                }
            }
        }
    };
    let hint = "This goes for everyone who shares the VPN, and for every program on the servers.";
    let form = html! {
        form.card method="post" action="/admin/networks" {
            (field("They come in as", choice, hint))
            (send("Save"))
        }
    };
    let ip = visitor.ip.map_or_else(|| "Unknown".into(), |ip| ip.to_string());
    let from = match &visitor.network {
        Some(name) => format!("{ip}, in the trusted network {name}"),
        None => format!("{ip}, in no trusted network"),
    };
    let list = html! { "In " code { "auth-networks.caddy" } " on the server, one address a line" };
    let addresses = html! {
        ul.rows {
            (row("Where you are").about(from))
            (row("The list").about(list))
        }
    };
    let title = title("Networks").line(
        "Whoever comes from a trusted network is signed in at once, for 12 hours at most. They see \
         no admin page, and can’t change how they sign in.",
    );
    let body = html! {
        (form)
        (part("Trusted addresses", "", addresses))
        (part("Recent sign-ins", "", history::lately(events, true, "")))
    };
    page(Tab::Networks, &title, body)
}

pub fn activity(person: Option<&Person>, events: &[Event], more: Option<i64>) -> Page {
    let whose = person.map(|person| format!("&person={}", person.id)).unwrap_or_default();
    let body = html! {
        (history::by_day(events, person.is_none()))
        @if let Some(before) = more {
            @let earlier = format!("/admin/activity?before={before}{whose}");
            section { ul.rows { (row(does(&earlier, "Earlier"))) } }
        }
    };
    let (tab, title) = match person {
        Some(person) => {
            let href = format!("/admin/people/{}", person.id);
            (Tab::People, title("Activity").under((&href, &person.name)))
        }
        None => (Tab::Activity, title("Activity")),
    };
    page(tab, &title, body)
}
