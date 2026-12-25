//! What everyone changes for themself.

use auth::db::MINUTE;

use crate::site::{PASSWORD, Site};

const AGAIN: &str = "/login?again=1&next=%2Faccount";
const AGAIN_FOR_THE_PASSWORD: &str = "/login?again=1&next=%2Faccount%2Fpassword";

#[tokio::test]
async fn changes_ask_who_it_is_after_a_while() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    site.later(15 * MINUTE);
    let password = [("email", "mei@example.com"), ("password", PASSWORD)];
    browser.make_passkey("/account/passkeys").await.goes_to(AGAIN);
    browser.open("/account/password").await.goes_to(AGAIN_FOR_THE_PASSWORD);
    browser.send("/account/password", &password).await.goes_to(AGAIN_FOR_THE_PASSWORD);
    browser.submit("/account/password/delete", &[]).await.goes_to(AGAIN);
    browser.submit("/account/passkeys/x/delete", &[]).await.goes_to(AGAIN);

    browser.open(AGAIN_FOR_THE_PASSWORD).await.says(200, "Confirm it’s you, Mei");
    browser.use_passkey("/account/password").await.goes_to("/account/password");
    browser.open("/account/password").await.says(200, "<h1>Set a password</h1>");
    browser.send("/account/password", &password).await.goes_to("/account");
    browser.open("/account").await.says(200, "mei@example.com");
    let page = browser.open("/account/password").await;
    page.says(200, "<h1>Change your password</h1>").says(200, r#"value="mei@example.com""#);
}

#[tokio::test]
async fn the_page_says_what_is_worth_saying() {
    let site = Site::start().await;
    let (_, browser) = site.with_password("Mei", &["family"], "mei@example.com").await;
    // Groups have the names that people gave them.
    let page = browser.open("/account").await;
    page.says(200, "<p>mei@example.com\u{a0}· Family</p>").says(200, "Keep two ways");
    assert!(!page.text.contains("Sign out everywhere"));
    // Whoever has a passkey and a password needs no advice about them.
    browser.make_passkey("/account/passkeys").await.goes_to("/account");
    site.browser().use_password("mei@example.com", PASSWORD).await.goes_to("/account");
    let page = browser.open("/account").await;
    page.says(200, "Sign out everywhere else");
    assert!(!page.text.contains("Keep two ways"));
    // Only an administrator is led to the other pages.
    assert!(!page.text.contains("/admin"));
}

#[tokio::test]
async fn no_one_removes_their_only_way_in() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let first = format!("/account/passkeys/{}/delete", browser.keys.borrow()[0].id());
    let only = "This is your only way to sign in.";
    browser.submit(&first, &[]).await.says(409, only);
    browser.make_passkey("/account/passkeys").await.goes_to("/account");
    browser.submit(&first, &[]).await.goes_to("/account");
    let second = format!("/account/passkeys/{}/delete", browser.keys.borrow()[1].id());
    browser.submit(&second, &[]).await.says(409, only);
    let password = [("email", "mei@example.com"), ("password", PASSWORD)];
    browser.send("/account/password", &password).await.goes_to("/account");
    browser.submit(&second, &[]).await.goes_to("/account");
    browser.submit("/account/password/delete", &[]).await.says(409, only);

    // A password doesn't open the admin pages, so an administrator keeps a passkey.
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let password = [("email", "alicia@example.com"), ("password", PASSWORD)];
    admin.send("/account/password", &password).await.goes_to("/account");
    let last = admin.keys.borrow()[0].id();
    let last_one = "This is your only passkey.";
    admin.submit(&format!("/account/passkeys/{last}/delete"), &[]).await.says(409, last_one);
    admin.submit(&format!("/admin/passkeys/{last}/delete"), &[]).await.says(409, last_one);
    admin.submit("/account/password/delete", &[]).await.goes_to("/account");
    admin.use_password("alicia@example.com", PASSWORD).await.says(401, "belong together");
}

#[tokio::test]
async fn a_new_password_signs_the_other_devices_out() {
    let site = Site::start().await;
    let (_, browser) = site.with_password("Mei", &[], "mei@example.com").await;
    let lost = site.browser();
    lost.use_password("mei@example.com", PASSWORD).await.goes_to("/account");
    let new = [("email", "mei@example.com"), ("password", "a boat of paper on the canal")];
    browser.send("/account/password", &new).await.goes_to("/account");
    assert_eq!(lost.is().await, None);
    assert_eq!(browser.is().await.as_deref(), Some("Mei"));
}

#[tokio::test]
async fn devices_are_signed_out_one_by_one_or_all_at_once() {
    let site = Site::start().await;
    let (mei, browser) = site.with_password("Mei", &[], "mei@example.com").await;
    let (_, stranger) = site.with_passkey("Lin", &[]).await;
    let others: Vec<_> = (0..3).map(|_| site.browser()).collect();
    for other in &others {
        other.use_password("mei@example.com", PASSWORD).await.goes_to("/account");
    }
    let device = others[0].cookies.borrow()["__Host-device"].split('.').next().unwrap().to_owned();
    let path = format!("/account/devices/{device}/delete");
    // No one signs out someone else.
    stranger.submit(&path, &[]).await.goes_to("/account");
    assert!(others[0].is().await.is_some());
    browser.submit(&path, &[]).await.goes_to("/account");
    assert!(others[0].is().await.is_none() && others[1].is().await.is_some());
    // This also works long after the sign-in: a lost phone can't wait.
    site.later(15 * MINUTE);
    browser.submit("/account/devices/delete", &[]).await.goes_to("/account");
    assert!(others[1].is().await.is_none() && others[2].is().await.is_none());
    assert_eq!(browser.is().await, Some(mei.name));
    assert!(stranger.is().await.is_some());
}

#[tokio::test]
async fn no_one_removes_the_passkey_of_someone_else() {
    let site = Site::start().await;
    let (_, mei) = site.with_passkey("Mei", &[]).await;
    let (_, lin) = site.with_passkey("Lin", &[]).await;
    lin.make_passkey("/account/passkeys").await.goes_to("/account");
    let key = mei.keys.borrow()[0].id();
    lin.submit(&format!("/account/passkeys/{key}/delete"), &[]).await.goes_to("/account");
    mei.use_passkey("/account").await.goes_to("/account");
}
