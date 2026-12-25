//! The admin pages, for administrators who used a passkey here in the last 12 hours.

use anyhow::Result;
use axum::{
    Extension, Router,
    extract::{Path, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use url::Url;

use super::{
    enter,
    http::{Answer, Failure, Fields, Form, Query, escape, go},
    visitor::Visitor,
};
use crate::{
    Auth, Service,
    apps::{self, App, Settings},
    db::DAY,
    devices,
    events::{self, Note},
    links, oidc,
    pages::{Page, admin as page},
    passkeys,
    people::{self, Person},
};

pub fn routes(auth: Auth) -> Router<Auth> {
    Router::new()
        .route("/admin", get(people))
        .route("/admin/activity", get(activity))
        .route("/admin/networks", get(networks).post(save_network))
        .route("/admin/people", post(add_person))
        .route("/admin/people/new", get(new_person))
        .route("/admin/people/{id}", get(person).post(save_person))
        .route("/admin/people/{id}/edit", get(edit_person))
        .route("/admin/people/{id}/link", post(new_link))
        .route("/admin/people/{id}/off", post(turn_off))
        .route("/admin/people/{id}/on", post(turn_on))
        .route("/admin/people/{id}/delete", post(delete_person))
        .route("/admin/people/{id}/password/delete", post(remove_password))
        .route("/admin/people/{id}/devices/delete", post(sign_out_everywhere))
        .route("/admin/devices/{id}/delete", post(sign_out_device))
        .route("/admin/passkeys/{id}/delete", post(remove_passkey))
        .route("/admin/links/{id}/delete", post(withdraw_link))
        .route("/admin/groups", post(add_group))
        .route(
            "/admin/groups/new",
            get(async |State(auth): State<Auth>| show(&auth, page::new_group())),
        )
        .route("/admin/groups/{name}/delete", post(delete_group))
        .route("/admin/apps", get(apps).post(add_app))
        .route(
            "/admin/apps/new",
            get(async |State(auth): State<Auth>| show(&auth, page::edit_app(None))),
        )
        .route("/admin/apps/{id}", get(app).post(save_app))
        .route("/admin/apps/{id}/edit", get(edit_app))
        .route("/admin/apps/{id}/secret", post(new_secret))
        .route("/admin/apps/{id}/delete", post(delete_app))
        // Around all of them, so none can be forgotten.
        .layer(from_fn_with_state(auth, admins_only))
}

/// The administrator who asks.
#[derive(Clone)]
struct Admin(Person);

async fn admins_only(
    State(auth): State<Auth>,
    visitor: Visitor,
    mut request: Request,
    next: Next,
) -> Response {
    let place = back_to(&auth, request.method(), request.uri().path(), request.headers());
    let sign_in = || Failure::Go(format!("/login?next={}", escape(&place))).into_response();
    let entered = match enter(&auth, &visitor) {
        Ok(entered) => entered,
        Err(error) => return Failure::Broken(error).into_response(),
    };
    let Some(here) = entered.signed_in.clone() else { return sign_in() };
    if !here.person.is_admin() {
        let message = "These pages are for administrators.";
        return entered.with(Failure::say(StatusCode::FORBIDDEN, message).into_response());
    }
    if !here.device.has_fresh_passkey() {
        return entered.with(sign_in());
    }
    request.extensions_mut().insert(Admin(here.person));
    next.run(request).await
}

/// The page to come back to after signing in: for a form, the one it was on.
fn back_to(auth: &Service, method: &Method, path: &str, headers: &HeaderMap) -> String {
    if matches!(*method, Method::GET | Method::HEAD) {
        return path.to_owned();
    }
    let referer = headers.get(header::REFERER).and_then(|referer| referer.to_str().ok());
    referer
        .and_then(|referer| Url::parse(referer).ok())
        .filter(|referer| referer.origin().ascii_serialization() == auth.config.issuer)
        .map_or_else(|| "/admin".into(), |referer| referer.path().to_owned())
}

fn show(auth: &Service, page: Page) -> Response {
    page.show(&auth.config).into_response()
}

/// Something an administrator did, for the activity list.
struct Deed<'a> {
    admin: &'a Admin,
    visitor: &'a Visitor,
}

impl Deed<'_> {
    fn log(
        &self,
        db: &rusqlite::Connection,
        kind: &str,
        person: Option<&str>,
        detail: Option<&str>,
    ) -> Result<()> {
        let actor = Some(self.admin.0.id.as_str());
        events::log(db, kind, &Note { person, actor, detail, visitor: Some(self.visitor) })
    }
}

async fn people(State(auth): State<Auth>, Extension(admin): Extension<Admin>) -> Answer {
    let page = auth.db.with(|db| {
        let all = page::Everyone {
            admin: &admin.0,
            people: &people::list(db)?,
            links: &links::waiting(db, None)?,
            groups: &people::groups(db)?,
        };
        Ok(page::people(&all))
    })?;
    Ok(show(&auth, page))
}

const EVENTS: i64 = 60;

async fn activity(State(auth): State<Auth>, Query(query): Query) -> Answer {
    let before = query.get("before").and_then(|id| id.parse().ok());
    let person = query.text("person");
    let page = auth.db.with(|db| {
        let person = person.map(|id| people::find(db, id)).transpose()?.flatten();
        let id = person.as_ref().map(|person| person.id.as_str());
        let events = events::list(db, id, before, EVENTS)?;
        let more = events.last().filter(|_| events.len() as i64 == EVENTS).map(|last| last.id);
        Ok(page::activity(person.as_ref(), &events, more))
    })?;
    Ok(show(&auth, page))
}

async fn networks(State(auth): State<Auth>, visitor: Visitor) -> Answer {
    let page = auth.db.with(|db| {
        let chosen = devices::network_person(db)?;
        let events = events::of_kind(db, "network", 5)?;
        Ok(page::networks(&visitor, &people::list(db)?, chosen.as_deref(), &events))
    })?;
    Ok(show(&auth, page))
}

async fn save_network(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Form(form): Form,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let chosen = form.text("person");
    let endings = auth.db.attempt(|db| {
        if let Some(id) = chosen
            && people::active(db, id)?.is_none()
        {
            return Err(Failure::missing("person"));
        }
        if devices::network_person(db)?.as_deref() != chosen {
            deed.log(db, "network-set", chosen, None)?;
        }
        Ok(devices::set_network_person(db, chosen)?)
    })?;
    auth.tell(endings);
    Ok(go("/admin/networks"))
}

async fn new_person(State(auth): State<Auth>) -> Answer {
    let page = auth.db.with(|db| Ok(page::new_person(&people::groups(db)?)))?;
    Ok(show(&auth, page))
}

fn name_of(form: &Fields) -> Result<&str, Failure> {
    let name = form.text("name").unwrap_or_default();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(Failure::bad("A name is 1 to 60 characters."));
    }
    Ok(name)
}

fn groups_of(db: &rusqlite::Connection, form: &Fields) -> Result<Vec<String>> {
    let known = people::groups(db)?;
    let is_known = |name: &&String| known.iter().any(|group| group.name == **name);
    Ok(form.all("groups").iter().filter(is_known).cloned().collect())
}

fn find(db: &rusqlite::Connection, id: &str) -> Result<Person, Failure> {
    people::find(db, id)?.ok_or_else(|| Failure::missing("person"))
}

/// Makes a link for `person`, which this page shows once. One for an administrator opens
/// everything there is, so it lasts a day at most.
fn link_page(
    auth: &Service,
    deed: &Deed,
    db: &rusqlite::Connection,
    person: &Person,
    form: &Fields,
) -> Result<Page> {
    let days = form.get("days").and_then(|days| days.parse::<i64>().ok());
    let days = days.filter(|days| page::LINK_DAYS.contains(days)).unwrap_or(7);
    let days = if person.is_admin() { 1 } else { days };
    let (path, expires_at) = links::create(db, &person.id, days * DAY)?;
    deed.log(db, "link-created", Some(&person.id), None)?;
    Ok(page::link(person, &auth.config.url(&path), expires_at))
}

async fn add_person(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Form(form): Form,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let name = name_of(&form)?;
    let page = auth.db.change(|db| {
        let person = people::create(db, name, &groups_of(db, &form)?)?;
        deed.log(db, "person-added", Some(&person.id), None)?;
        link_page(&auth, &deed, db, &person, &form)
    })?;
    Ok(show(&auth, page))
}

async fn person(
    State(auth): State<Auth>,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let page = auth.db.attempt(|db| {
        let person = find(db, &id)?;
        Ok::<_, Failure>(page::person(&page::About {
            itself: person.id == admin.0.id,
            groups: &people::groups(db)?,
            links: &links::waiting(db, Some(&id))?,
            devices: &devices::of(db, &id)?,
            passkeys: &passkeys::of(db, &id)?,
            events: &events::list(db, Some(&id), None, 5)?,
            person: &person,
        }))
    })?;
    Ok(show(&auth, page))
}

async fn edit_person(
    State(auth): State<Auth>,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let page = auth.db.attempt(|db| {
        let person = find(db, &id)?;
        let itself = person.id == admin.0.id;
        Ok::<_, Failure>(page::edit_person(&person, itself, &people::groups(db)?))
    })?;
    Ok(show(&auth, page))
}

async fn save_person(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
    Form(form): Form,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let name = name_of(&form)?;
    let email = form.text("email");
    if email.is_some_and(|email| !people::is_email(email)) {
        return Err(Failure::bad("That doesn’t look like an email address."));
    }
    auth.db.attempt(|db| {
        let person = find(db, &id)?;
        if let Some(email) = email
            && people::by_email(db, email)?.is_some_and(|other| other.id != person.id)
        {
            return Err(Failure::bad("Someone else here uses that email."));
        }
        let mut groups = groups_of(db, &form)?;
        // No one takes themself out of the admin group, and so locks everyone out.
        if person.id == admin.0.id && !groups.iter().any(|group| group == "admin") {
            groups.push("admin".into());
        }
        people::update(db, &person.id, name, email, &groups)?;
        Ok(deed.log(db, "changed", Some(&person.id), None)?)
    })?;
    Ok(go(&format!("/admin/people/{id}")))
}

async fn new_link(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
    Form(form): Form,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let page = auth.db.attempt(|db| {
        let person = find(db, &id)?;
        if person.disabled_at.is_some() {
            return Err(Failure::bad(format!("{} is turned off.", person.name)));
        }
        Ok(link_page(&auth, &deed, db, &person, &form)?)
    })?;
    Ok(show(&auth, page))
}

/// Someone other than the administrator who asks, who can't turn off or delete themself.
fn find_other(db: &rusqlite::Connection, admin: &Admin, id: &str) -> Result<Person, Failure> {
    if id == admin.0.id {
        return Err(Failure::bad("You can’t do that to yourself."));
    }
    find(db, id)
}

async fn turn_off(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let endings = auth.db.attempt(|db| {
        let person = find_other(db, &admin, &id)?;
        people::set_disabled(db, &person.id, true)?;
        links::delete_of(db, &person.id)?;
        deed.log(db, "turned-off", Some(&person.id), None)?;
        Ok::<_, Failure>(devices::end_all(db, &person.id, None)?)
    })?;
    auth.tell(endings);
    Ok(go(&format!("/admin/people/{id}")))
}

async fn turn_on(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    auth.db.attempt(|db| {
        let person = find_other(db, &admin, &id)?;
        people::set_disabled(db, &person.id, false)?;
        Ok::<_, Failure>(deed.log(db, "turned-on", Some(&person.id), None)?)
    })?;
    Ok(go(&format!("/admin/people/{id}")))
}

async fn delete_person(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let endings = auth.db.attempt(|db| {
        let person = find_other(db, &admin, &id)?;
        let endings = devices::end_all(db, &person.id, None)?;
        if devices::network_person(db)?.as_ref() == Some(&person.id) {
            devices::set_network_person(db, None)?;
        }
        people::delete(db, &person.id)?;
        deed.log(db, "person-deleted", None, Some(&person.name))?;
        Ok::<_, Failure>(endings)
    })?;
    auth.tell(endings);
    Ok(go("/admin"))
}

async fn remove_password(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    auth.db.attempt(|db| {
        let person = find(db, &id)?;
        people::remove_password(db, &person.id)?;
        Ok::<_, Failure>(deed.log(db, "password-removed", Some(&person.id), None)?)
    })?;
    Ok(go(&format!("/admin/people/{id}")))
}

async fn sign_out_everywhere(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let here = auth.db.with(|db| devices::current(db, &visitor))?;
    let here = here.map(|here| here.device.id);
    let endings = auth.db.attempt(|db| {
        let person = find(db, &id)?;
        deed.log(db, "device-removed", Some(&person.id), Some("every device"))?;
        Ok::<_, Failure>(devices::end_all(db, &person.id, here.as_deref())?)
    })?;
    auth.tell(endings);
    Ok(go(&format!("/admin/people/{id}")))
}

async fn sign_out_device(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let (person, endings) = auth.db.attempt(|db| {
        let device = devices::find(db, &id)?.ok_or_else(|| Failure::Go("/admin".into()))?;
        deed.log(db, "device-removed", Some(&device.person_id), Some(&device.label))?;
        Ok::<_, Failure>((device.person_id, devices::end(db, &id)?))
    })?;
    auth.tell(endings);
    Ok(go(&format!("/admin/people/{person}")))
}

async fn remove_passkey(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let person = auth.db.attempt(|db| {
        let owner = passkeys::owner(db, &id)?.ok_or_else(|| Failure::Go("/admin".into()))?;
        // Without their last passkey, an administrator can't open these pages again.
        if owner == admin.0.id && admin.0.passkeys == 1 {
            let message = "This is your only passkey. Add another before you remove it.";
            return Err(Failure::say(StatusCode::CONFLICT, message));
        }
        passkeys::delete(db, &id, &owner)?;
        deed.log(db, "passkey-removed", Some(&owner), None)?;
        Ok(owner)
    })?;
    Ok(go(&format!("/admin/people/{person}")))
}

async fn withdraw_link(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    auth.db.change(|db| match links::delete(db, &id)? {
        Some(person) => deed.log(db, "link-withdrawn", Some(&person), None),
        None => Ok(()),
    })?;
    // Back to the person's page.
    Ok(go(&back_to(&auth, &Method::POST, "", &headers)))
}

async fn add_group(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Form(form): Form,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let name = form.text("name").unwrap_or_default();
    let label = form.text("label").unwrap_or_default();
    if !people::is_plain_name(name, 1) {
        return Err(Failure::bad("A group’s name is a-z, 0-9 and -, and starts with a letter."));
    }
    if label.is_empty() || label.chars().count() > 40 {
        return Err(Failure::bad("A group needs a title of at most 40 characters."));
    }
    auth.db.attempt(|db| {
        if people::groups(db)?.iter().any(|group| group.name == name) {
            return Err(Failure::bad("There is already a group with that name."));
        }
        people::create_group(db, name, label)?;
        Ok(deed.log(db, "group-added", None, Some(label))?)
    })?;
    Ok(go("/admin#groups"))
}

async fn delete_group(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(name): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    if name == "admin" {
        return Err(Failure::bad("The admin group stays."));
    }
    auth.db.change(|db| {
        people::delete_group(db, &name)?;
        deed.log(db, "group-deleted", None, Some(&name))
    })?;
    Ok(go("/admin#groups"))
}

fn app_of(id: &str, form: &Fields) -> Result<App, Failure> {
    let lines = |name| -> Vec<String> {
        form.get(name).unwrap_or_default().split_whitespace().map(str::to_owned).collect()
    };
    let app = App {
        id: id.to_owned(),
        settings: Settings {
            name: form.text("name").unwrap_or_default().to_owned(),
            redirect_uris: lines("redirect_uris"),
            post_logout_redirect_uris: lines("post_logout_redirect_uris"),
            backchannel_logout_uri: form.text("backchannel_logout_uri").map(str::to_owned),
            refresh_tokens: form.has("refresh"),
            native: form.has("native"),
            confidential: form.has("confidential"),
        },
    };
    app.trouble().map_or(Ok(app), |trouble| Err(Failure::bad(trouble)))
}

async fn apps(State(auth): State<Auth>) -> Answer {
    let page = auth.db.with(|db| Ok(page::apps(&auth.config, &apps::list(db)?)))?;
    Ok(show(&auth, page))
}

fn find_app(db: &rusqlite::Connection, id: &str) -> Result<App, Failure> {
    apps::find(db, id)?.ok_or_else(|| Failure::missing("app"))
}

async fn add_app(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Form(form): Form,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let app = app_of(form.text("id").unwrap_or_default(), &form)?;
    let secret = auth.db.attempt(|db| {
        if apps::find(db, &app.id)?.is_some() {
            return Err(Failure::bad("There is already an app with that id."));
        }
        deed.log(db, "app-added", None, Some(&app.settings.name))?;
        Ok(apps::save(db, &app, false)?)
    })?;
    Ok(after_saving(&auth, &app, secret))
}

fn after_saving(auth: &Service, app: &App, secret: Option<String>) -> Response {
    match secret {
        Some(secret) => show(auth, page::secret(&auth.config, app, &secret)),
        None => go(&format!("/admin/apps/{}", app.id)),
    }
}

async fn app(State(auth): State<Auth>, Path(id): Path<String>) -> Answer {
    let app = auth.db.attempt(|db| find_app(db, &id))?;
    Ok(show(&auth, page::app(&auth.config, &app)))
}

async fn edit_app(State(auth): State<Auth>, Path(id): Path<String>) -> Answer {
    let app = auth.db.attempt(|db| find_app(db, &id))?;
    Ok(show(&auth, page::edit_app(Some(&app))))
}

async fn save_app(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
    Form(form): Form,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let app = app_of(&id, &form)?;
    let secret = auth.db.attempt(|db| {
        find_app(db, &id)?;
        deed.log(db, "app-changed", None, Some(&app.settings.name))?;
        Ok::<_, Failure>(apps::save(db, &app, false)?)
    })?;
    Ok(after_saving(&auth, &app, secret))
}

async fn new_secret(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let (app, secret) = auth.db.attempt(|db| {
        let app = find_app(db, &id)?;
        deed.log(db, "app-secret", None, Some(&app.settings.name))?;
        let secret = apps::save(db, &app, true)?;
        Ok::<_, Failure>((app, secret))
    })?;
    Ok(after_saving(&auth, &app, secret))
}

async fn delete_app(
    State(auth): State<Auth>,
    visitor: Visitor,
    Extension(admin): Extension<Admin>,
    Path(id): Path<String>,
) -> Answer {
    let deed = Deed { admin: &admin, visitor: &visitor };
    let endings = auth.db.attempt(|db| {
        let app = find_app(db, &id)?;
        let endings = oidc::logout::endings(db, oidc::logout::Of::App(&id))?;
        apps::delete(db, &id)?;
        deed.log(db, "app-deleted", None, Some(&app.settings.name))?;
        Ok::<_, Failure>(endings)
    })?;
    auth.tell(endings);
    Ok(go("/admin/apps"))
}
