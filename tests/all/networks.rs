//! The trusted networks, whose names Caddy puts on a request: whoever comes from one is signed in
//! as the person chosen for that, without a page in between.

use auth::db::HOUR;
use reqwest::Method;

use crate::{
    apps::{Program, register},
    site::{How, Site},
};

#[tokio::test]
async fn a_trusted_network_signs_in_only_once_someone_is_chosen() {
    let site = Site::start().await;
    let (alicia, _) = site.with_passkey("Alicia", &["admin"]).await;
    let browser = site.browser();
    browser.network.replace("nyc".into());
    browser.open("/").await.goes_to("/login");
    let page = browser.open("/login").await;
    page.says(200, "Use your passkey");
    assert!(!page.text.contains("on a trusted network"));

    site.trust(Some(&alicia));
    let done = browser.open("/").await;
    done.goes_to("/account");
    let cookie = &done.cookies[0];
    assert!(cookie.ends_with("; Path=/; HttpOnly; SameSite=Lax; Secure"), "{cookie}");
    assert_eq!(browser.is().await.as_deref(), Some("Alicia"));
    browser
        .open("/account")
        .await
        .says(200, "by its network")
        .says(200, "Signed in from the network nyc");
}

#[tokio::test]
async fn an_app_opens_at_once_from_a_trusted_network() {
    let site = Site::start().await;
    let (alicia, _) = site.with_passkey("Alicia", &["admin"]).await;
    site.trust(Some(&alicia));
    let app = register(&site, "blog", true);
    let browser = site.browser();
    browser.network.replace("private".into());
    let program = Program::new(&site, app);
    let tokens = program.sign_in(&browser).await;
    assert_eq!(tokens.claims["name"], "Alicia");
    assert_eq!(tokens.claims["amr"], serde_json::json!(["network"]));

    // One that wants them to show who they are gets just that.
    for more in ["&prompt=login", "&max_age=3600"] {
        let page = browser.open(&(program.ask() + more)).await;
        assert!(page.next().starts_with("/login?again=1&next=%2Fauth%3F"), "{}", page.next());
        let page = browser.open(&page.next()).await;
        page.says(200, "Confirm it’s you, Alicia");
        assert!(!page.text.contains("on a trusted network"));
    }
}

#[tokio::test]
async fn only_someone_who_opens_a_page_is_signed_in_by_the_network() {
    let site = Site::start().await;
    let (alicia, _) = site.with_passkey("Alicia", &["admin"]).await;
    site.trust(Some(&alicia));
    let browser = site.browser();
    browser.network.replace("gcp".into());
    // Neither a program on one of those servers, nor a script or a frame of a page.
    for how in [How::Program, How::Script] {
        let answer = browser.ask(Method::GET, "/account", how, &[], String::new()).await;
        answer.goes_to("/login?next=%2Faccount");
        assert_eq!(answer.cookies.len(), 0);
    }
    let frame = [("sec-fetch-dest", "iframe")];
    let answer = browser.ask(Method::GET, "/account", How::Page, &frame, String::new()).await;
    answer.goes_to("/login?next=%2Faccount");

    // The name of a network counts only beside the key that Caddy shows.
    let stranger = site.browser();
    for key in ["", "a guess"] {
        let forged = [("x-trusted-network", "nyc"), ("x-proxy-key", key)];
        let answer = stranger.ask(Method::GET, "/", How::Page, &forged, String::new()).await;
        answer.goes_to("/login");
    }
    stranger.submit("/login/network", &[]).await.says(403, "This network doesn’t sign anyone in.");
}

#[tokio::test]
async fn the_network_alone_opens_no_admin_page_and_changes_nothing() {
    let site = Site::start().await;
    let (alicia, admin) = site.with_passkey("Alicia", &["admin"]).await;
    site.trust(Some(&alicia));
    let browser = site.browser();
    browser.network.replace("nyc".into());
    // Whether they came in that way or stayed out of it, the page doesn't offer what won't do.
    for path in ["/account", "/logout"] {
        if path == "/logout" {
            browser.submit(path, &[]).await.goes_to("/signed-out");
        } else {
            browser.open(path).await.says(200, "by its network");
        }
        browser.open("/admin").await.goes_to("/login?next=%2Fadmin");
        let page = browser.open("/login?next=%2Fadmin").await;
        page.says(200, "Admin pages ask for a passkey");
        assert!(!page.text.contains("on a trusted network"));
    }
    browser.submit("/login/network", &[]).await.goes_to("/account");
    browser.submit("/admin/networks", &[("person", "")]).await.goes_to("/login?next=%2Fadmin");

    let again = "/login?again=1&next=%2Faccount";
    let password = [("email", "a@example.com"), ("password", crate::site::PASSWORD)];
    let again_for_it = "/login?again=1&next=%2Faccount%2Fpassword";
    browser.open("/account/password").await.goes_to(again_for_it);
    browser.send("/account/password", &password).await.goes_to(again_for_it);
    browser.send("/account/password/delete", &[]).await.goes_to(again);
    browser.make_passkey("/account/passkeys").await.goes_to(again);
    let key = admin.keys.borrow()[0].id();
    browser.submit(&format!("/account/passkeys/{key}/delete"), &[]).await.goes_to(again);
    browser.submit("/account/devices/delete", &[]).await.goes_to(again);
    assert_eq!(admin.is().await.as_deref(), Some("Alicia"));

    // With the passkey, the same browser is as good as any.
    browser.keys.swap(&admin.keys);
    browser.use_passkey("/admin").await.goes_to("/admin");
    browser.open("/admin").await.says(200, "People");
}

#[tokio::test]
async fn whoever_leaves_the_network_is_out() {
    let site = Site::start().await;
    let (alicia, _) = site.with_passkey("Alicia", &["admin"]).await;
    let (mei, _) = site.with_passkey("Mei", &[]).await;
    site.trust(Some(&alicia));
    let browser = site.browser();
    browser.network.replace("nyc".into());
    browser.open("/").await.goes_to("/account");
    browser.network.replace(String::new());
    assert_eq!(browser.is().await, None);
    browser.open("/").await.goes_to("/login");
    browser.network.replace("private".into());
    assert_eq!(browser.is().await.as_deref(), Some("Alicia"));
    site.later(12 * HOUR);
    assert_eq!(browser.is().await, None);

    browser.open("/").await.goes_to("/account");
    site.trust(Some(&mei));
    assert_eq!(browser.is().await, None);
    browser.open("/").await.goes_to("/account");
    assert_eq!(browser.is().await.as_deref(), Some("Mei"));
    site.sql("UPDATE people SET disabled_at = 1 WHERE id = ?", &[&mei.id]);
    browser.open("/").await.goes_to("/login");
}

#[tokio::test]
async fn whoever_signs_out_stays_out_until_they_say_so() {
    let site = Site::start().await;
    let (alicia, _) = site.with_passkey("Alicia", &["admin"]).await;
    site.trust(Some(&alicia));
    let browser = site.browser();
    browser.network.replace("nyc".into());
    browser.open("/").await.goes_to("/account");
    browser.submit("/logout", &[]).await.goes_to("/signed-out");
    browser.open("/").await.goes_to("/login");
    let page = browser.open("/login?next=%2Fwelcome").await;
    page.says(200, "on a trusted network").says(200, ">Alicia</button>");
    page.says(200, r#"href="/login?by=other&amp;next=%2Fwelcome""#);
    // Someone else who sits there signs in as themself.
    let page = browser.open("/login?by=other&next=%2Fwelcome").await;
    page.says(200, "Use your passkey");
    assert!(!page.text.contains("on a trusted network"));

    let next = [("next", "/welcome")];
    browser.send("/login/network", &next).await.goes_to("/welcome");
    assert_eq!(browser.is().await.as_deref(), Some("Alicia"));
    // From now on the network does it by itself again.
    browser.cookies.borrow_mut().remove("__Host-device");
    browser.open("/").await.goes_to("/account");
}

#[tokio::test]
async fn an_administrator_chooses_the_person() {
    let site = Site::start().await;
    let (alicia, admin) = site.with_passkey("Alicia", &["admin"]).await;
    admin.open("/admin/networks").await.says(200, "Trusted addresses");
    let choose = async |person: &str| admin.submit("/admin/networks", &[("person", person)]).await;
    choose("no one like that").await.says(404, "There is no such person.");
    choose(&alicia.id).await.goes_to("/admin/networks");
    let guest = site.browser();
    guest.network.replace("gcp".into());
    guest.open("/").await.goes_to("/account");
    admin.open("/admin/networks").await.says(200, "signed in from the network gcp");
    // Turned off, it ends for whoever came in that way, and for no one else.
    choose("").await.goes_to("/admin/networks");
    assert_eq!(guest.is().await, None);
    guest.open("/").await.goes_to("/login");
    assert_eq!(admin.is().await.as_deref(), Some("Alicia"));
}
