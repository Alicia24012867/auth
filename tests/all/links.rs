//! The one-time links by which people first come in, and come back when they are locked out.

use auth::db::{DAY, MINUTE};
use reqwest::Method;
use serde_json::json;

use crate::site::{How, PASSWORD, Site};

#[tokio::test]
async fn a_link_offers_both_ways_and_works_once() {
    let site = Site::start().await;
    let person = site.add("Mei Lin", &["family"]);
    let link = site.link(&person);
    let browser = site.browser();
    // Opening it, which messengers do by themselves, doesn't use it.
    for method in [Method::GET, Method::HEAD, Method::GET] {
        let page = browser.ask(method, &link, How::Page, &[], String::new()).await;
        assert_eq!(page.status, 200);
    }
    let page = browser.open(&link).await;
    page.says(200, "Welcome, Mei Lin").says(200, &format!(r#"data-at="{link}/passkey""#));
    page.says(200, &format!(r#"action="{link}/password""#));
    page.says(200, "Skip for now");
    assert_eq!(browser.is().await, None);

    browser.make_passkey(&format!("{link}/passkey")).await.goes_to("/welcome");
    assert_eq!(browser.is().await.as_deref(), Some("Mei Lin"));
    let another = site.browser();
    let form = [("email", "mei@example.com"), ("password", PASSWORD)];
    another.open(&link).await.says(410, "has been used or has expired");
    another.make_passkey(&format!("{link}/passkey")).await.says(410, "has been used");
    another.send(&format!("{link}/password"), &form).await.says(410, "has been used");
    another.send(&format!("{link}/device"), &[]).await.says(410, "has been used");
    assert_eq!(another.is().await, None);
}

#[tokio::test]
async fn both_ways_can_be_set_up_one_after_the_other() {
    let site = Site::start().await;
    let (mei, browser) = site.with_password("Mei", &[], "mei@example.com").await;
    assert!(mei.has_password() && mei.passkeys == 0);
    let page = browser.open("/welcome").await;
    page.says(200, "You’re signed in, Mei").says(200, r#"data-at="/account/passkeys""#);
    assert!(!page.text.contains("Set a password"));
    browser.make_passkey("/account/passkeys").await.goes_to("/account");
    let page = browser.open("/welcome").await;
    page.says(200, "Your account");
    assert!(!page.text.contains("data-passkey") && !page.text.contains("/account/password"));

    let (lin, browser) = site.with_passkey("Lin", &[]).await;
    assert!(!lin.has_password() && lin.passkeys == 1);
    browser.open("/welcome").await.says(200, r#"href="/account/password">Set a password</a>"#);
    browser.open("/account/password").await.says(200, "<h1>Set a password</h1>");
    let form = [("email", "lin@example.com"), ("password", PASSWORD)];
    browser.send("/account/password", &form).await.goes_to("/account");

    // From then on, either will do.
    browser.submit("/logout", &[]).await;
    browser.use_passkey("/account").await.goes_to("/account");
    let elsewhere = site.browser();
    elsewhere.use_password("lin@example.com", PASSWORD).await.goes_to("/account");
    assert_eq!(elsewhere.is().await.as_deref(), Some("Lin"));
}

#[tokio::test]
async fn skipping_it_signs_in_one_device_but_no_administrator() {
    let site = Site::start().await;
    let (mei, alicia) = (site.add("Mei", &[]), site.add("Alicia", &["admin"]));
    let (link, browser) = (site.link(&mei), site.browser());
    browser.send(&format!("{link}/device"), &[]).await.goes_to("/welcome");
    browser.open("/welcome").await.says(200, "To sign in on other devices, add one of these.");
    // Once that is a while ago, only a new one shows that it is still them.
    site.later(15 * MINUTE);
    assert!(!browser.open("/welcome").await.text.contains("data-passkey"));
    browser.open("/account").await.says(200, "ask for a new link");
    let again = "/login?again=1&next=%2Faccount";
    browser.make_passkey("/account/passkeys").await.goes_to(again);

    // Nothing but a passkey opens the admin pages, so an administrator starts with one.
    let link = site.link(&alicia);
    let browser = site.browser();
    let page = browser.open(&format!("{link}?by=password")).await;
    page.says(200, "You’ll sign in to example.com with a passkey.");
    for other in ["Skip", "Set a password", "type=\"password\"", "data-way hidden"] {
        assert!(!page.text.contains(other), "{other}");
    }
    let form = [("email", "alicia@example.com"), ("password", PASSWORD)];
    for (way, form) in [("device", &[][..]), ("password", &form)] {
        let refused = browser.send(&format!("{link}/{way}"), form).await;
        refused.says(403, "An administrator needs a passkey.");
    }
    // The link is still good for that, and a password can follow.
    browser.make_passkey(&format!("{link}/passkey")).await.goes_to("/welcome");
    browser.open("/welcome").await.says(200, r#"href="/account/password">Set a password</a>"#);
    browser.send("/account/password", &form).await.goes_to("/account");
}

#[tokio::test]
async fn a_link_that_is_over_opens_nothing() {
    let site = Site::start().await;
    let mei = site.add("Mei", &[]);
    let browser = site.browser();
    let gone = "This link has been used or has expired. Ask for a new one.";

    let link = site.link(&mei);
    site.sql("UPDATE links SET expires_at = expires_at - ?", &[&(7 * DAY)]);
    browser.open(&link).await.says(410, gone);
    browser.send(&format!("{link}/device"), &[]).await.says(410, gone);

    let link = site.link(&mei);
    browser.open(&link).await.says(200, "Welcome, Mei");
    site.sql("UPDATE people SET disabled_at = 1", &[]);
    browser.open(&link).await.says(410, gone);
    browser.make_passkey(&format!("{link}/passkey")).await.says(410, gone);
    browser.open("/join/no-such-link").await.says(410, gone);
    // Where the first version's links lead now.
    browser.open("/invite/abc_-1").await.goes_to("/join/abc_-1");
    browser.open("/setup/abc_-1").await.goes_to("/join/abc_-1");
}

#[tokio::test]
async fn of_two_who_use_a_link_at_once_one_comes_in() {
    let site = Site::start().await;
    let mei = site.add("Mei", &[]);
    let at = format!("{}/passkey", site.link(&mei));
    let (first, second) = (site.browser(), site.browser());
    let options = format!("{at}/options");
    let asked = first.send_json(&options, &json!({})).await;
    asked.says(200, "options");
    second.make_passkey(&at).await.goes_to("/welcome");
    first.make_passkey(&at).await.says(410, "has been used");
    assert_eq!(site.find(&mei).passkeys, 1);
    assert_eq!(first.is().await, None);
}

#[tokio::test]
async fn a_new_password_by_link_signs_the_others_out() {
    let site = Site::start().await;
    let (mei, lost) = site.with_password("Mei", &[], "mei@example.com").await;
    let browser = site.browser();
    let at = format!("{}/password", site.link(&mei));
    let refused = |password| [("email", "mei@example.com"), ("password", password)];
    browser.send(&at, &refused("short")).await.says(400, "Use at least 10 characters.");
    for easy in ["password123456", "mei@example.com"] {
        browser.send(&at, &refused(easy)).await.says(400, "That’s easy to guess.");
    }
    let no_email = [("email", "mei"), ("password", PASSWORD)];
    let answer = browser.send(&at, &no_email).await;
    // The page says it where it is wrong.
    answer.says(400, "doesn’t look like an email").says(400, r#""field":"email""#);
    site.with_password("Lin", &[], "lin@example.com").await;
    let taken = [("email", "LIN@example.com"), ("password", PASSWORD)];
    browser.send(&at, &taken).await.says(400, "uses that email");
    assert_eq!(lost.is().await.as_deref(), Some("Mei"));

    let new = "a boat of paper on the canal";
    browser.send(&at, &refused(new)).await.goes_to("/welcome");
    assert_eq!(browser.is().await.as_deref(), Some("Mei"));
    assert_eq!(lost.is().await, None);
    lost.use_password("mei@example.com", PASSWORD).await.says(401, "belong together");
    lost.use_password("mei@example.com", new).await.goes_to("/account");
}

#[tokio::test]
async fn a_link_for_someone_else_says_who_will_be_signed_out() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Alicia", &["admin"]).await;
    let mei = site.add("Mei", &[]);
    let link = site.link(&mei);
    browser.open(&link).await.says(200, "Alicia is signed in here, and will be signed out.");
    browser.make_passkey(&format!("{link}/passkey")).await.goes_to("/welcome");
    assert_eq!(browser.is().await.as_deref(), Some("Mei"));
    let own = site.link(&mei);
    assert!(!browser.open(&own).await.text.contains("will be signed out"));
}
