//! The one-time links by which people first come in, and come back when they are locked out.

use auth::db::{DAY, MINUTE};
use reqwest::Method;
use serde_json::json;

use crate::site::{How, PASSWORD, Site};

#[tokio::test]
async fn a_letter_offers_both_ways_and_works_once() {
    let site = Site::start().await;
    let person = site.add("Mei Lin", &["family"]);
    let letter = site.letter(&person);
    let browser = site.browser();
    // Opening it, which messengers do by themselves, doesn't use it.
    for method in [Method::GET, Method::HEAD, Method::GET] {
        let page = browser.ask(method, &letter, How::Page, &[], String::new()).await;
        assert_eq!(page.status, 200);
    }
    let page = browser.open(&letter).await;
    page.says(200, "Hello, Mei Lin").says(200, &format!(r#"data-at="{letter}/passkey""#));
    page.says(200, &format!(r#"action="{letter}/password""#));
    page.says(200, "Decide later, and just sign in on this device");
    assert_eq!(browser.is().await, None);

    browser.make_passkey(&format!("{letter}/passkey")).await.goes_to("/welcome");
    assert_eq!(browser.is().await.as_deref(), Some("Mei Lin"));
    let another = site.browser();
    let form = [("email", "mei@example.com"), ("password", PASSWORD)];
    another.open(&letter).await.says(410, "has been used or has expired");
    another.make_passkey(&format!("{letter}/passkey")).await.says(410, "has been used");
    another.send(&format!("{letter}/password"), &form).await.says(410, "has been used");
    another.send(&format!("{letter}/device"), &[]).await.says(410, "has been used");
    assert_eq!(another.is().await, None);
}

#[tokio::test]
async fn both_ways_can_be_set_up_one_after_the_other() {
    let site = Site::start().await;
    let (mei, browser) = site.with_password("Mei", &[], "mei@example.com").await;
    assert!(mei.has_password() && mei.passkeys == 0);
    let page = browser.open("/welcome").await;
    page.says(200, "You’re in, Mei").says(200, r#"data-at="/account/passkeys""#);
    assert!(!page.text.contains("An email and a password"));
    browser.make_passkey("/account/passkeys").await.goes_to("/account");
    assert!(!browser.open("/welcome").await.text.contains("add another way"));

    let (lin, browser) = site.with_passkey("Lin", &[]).await;
    assert!(!lin.has_password() && lin.passkeys == 1);
    browser.open("/welcome").await.says(200, r#"action="/account/password""#);
    let form = [("email", "lin@example.com"), ("password", PASSWORD), ("next", "/welcome")];
    browser.send("/account/password", &form).await.goes_to("/welcome");

    // From then on, either will do.
    browser.submit("/logout", &[]).await;
    browser.use_passkey("/account").await.goes_to("/account");
    let elsewhere = site.browser();
    elsewhere.use_password("lin@example.com", PASSWORD).await.goes_to("/account");
    assert_eq!(elsewhere.is().await.as_deref(), Some("Lin"));
}

#[tokio::test]
async fn deciding_later_signs_in_one_device_but_no_administrator() {
    let site = Site::start().await;
    let (mei, alicia) = (site.add("Mei", &[]), site.add("Alicia", &["admin"]));
    let (letter, browser) = (site.letter(&mei), site.browser());
    browser.send(&format!("{letter}/device"), &[]).await.goes_to("/welcome");
    browser.open("/welcome").await.says(200, "you’ll need a way to sign in yourself");
    // Once the letter is a while ago, only a new one shows that it is still them.
    site.later(15 * MINUTE);
    assert!(!browser.open("/welcome").await.text.contains("data-passkey"));
    browser.open("/account").await.says(200, "ask for a new letter");
    let again = "/login?again=1&next=%2Faccount";
    browser.make_passkey("/account/passkeys").await.goes_to(again);

    let letter = site.letter(&alicia);
    let browser = site.browser();
    assert!(!browser.open(&letter).await.text.contains("Decide later"));
    let refused = browser.send(&format!("{letter}/device"), &[]).await;
    refused.says(403, "An administrator needs a passkey or a password.");
    // It is still good for that.
    browser.make_passkey(&format!("{letter}/passkey")).await.goes_to("/welcome");
}

#[tokio::test]
async fn a_letter_that_is_over_opens_nothing() {
    let site = Site::start().await;
    let mei = site.add("Mei", &[]);
    let browser = site.browser();
    let gone = "This link has been used or has expired. Ask for a new one.";

    let letter = site.letter(&mei);
    site.sql("UPDATE links SET expires_at = expires_at - ?", &[&(7 * DAY)]);
    browser.open(&letter).await.says(410, gone);
    browser.send(&format!("{letter}/device"), &[]).await.says(410, gone);

    let letter = site.letter(&mei);
    browser.open(&letter).await.says(200, "Hello, Mei");
    site.sql("UPDATE people SET disabled_at = 1", &[]);
    browser.open(&letter).await.says(410, gone);
    browser.make_passkey(&format!("{letter}/passkey")).await.says(410, gone);
    browser.open("/join/no-such-letter").await.says(410, gone);
    // Where the first version's links lead now.
    browser.open("/invite/abc_-1").await.goes_to("/join/abc_-1");
    browser.open("/setup/abc_-1").await.goes_to("/join/abc_-1");
}

#[tokio::test]
async fn of_two_who_use_a_letter_at_once_one_comes_in() {
    let site = Site::start().await;
    let mei = site.add("Mei", &[]);
    let at = format!("{}/passkey", site.letter(&mei));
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
async fn a_new_password_by_letter_signs_the_others_out() {
    let site = Site::start().await;
    let (mei, lost) = site.with_password("Mei", &[], "mei@example.com").await;
    let browser = site.browser();
    let at = format!("{}/password", site.letter(&mei));
    let refused = |password| [("email", "mei@example.com"), ("password", password)];
    browser.send(&at, &refused("short")).await.says(400, "Use at least 10 characters.");
    browser
        .send(&at, &refused("password123456"))
        .await
        .says(400, "Try a few words that don’t belong together.");
    browser
        .send(&at, &refused("mei@example.com"))
        .await
        .says(400, "Try a few words that don’t belong together.");
    let no_email = [("email", "mei"), ("password", PASSWORD)];
    browser.send(&at, &no_email).await.says(400, "doesn’t look like an email");
    site.with_password("Lin", &[], "lin@example.com").await;
    let taken = [("email", "LIN@example.com"), ("password", PASSWORD)];
    browser.send(&at, &taken).await.says(400, "uses that email already");
    assert_eq!(lost.is().await.as_deref(), Some("Mei"));

    let new = "a boat of paper on the canal";
    browser.send(&at, &refused(new)).await.goes_to("/welcome");
    assert_eq!(browser.is().await.as_deref(), Some("Mei"));
    assert_eq!(lost.is().await, None);
    lost.use_password("mei@example.com", PASSWORD).await.says(401, "belong together");
    lost.use_password("mei@example.com", new).await.goes_to("/account");
}

#[tokio::test]
async fn a_letter_for_someone_else_says_who_will_be_signed_out() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Alicia", &["admin"]).await;
    let mei = site.add("Mei", &[]);
    let letter = site.letter(&mei);
    browser.open(&letter).await.says(200, "signed in as Alicia, who will be signed out");
    browser.make_passkey(&format!("{letter}/passkey")).await.goes_to("/welcome");
    assert_eq!(browser.is().await.as_deref(), Some("Mei"));
    let own = site.letter(&mei);
    assert!(!browser.open(&own).await.text.contains("will be signed out"));
}
