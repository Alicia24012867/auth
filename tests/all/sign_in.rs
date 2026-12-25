//! Signing in with a passkey or a password, and signing out.

use auth::{
    db::{DAY, HOUR, MINUTE},
    people::Person,
};
use serde_json::json;

use crate::site::{Key, Kind, PASSWORD, Page, SURE, Site, UNSURE};

/// The ways to sign in, and the form for a password, when they are what the card shows.
const WAYS: &str = r#"<div id="ways" data-way>"#;
const BY_PASSWORD: &str =
    r#"<form id="password" method="post" action="/login" data-send data-way>"#;

#[tokio::test]
async fn a_passkey_signs_in_for_a_year() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Alicia", &["admin"]).await;
    assert_eq!(browser.is().await.as_deref(), Some("Alicia"));

    browser.submit("/logout", &[]).await.goes_to("/signed-out");
    assert_eq!(browser.is().await, None);
    browser.open("/account").await.goes_to("/login?next=%2Faccount");
    browser.open("/").await.goes_to("/login");

    let done = browser.use_passkey("/admin/apps/new").await;
    done.goes_to("/admin/apps/new");
    let cookie = done.cookies.iter().find(|line| line.starts_with("__Host-device=")).unwrap();
    assert!(
        cookie.ends_with("; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000; Secure"),
        "{cookie}"
    );
    browser.open("/").await.goes_to("/account");
    browser.open("/login?next=%2Fwelcome").await.goes_to("/welcome");
    browser.open("/admin/apps/new").await.says(200, "Add an app");
}

#[tokio::test]
async fn an_answer_about_a_passkey_counts_once_and_only_as_asked() {
    let site = Site::start().await;
    let (person, browser) = site.with_passkey("Mei", &[]).await;
    let key = browser.keys.borrow_mut().remove(0);
    answers_count_once_and_only_as_asked(&site, &person, key).await;
}

#[tokio::test]
async fn passkeys_of_every_kind_from_before_are_checked_alike() {
    let site = Site::start().await;
    let person = site.add("Mei", &[]);
    for kind in [Kind::Es256, Kind::Ed25519, Kind::MlDsa44] {
        let key = Key::of(kind, &person.id);
        // As the first version saved it.
        site.sql(
            "INSERT INTO passkeys (id, person_id, public_key, counter, transports, label,
               backed_up, created_at) VALUES (?, ?, ?, 0, '[]', 'Safari on Mac', 1, 1)",
            &[&key.id(), &person.id, &key.public()],
        );
        answers_count_once_and_only_as_asked(&site, &person, key).await;
    }
}

async fn answers_count_once_and_only_as_asked(site: &Site, person: &Person, key: Key) {
    let stranger = site.browser();
    let ask = async || {
        stranger.send_json("/login/passkey/options", &json!({})).await.says(200, "options").json()
    };
    let send = async |asked: &serde_json::Value, answer: serde_json::Value| {
        let body = json!({ "asked": asked["asked"], "answer": answer });
        stranger.send_json("/login/passkey/verify", &body).await
    };
    let home = stranger.origin.as_str();

    let asked = ask().await;
    let evil = key.sign(&asked["options"], "https://auth.example.com.evil.example", SURE);
    send(&asked, evil).await.says(400, "wasn’t accepted");
    // The question is used up, even by a wrong answer.
    let right = key.sign(&asked["options"], home, SURE);
    send(&asked, right).await.says(400, "took too long");

    let asked = ask().await;
    let unchecked = key.sign(&asked["options"], home, UNSURE);
    send(&asked, unchecked).await.says(400, "wasn’t accepted");

    let (asked, other) = (ask().await, ask().await);
    let elsewhere = key.sign(&other["options"], home, SURE);
    send(&asked, elsewhere).await.says(400, "wasn’t accepted");

    let asked = ask().await;
    let mut other_site = asked["options"].clone();
    other_site["rpId"] = json!("evil.example");
    send(&asked, key.sign(&other_site, home, SURE)).await.says(400, "wasn’t accepted");

    let asked = ask().await;
    let mut other = Key::new(&person.id);
    let unknown = other.sign(&asked["options"], home, SURE);
    send(&asked, unknown).await.says(400, "isn’t known here");

    // One that takes its name can't sign for it, nor can it be moved to other words.
    let asked = ask().await;
    other.id.clone_from(&key.id);
    let forged = other.sign(&asked["options"], home, SURE);
    send(&asked, forged).await.says(400, "wasn’t accepted");
    let (asked, other) = (ask().await, ask().await);
    let mut moved = key.sign(&asked["options"], home, SURE);
    let right = key.sign(&other["options"], home, SURE);
    moved["response"]["signature"] = right["response"]["signature"].clone();
    send(&asked, moved).await.says(400, "wasn’t accepted");

    send(&json!({ "asked": "never" }), json!({})).await.says(400, "took too long");
    assert_eq!(stranger.is().await, None);

    let asked = ask().await;
    let right = key.sign(&asked["options"], home, SURE);
    send(&asked, right.clone()).await.goes_to("/account");
    assert_eq!(stranger.is().await.as_deref(), Some("Mei"));
    send(&asked, right).await.says(400, "took too long");
}

#[tokio::test]
async fn an_email_and_a_password_sign_in() {
    let site = Site::start().await;
    let (person, _) = site.with_password("Mei Lin", &["family"], "mei@example.com").await;

    let browser = site.browser();
    let done = browser.use_password("Mei@Example.com", PASSWORD).await;
    done.goes_to("/account");
    assert!(done.cookies[0].contains("Max-Age=31536000"), "{:?}", done.cookies);
    assert_eq!(browser.is().await.as_deref(), Some("Mei Lin"));

    // Showing it once more doesn't shorten that, and their email is there already.
    let page = browser.open("/login?again=1").await;
    page.says(200, "Confirm it’s you, Mei Lin").says(200, r#"value="mei@example.com""#);
    assert!(!page.text.contains("Keep me signed in"));
    let form = [("email", "mei@example.com"), ("password", PASSWORD), ("again", "1")];
    let done = browser.submit("/login", &form).await;
    let kept: i64 = done.cookies[0]
        .split_once("Max-Age=")
        .unwrap()
        .1
        .split(';')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!((365 * DAY - 60..=365 * DAY).contains(&kept), "{kept}");

    // Without “Keep me signed in”: until the browser closes, and no longer than half a day.
    let browser = site.browser();
    let form = [("email", "mei@example.com"), ("password", PASSWORD), ("next", "/welcome")];
    let done = browser.submit("/login", &form).await;
    done.goes_to("/welcome");
    assert!(!done.cookies[0].contains("Max-Age"), "{:?}", done.cookies);
    site.later(12 * HOUR);
    assert_eq!(browser.is().await, None);

    // Whatever is wrong, the answer is the same.
    let wrong = "That email and password don’t belong together.";
    let browser = site.browser();
    let second = browser.use_password("mei@example.com", "lanterns over the quiet hill").await;
    let first = browser.use_password("nobody@example.com", PASSWORD).await;
    assert_eq!((first.status, &first.text), (401, &second.text));
    first.says(401, wrong);
    // Without the script, the form comes back, with the email still in it.
    let form = [("email", "mei@example.com"), ("password", "no"), ("next", "/welcome")];
    let page = browser.submit("/login", &form).await;
    page.says(401, wrong).says(401, r#"value="mei@example.com""#).says(401, r#"value="/welcome""#);
    page.says(401, BY_PASSWORD);

    site.sql("UPDATE people SET disabled_at = 1 WHERE id = ?", &[&person.id]);
    browser.use_password("mei@example.com", PASSWORD).await.says(401, wrong);
}

#[tokio::test]
async fn the_card_opens_with_the_likely_way_to_sign_in() {
    let site = Site::start().await;
    let (_, mei) = site.with_password("Mei", &[], "mei@example.com").await;
    let (_, alicia) = site.with_passkey("Alicia", &["admin"]).await;
    // Whoever is known is asked for what they have, and for nothing else.
    let page = mei.open("/login?again=1").await;
    page.says(200, BY_PASSWORD);
    assert!(!page.text.contains(r#"id="ways""#) && !page.text.contains("Try another way"));
    let page = alicia.open("/login?again=1").await;
    page.says(200, WAYS);
    assert!(!page.text.contains("password"));
    // The one that the card doesn't show is there as well, for the script to turn to.
    let by_password = |page: &Page| {
        page.says(200, r#"data-turn="password""#).says(200, r#"data-turn="ways""#);
        let shows = [WAYS, BY_PASSWORD].map(|way| page.text.contains(way));
        assert_ne!(shows[0], shows[1]);
        shows[1]
    };
    // Someone unknown gets both to choose from, and so does whoever used a passkey here.
    let stranger = site.browser();
    assert!(!by_password(&stranger.open("/login").await));
    // Without a script, links lead from one to the other.
    assert!(by_password(&stranger.open("/login?by=password&next=%2Faccount").await));
    assert!(!by_password(&stranger.open("/login?by=other&next=%2Faccount").await));
    alicia.submit("/logout", &[]).await;
    assert!(!by_password(&alicia.open("/login").await));
    // Where someone signed in with a password, it is what they come for the next time.
    mei.submit("/logout", &[]).await;
    mei.use_password("mei@example.com", PASSWORD).await.goes_to("/account");
    mei.submit("/logout", &[]).await;
    assert!(by_password(&mei.open("/login").await));
}

#[tokio::test]
async fn no_one_gets_to_try_many_passwords() {
    let site = Site::start().await;
    let (_, owner) = site.with_password("Mei", &[], "mei@example.com").await;
    owner.submit("/logout", &[]).await;
    owner.use_password("mei@example.com", PASSWORD).await.goes_to("/account");
    owner.submit("/logout", &[]).await;

    let stranger = site.browser();
    stranger.ip.replace("198.51.100.9".into());
    for nth in 0..5 {
        let guess = format!("a guess, number {nth}");
        stranger.use_password("mei@example.com", &guess).await.says(401, "belong together");
    }
    let refused = stranger.use_password("mei@example.com", PASSWORD).await;
    refused.says(429, "Please wait 15 minutes");
    // It is over for that account, wherever they come from,
    let elsewhere = site.browser();
    elsewhere.ip.replace("198.51.100.77".into());
    elsewhere.use_password("MEI@example.com", PASSWORD).await.says(429, "tried too often");
    // but not for the browser that knew the password before.
    owner.use_password("mei@example.com", PASSWORD).await.goes_to("/account");
    owner.open("/account").await.says(200, "Had five wrong passwords in a row");

    // From one address, no more than 20 for all accounts together.
    let stranger = site.browser();
    stranger.ip.replace("2001:db8:1:2::1".into());
    for nth in 0..20 {
        stranger.ip.replace(format!("2001:db8:1:2::{nth:x}"));
        stranger.use_password(&format!("{nth}@example.com"), "a guess").await.says(401, "belong");
    }
    stranger.use_password("another@example.com", "a guess").await.says(429, "tried too often");
}

#[tokio::test]
async fn the_admin_pages_want_a_passkey_from_today() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Alicia", &["admin"]).await;
    let ask = "/login?next=%2Fadmin";
    browser.open("/admin").await.says(200, "People");
    browser.open(ask).await.goes_to("/admin");
    site.later(12 * HOUR);
    assert_eq!(browser.is().await.as_deref(), Some("Alicia"));
    browser.open("/admin").await.goes_to(ask);
    browser.submit("/admin/people", &[("name", "Mallory")]).await.goes_to(ask);
    let page = browser.open(ask).await;
    page.says(200, "Admin pages ask for a passkey every 12 hours.");
    assert!(!page.text.contains("type=\"password\""));
    browser.use_passkey("/admin").await.goes_to("/admin");
    browser.open("/admin").await.says(200, "People");
}

#[tokio::test]
async fn an_administrators_password_leads_to_no_passkey() {
    let site = Site::start().await;
    let (alicia, owner) = site.with_passkey("Alicia", &["admin"]).await;
    let password = [("email", "a@example.com"), ("password", PASSWORD)];
    owner.send("/account/password", &password).await.goes_to("/account");

    // Someone who knows the password and has nothing else.
    let thief = site.browser();
    let again = "/login?again=1&next=%2Faccount";
    let new = [("email", "thief@example.com"), ("password", "a boat of paper on the canal")];
    let key = format!("/account/passkeys/{}/delete", owner.keys.borrow()[0].id());
    // Not even right after showing it, however often.
    for _ in 0..2 {
        thief.use_password("a@example.com", PASSWORD).await.goes_to("/account");
        assert_eq!(thief.is().await.as_deref(), Some("Alicia"));
        thief.make_passkey("/account/passkeys").await.goes_to(again);
        thief.send("/account/password", &new).await.goes_to(&format!("{again}%2Fpassword"));
        for deed in ["/account/password/delete", &key] {
            thief.submit(deed, &[]).await.goes_to(again);
        }
        thief.open("/admin").await.goes_to("/login?next=%2Fadmin");
    }
    let page = thief.open(again).await;
    page.says(200, "Confirm it’s you, Alicia").says(200, "Use your passkey");
    assert!(!page.text.contains("type=\"password\"") && !page.text.contains("Ask for a link"));
    let now = site.find(&alicia);
    assert_eq!((now.passkeys, now.email.as_deref()), (1, Some("a@example.com")));

    // The owner shows the passkey, and may.
    site.later(15 * MINUTE);
    owner.make_passkey("/account/passkeys").await.goes_to(again);
    owner.use_passkey("/account").await.goes_to("/account");
    owner.make_passkey("/account/passkeys").await.goes_to("/account");
    assert_eq!(site.find(&alicia).passkeys, 2);
}

#[tokio::test]
async fn a_new_administrator_gets_a_passkey_by_link() {
    let site = Site::start().await;
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let (mei, browser) = site.with_password("Mei", &[], "mei@example.com").await;
    site.sql("INSERT INTO memberships (person_id, group_name) VALUES (?, 'admin')", &[&mei.id]);

    let ask = "/login?next=%2Fadmin";
    browser.open("/admin").await.goes_to(ask);
    browser.open(ask).await.says(200, "No passkey yet? Ask for a link.");
    browser.open("/account").await.says(200, "No passkey yet").says(200, "ask for a new link");
    admin.open("/admin").await.says(200, "no passkey yet");
    let page = admin.open(&format!("/admin/people/{}", mei.id)).await;
    page.says(200, "They need one to create a passkey");

    let link = site.link(&mei);
    browser.make_passkey(&format!("{link}/passkey")).await.goes_to("/welcome");
    browser.open("/admin").await.says(200, "People");
}

#[tokio::test]
async fn whoever_signs_in_takes_the_place_of_the_one_before() {
    let site = Site::start().await;
    let (alicia, browser) = site.with_passkey("Alicia", &["admin"]).await;
    let (mei, other) = site.with_passkey("Mei", &[]).await;
    let first = browser.cookies.borrow()["__Host-device"].clone();
    browser.keys.swap(&other.keys);
    browser.use_passkey("/account").await.goes_to("/account");
    assert_eq!(browser.is().await.as_deref(), Some("Mei"));
    let devices = "SELECT group_concat(person_id, ' ') FROM devices";
    assert_eq!(site.ask::<String>(devices), [&*mei.id, &mei.id].join(" "));

    // The cookie from before opens nothing any more, and a new sign-in changes the secret.
    let second = browser.cookies.borrow()["__Host-device"].clone();
    browser.use_passkey("/account").await.goes_to("/account");
    for old in [first, second] {
        let thief = site.browser();
        thief.cookies.borrow_mut().insert("__Host-device".into(), old);
        assert_eq!(thief.is().await, None);
    }
    assert_eq!(browser.is().await.as_deref(), Some("Mei"));
    assert_eq!(site.find(&alicia).seen_at, None);
}

#[tokio::test]
async fn a_sign_in_leads_only_to_pages_here() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    for next in ["https://evil.example/", "//evil.example", "/\\evil.example", "/\t/evil.example"] {
        let path = format!("/login?next={}", auth::web::http::escape(next));
        browser.open(&path).await.goes_to("/account");
        browser.use_passkey(next).await.goes_to("/account");
    }
}
