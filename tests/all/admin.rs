//! The admin pages: people, links, groups, applications and what happened.

use auth::db::DAY;
use reqwest::Method;

use crate::site::{How, PASSWORD, Site};

#[tokio::test]
async fn the_pages_are_for_administrators() {
    let site = Site::start().await;
    let (_, mei) = site.with_passkey("Mei", &["family"]).await;
    let nobody = site.browser();
    let paths = [
        "/admin",
        "/admin/people/new",
        "/admin/groups/new",
        "/admin/apps",
        "/admin/networks",
        "/admin/activity",
    ];
    for path in paths {
        mei.open(path).await.says(403, "These pages are for administrators.");
        let ask = format!("/login?next={}", path.replace('/', "%2F"));
        nobody.open(path).await.goes_to(&ask);
    }
    mei.submit("/admin/people", &[("name", "Mallory")]).await.says(403, "for administrators");
    mei.submit("/admin/groups/family/delete", &[]).await.says(403, "for administrators");
    nobody.submit("/admin/people", &[("name", "Mallory")]).await.goes_to("/login?next=%2Fadmin");
    assert_eq!(site.ask::<i64>("SELECT count(*) FROM people"), 1);
}

#[tokio::test]
async fn someone_new_comes_with_a_link() {
    let site = Site::start().await;
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let form =
        [("name", " Mei Lin "), ("groups", "family"), ("groups", "nonsense"), ("days", "30")];
    let page = admin.submit("/admin/people", &form).await;
    page.says(200, "A link for Mei Lin");
    let link = page.between(r#"value="https://auth.example.com"#, "\"");
    assert!(link.starts_with("/join/"), "{link}");
    let lasts = "SELECT expires_at - created_at FROM links ORDER BY created_at DESC, rowid DESC";
    assert_eq!(site.ask::<i64>(lasts), 30 * DAY);
    let groups = "SELECT group_concat(group_name) FROM memberships JOIN people ON id = person_id
                  WHERE name = 'Mei Lin'";
    assert_eq!(site.ask::<String>(groups), "family");
    admin.open("/admin").await.says(200, "Mei Lin</a>").says(200, ">30 days</time> left");
    site.browser().open(link).await.says(200, "Welcome, Mei Lin");

    for name in ["", "   ", &"x".repeat(61), "a\nb"] {
        let refused = admin.submit("/admin/people", &[("name", name)]).await;
        refused.says(400, "A name is 1 to 60 characters.");
    }
    // One for another administrator opens everything, so it lasts a day.
    let form = [("name", "Bo"), ("groups", "admin"), ("days", "30")];
    admin.submit("/admin/people", &form).await.says(200, "A link for Bo");
    assert_eq!(site.ask::<i64>(lasts), DAY);
}

#[tokio::test]
async fn a_link_can_be_withdrawn_and_made_again() {
    let site = Site::start().await;
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let mei = site.add("Mei", &[]);
    let link = site.link(&mei);
    let id: String = site.ask("SELECT id FROM links WHERE used_at IS NULL");
    let from = format!("/admin/people/{}", mei.id);
    let referer = format!("https://auth.example.com{from}");
    let path = format!("/admin/links/{id}/delete");
    let headers = [("referer", referer.as_str())];
    let done = admin.ask(Method::POST, &path, How::Page, &headers, String::new()).await;
    done.goes_to(&from);
    site.browser().open(&link).await.says(410, "has been used or has expired");
    let page = admin.submit(&format!("{from}/link"), &[]).await;
    page.says(200, "A link for Mei");
    admin.open(&from).await.says(200, "Works once,").says(200, ">7 days</time> left");
}

#[tokio::test]
async fn people_are_changed_turned_off_and_deleted() {
    let site = Site::start().await;
    let (alicia, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let (mei, browser) = site.with_password("Mei", &["family"], "mei@example.com").await;
    let at = format!("/admin/people/{}", mei.id);
    admin.open(&at).await.says(200, &format!(r#"href="{at}/edit""#));
    let page = admin.open(&format!("{at}/edit")).await;
    page.says(200, &format!(r#"action="{at}""#)).says(200, r#"value="mei@example.com""#);
    let form = [("name", "Mei Lin"), ("email", "new@example.com"), ("groups", "friends")];
    admin.submit(&at, &form).await.goes_to(&at);
    browser.use_password("new@example.com", PASSWORD).await.goes_to("/account");
    let changed = site.find(&mei);
    assert_eq!((changed.name.as_str(), changed.groups), ("Mei Lin", vec!["friends".to_owned()]));
    let form = [("name", "Mei"), ("email", "nonsense")];
    admin.submit(&at, &form).await.says(400, "doesn’t look like an email address");

    let link = site.link(&mei);
    admin.submit(&format!("{at}/off"), &[]).await.goes_to(&at);
    assert_eq!(browser.is().await, None);
    browser.use_password("new@example.com", PASSWORD).await.says(401, "belong together");
    admin.submit(&format!("{at}/link"), &[]).await.says(400, "Mei Lin is turned off.");
    admin.submit(&format!("{at}/on"), &[]).await.goes_to(&at);
    browser.open(&link).await.says(410, "has been used or has expired");
    browser.use_password("new@example.com", PASSWORD).await.goes_to("/account");

    admin.submit(&format!("{at}/password/delete"), &[]).await.goes_to(&at);
    browser.use_password("new@example.com", PASSWORD).await.says(401, "belong together");
    // Without an email, there is nothing to sign in with a password.
    let form = [("name", "Mei"), ("email", "")];
    admin.submit(&at, &form).await.goes_to(&at);
    assert_eq!(site.find(&mei).email, None);

    site.trust(Some(&mei));
    admin.submit(&format!("{at}/delete"), &[]).await.goes_to("/admin");
    admin.open(&at).await.says(404, "There is no such person.");
    assert_eq!(site.ask::<i64>("SELECT count(*) FROM settings"), 0);
    assert_eq!(site.ask::<i64>("SELECT count(*) FROM devices"), 1);

    // No administrator locks themself out.
    let own = format!("/admin/people/{}", alicia.id);
    admin.submit(&own, &[("name", "Alicia")]).await.goes_to(&own);
    assert!(site.find(&alicia).is_admin());
    for deed in ["off", "delete"] {
        let refused = admin.submit(&format!("{own}/{deed}"), &[]).await;
        refused.says(400, "You can’t do that to yourself.");
    }
}

#[tokio::test]
async fn a_lost_device_or_passkey_is_taken_away() {
    let site = Site::start().await;
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let (mei, browser) = site.with_passkey("Mei", &[]).await;
    let at = format!("/admin/people/{}", mei.id);
    let device = browser.cookies.borrow()["__Host-device"].split('.').next().unwrap().to_owned();
    admin.submit(&format!("/admin/devices/{device}/delete"), &[]).await.goes_to(&at);
    assert_eq!(browser.is().await, None);
    browser.use_passkey("/account").await.goes_to("/account");
    admin.submit(&format!("{at}/devices/delete"), &[]).await.goes_to(&at);
    assert_eq!(browser.is().await, None);
    let key = browser.keys.borrow()[0].id();
    admin.submit(&format!("/admin/passkeys/{key}/delete"), &[]).await.goes_to(&at);
    browser.use_passkey("/account").await.says(400, "This passkey isn’t known here.");
    admin.submit("/admin/devices/gone/delete", &[]).await.goes_to("/admin");
    assert_eq!(admin.is().await.as_deref(), Some("Alicia"));
}

#[tokio::test]
async fn groups_have_plain_names() {
    let site = Site::start().await;
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let add = async |name: &str, label: &str| {
        admin.submit("/admin/groups", &[("name", name), ("label", label)]).await
    };
    admin.open("/admin/groups/new").await.says(200, r#"action="/admin/groups""#);
    add("book-club", "Book club").await.goes_to("/admin#groups");
    admin.open("/admin").await.says(200, r#"id="groups""#).says(200, "Book club");
    add("book-club", "Again").await.says(400, "already a group with that name");
    for name in ["", "Book", "1st", "a b", &"x".repeat(33)] {
        add(name, "Title").await.says(400, "A group’s name is a-z, 0-9 and -");
    }
    add("quiet", "").await.says(400, "needs a title");
    let (mei, _) = site.with_passkey("Mei", &["book-club"]).await;
    admin.submit("/admin/groups/book-club/delete", &[]).await.goes_to("/admin#groups");
    assert_eq!(site.find(&mei).groups, [""; 0]);
    admin.submit("/admin/groups/admin/delete", &[]).await.says(400, "The admin group stays.");
}

#[tokio::test]
async fn an_app_shows_its_secret_once() {
    let site = Site::start().await;
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let form = |more: &'static [(&'static str, &'static str)]| {
        let mut form = vec![
            ("id", "blog"),
            ("name", "The blog"),
            ("redirect_uris", "https://blog.example.com/callback\r\nhttps://b.example.com/cb "),
        ];
        form.extend(more);
        form
    };
    let page = admin.submit("/admin/apps", &form(&[("confidential", "on")])).await;
    let secret = page.says(200, "It isn’t shown again").between("value=\"", "\"").to_owned();
    let kept = "SELECT secret_hash = X'' OR secret IS NOT NULL FROM apps";
    assert!(!site.ask::<bool>(kept));
    let known = |secret: &str| site.auth.db.with(|db| auth::apps::has_secret(db, "blog", secret));
    assert!(known(&secret).unwrap() && !known("a guess").unwrap() && !known("").unwrap());
    assert!(!admin.open("/admin/apps/blog").await.text.contains(&secret));
    admin.submit("/admin/apps", &form(&[])).await.says(400, "already an app with that id");

    // Saving keeps the secret; a new one takes its place.
    let kept = form(&[("confidential", "on"), ("refresh", "on")]);
    admin.submit("/admin/apps/blog", &kept).await.goes_to("/admin/apps/blog");
    let page = admin.open("/admin/apps/blog/edit").await;
    page.says(200, r#"action="/admin/apps/blog""#).says(200, r#"value="The blog""#);
    assert!(known(&secret).unwrap());
    let page = admin.submit("/admin/apps/blog/secret", &[]).await;
    let new = page.says(200, "Client secret").between("value=\"", "\"").to_owned();
    assert!(known(&new).unwrap() && !known(&secret).unwrap());
    // One that can't keep a secret has none.
    admin.submit("/admin/apps/blog", &form(&[])).await.goes_to("/admin/apps/blog");
    assert!(!known(&new).unwrap());

    let bad = [("id", "x y"), ("name", "X"), ("redirect_uris", "https://x.example.com/")];
    admin.submit("/admin/apps", &bad).await.says(400, "An app id is 2 to 32 of a-z");
    let bad = [("id", "xy"), ("name", "X"), ("redirect_uris", "http://x.example.com/")];
    admin.submit("/admin/apps", &bad).await.says(400, "http://x.example.com/ won’t do.");
    let list = r#"href="/admin/apps/blog">The blog</a>"#;
    admin.open("/admin/apps").await.says(200, list);
    admin.submit("/admin/apps/blog/delete", &[]).await.goes_to("/admin/apps");
    assert!(!admin.open("/admin/apps").await.text.contains(list));
    admin.open("/admin/apps/blog").await.says(404, "There is no such app.");
}

#[tokio::test]
async fn what_happened_is_written_down() {
    let site = Site::start().await;
    let (alicia, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let (mei, browser) = site.with_password("Mei", &[], "mei@example.com").await;
    browser.ip.replace("198.51.100.9".into());
    browser.use_password("mei@example.com", PASSWORD).await.goes_to("/account");
    admin.submit(&format!("/admin/people/{}/off", mei.id), &[]).await;
    admin.submit(&format!("/admin/people/{}/delete", mei.id), &[]).await;
    let page = admin.open("/admin/activity").await;
    page.says(200, "198.51.100.9").says(200, "Chrome on Mac").says(200, "by Alicia");
    page.says(200, "Mei was deleted").says(200, "<h2>Today</h2>");
    let own = admin.open(&format!("/admin/activity?person={}", alicia.id)).await;
    assert!(!own.text.contains("198.51.100.9"));

    for _ in 0..70 {
        site.sql(
            "INSERT INTO events (at, kind, person_id) VALUES (1, 'password', ?)",
            &[&alicia.id],
        );
    }
    let page = admin.open("/admin/activity").await;
    // What happened again and again is one line, under its day.
    page.says(200, "<h2>1 January 1970</h2>").says(200, " times");
    assert_eq!(page.text.matches("signed in with a password").count(), 1);
    let more = page.between("href=\"/admin/activity?", "\"").replace("&amp;", "&");
    admin.open(&format!("/admin/activity?{more}")).await.says(200, "Mei was deleted");
}
