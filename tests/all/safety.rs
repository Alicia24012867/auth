//! What keeps every page safe, whatever is on it.

use reqwest::Method;

use crate::{
    apps::register,
    site::{How, PASSWORD, Page, Site},
};

#[track_caller]
fn is_careful(path: &str, page: &Page) {
    for (name, value) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "same-origin"),
        ("x-frame-options", "DENY"),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        assert_eq!(page.header(name), value, "{name} of {path}");
    }
    let policy = page.header("content-security-policy");
    assert!(policy.starts_with(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self';"
    ));
    assert!(policy.contains("frame-ancestors 'none'") && !policy.contains("unsafe"), "{policy}");
    // Nothing in a page needs an exception to that.
    for inline in ["<style", " style=", "<script>", "javascript:", " onclick=", " onload="] {
        assert!(!page.text.contains(inline), "{inline} in {path}");
    }
}

#[tokio::test]
async fn every_answer_tells_browsers_to_be_careful() {
    let site = Site::start().await;
    let (alicia, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let password = [("email", "a@example.com"), ("password", PASSWORD)];
    admin.send("/account/password", &password).await.goes_to("/account");
    register(&site, "blog", true);
    let person = format!("/admin/people/{}", alicia.id);
    let link = site.link(&alicia);
    for path in [
        "/account",
        "/account/password",
        "/welcome",
        "/admin",
        "/admin/activity",
        "/admin/networks",
        "/admin/people/new",
        "/admin/groups/new",
        "/admin/apps",
        "/admin/apps/new",
        "/admin/apps/blog",
        "/admin/apps/blog/edit",
        "/login?again=1",
        "/signed-out",
        "/session/end",
        &person,
        &format!("{person}/edit"),
        &link,
    ] {
        let page = admin.open(path).await;
        page.says(200, "</html>");
        is_careful(path, &page);
        let policy = page.header("content-security-policy");
        assert!(policy.ends_with("; form-action 'self' https://blog.example.com"), "{policy}");
    }
    let nobody = site.browser();
    for (path, status) in [("/login", 200), ("/no/such/page", 404), ("/join/x", 410), ("/", 303)] {
        let page = nobody.open(path).await;
        assert_eq!(page.status, status, "{path}");
        is_careful(path, &page);
    }
    is_careful("/login", &nobody.submit("/login", &password).await);
}

#[tokio::test]
async fn what_people_write_stays_text() {
    let site = Site::start().await;
    let name = "<img src=x onerror=alert(1)>\"'";
    let (_, admin) = site.with_passkey(name, &["admin"]).await;
    let page = admin.open("/admin").await;
    page.says(200, "&lt;img src=x onerror=alert(1)&gt;&quot;");
    assert!(!page.text.contains("<img src=x"));
    let asked = "/login?next=%22%3E%3Cscript%3E&email=%22%3E%3Cscript%3E";
    let page = site.browser().open(asked).await;
    page.says(200, "&quot;&gt;&lt;script&gt;");
    assert!(!page.text.contains("\"><script>"));
}

#[tokio::test]
async fn another_site_changes_nothing() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let post = async |headers: &[(&str, &str)]| {
        let headers = [&[("sec-fetch-site", "")], headers].concat();
        browser.ask(Method::POST, "/logout", How::Page, &headers, String::new()).await
    };
    let refusal = "This request came from another site.";
    for headers in [
        &[("origin", "https://evil.example")][..],
        &[("origin", "null")],
        &[("origin", "http://auth.example.com")],
        &[("origin", "https://auth.example.com.evil.example")],
        &[("origin", "")],
        &[("origin", ""), ("sec-fetch-site", "cross-site")],
        &[("origin", ""), ("sec-fetch-site", "same-site")],
        &[("origin", ""), ("sec-fetch-site", "none")],
        &[("origin", ""), ("referer", "https://evil.example/https://auth.example.com/")],
        &[("origin", "https://evil.example"), ("sec-fetch-site", "same-origin")],
    ] {
        post(headers).await.says(403, refusal);
        assert!(browser.is().await.is_some());
    }
    let stranger = site.browser();
    let foreign = [("origin", "https://evil.example")];
    for path in
        ["/login", "/login/passkey/options", "/login/network", "/join/x/device", "/admin/people"]
    {
        let answer = stranger.ask(Method::POST, path, How::Page, &foreign, String::new()).await;
        answer.says(403, refusal);
    }
    // Browsers that don't name the origin say as much in another way.
    post(&[("origin", ""), ("referer", "https://auth.example.com/account")])
        .await
        .goes_to("/signed-out");
}

#[tokio::test]
async fn it_answers_to_its_own_name_only() {
    let site = Site::start().await;
    let browser = site.browser();
    for host in
        ["evil.example", "auth.example.com:8443", "localhost", "auth.example.com.evil.example"]
    {
        let headers = [("host", host)];
        let answer = browser.ask(Method::GET, "/login", How::Page, &headers, String::new()).await;
        assert_eq!((answer.status, answer.text.as_str()), (421, ""), "{host}");
    }
    let headers = [("host", "127.0.0.1:3000")];
    let answer = browser.ask(Method::GET, "/healthz", How::Program, &headers, String::new()).await;
    answer.says(200, "ok");
}

#[tokio::test]
async fn scripts_hear_what_is_wrong_as_json() {
    let site = Site::start().await;
    let browser = site.browser();
    let answer = browser.send("/login", &[("email", "x@example.com")]).await;
    assert_eq!(answer.status, 401);
    assert!(answer.json()["error"].as_str().unwrap().contains("don’t belong together"));
    browser.send("/no/such/page", &[]).await.says(404, r#"{"error":"There is no such page."}"#);
    let answer = browser.ask(Method::PUT, "/login", How::Script, &[], String::new()).await;
    answer.says(405, "This page can’t do that.");
    let long = "x".repeat(80_000);
    browser.send("/login", &[("email", &long)]).await.says(413, "more than a page here sends");
    let headers = [("content-type", "application/json")];
    let sent = "not json".to_owned();
    let path = "/login/passkey/verify";
    let answer = browser.ask(Method::POST, path, How::Script, &headers, sent).await;
    answer.says(400, "That was not what this page sends.");
}

#[tokio::test]
async fn files_stay_in_the_browser_until_they_change() {
    let site = Site::start().await;
    let browser = site.browser();
    let page = browser.open("/login").await;
    let style = page.between("rel=\"stylesheet\" href=\"", "\"").to_owned();
    let get = async |path: &str, headers: &[(&str, &str)]| {
        browser.ask(Method::GET, path, How::Program, headers, String::new()).await
    };
    let file = get(&style, &[]).await;
    assert_eq!(file.header("cache-control"), "public, max-age=31536000, immutable");
    assert_eq!(file.header("content-type"), "text/css; charset=utf-8");

    let font = format!("/static/{}", file.between("url('", "')"));
    let loaded = get(&font, &[]).await;
    assert_eq!(loaded.header("cache-control"), "public, max-age=31536000, immutable");
    assert_eq!(loaded.header("content-type"), "font/woff2");

    let plain = get("/static/style.css", &[]).await;
    assert_eq!(plain.header("cache-control"), "no-cache");
    let tag = plain.header("etag").to_owned();
    let again = get("/static/style.css", &[("if-none-match", &tag)]).await;
    assert_eq!((again.status, again.text.as_str()), (304, ""));
    for path in ["/static/", "/static/../Cargo.toml", "/static/%2e%2e/Cargo.toml", "/static/x.css"]
    {
        assert_eq!(get(path, &[]).await.status, 404, "{path}");
    }
    assert_eq!(get("/robots.txt", &[]).await.text, "User-agent: *\nDisallow: /\n");
}
