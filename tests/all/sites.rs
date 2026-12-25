//! Websites without a server of their own: signing in on them, and what they show only to some.

use std::{fs, os::unix::fs::symlink, path::Path};

use auth::{
    db::{HOUR, YEAR},
    devices,
};
use reqwest::Method;
use serde_json::{Value, json};

use crate::{
    apps::{Program, register},
    site::{Browser, How, Page, Site, folder},
};

const AUTH: &str = "https://auth.example.com";
const BLOG: &str = "https://example.com";
const WIKI: &str = "https://wiki.example.com";

const LANTERNS: &str = r#"{"title":"Lanterns","html":"<p>Over the quiet sea.</p>"}"#;
const LETTERS: &str = r#"{"title":"Letters","html":"<p>To those at home.</p>"}"#;
const PHOTO: &str = "/api/private/files/1111111111111111.png";
const DRAWING: &str = "/api/private/files/2222222222222222.svg";
const NOTE: &str = "/api/private/files/3333333333333333.txt";

/// What a build of the blog leaves in the folder that only this service reads.
fn write_documents(folder: &Path) {
    for inner in ["documents", "files"] {
        fs::create_dir_all(folder.join(inner)).unwrap();
    }
    let page = |path: &str, level: &str, document: &str| {
        json!({ "path": path, "title": "…", "date": "2026-12-25", "level": level,
            "document": document })
    };
    let manifest = json!({
        "version": 1,
        "levels": ["friends", "family"],
        "pages": [
            { "path": "/blog/hello/", "title": "Hello", "date": "2026-12-24", "level": null },
            page("/blog/lanterns/", "friends", "documents/lanterns.json"),
            page("/blog/letters/", "family", "documents/letters.json"),
        ],
        "files": {
            "1111111111111111.png": { "type": "image/png", "level": "friends" },
            "2222222222222222.svg": { "type": "image/svg+xml", "level": "friends" },
            "3333333333333333.txt": { "type": "text/plain; charset=utf-8", "level": "family" },
        },
    });
    for (name, text) in [
        ("manifest.json", manifest.to_string().as_str()),
        ("documents/lanterns.json", LANTERNS),
        ("documents/letters.json", LETTERS),
        ("files/1111111111111111.png", "all the light there is"),
        ("files/2222222222222222.svg", "<svg/>"),
        ("files/3333333333333333.txt", "Dear all,"),
    ] {
        fs::write(folder.join(name), text).unwrap();
    }
}

async fn start() -> Site {
    let folder = folder();
    let documents = folder.join("private");
    write_documents(&documents);
    let sites = [(BLOG, documents.clone()), (WIKI, documents.join("wiki"))];
    Site::answering_for(&sites, AUTH, folder).await
}

/// Someone's browser, which has other cookies at the service than at a site.
struct Reader {
    auth: Browser,
    site: Browser,
}

impl Reader {
    fn new(site: &Site, auth: Browser) -> Reader {
        Reader { auth, site: site.browser_at(BLOG) }
    }

    /// The same browser on another site.
    fn on(self, site: &Site, origin: &str) -> Reader {
        Reader { site: site.browser_at(origin), ..self }
    }

    /// Goes on from host to host, up to a page to look at. The site's own pages come from Caddy.
    async fn follow(&self, mut page: Page) -> Page {
        loop {
            let next = page.next();
            let on_site = next.strip_prefix(&self.site.origin);
            page = if let Some(path) = next.strip_prefix(AUTH) {
                self.auth.open(path).await
            } else if let Some(path) = on_site.filter(|path| path.starts_with("/api/")) {
                self.site.open(path).await
            } else {
                return page;
            }
        }
    }

    /// Presses “Sign in”.
    async fn sign_in(&self, next: &str) -> Page {
        self.follow(self.site.open(&login(next)).await).await
    }

    async fn get(&self, path: &str) -> Page {
        self.site.ask(Method::GET, path, How::Script, &[], String::new()).await
    }

    async fn read(&self, page: &str) -> Page {
        self.get(&document(page)).await
    }

    async fn me(&self) -> Value {
        let page = self.get("/api/me").await;
        assert_eq!(page.header("cache-control"), "no-store");
        page.says(200, "user").json()["user"].take()
    }

    async fn is(&self) -> Option<String> {
        self.me().await["name"].as_str().map(str::to_owned)
    }
}

fn escape(text: &str) -> String {
    form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

fn login(next: &str) -> String {
    format!("/api/auth/login?next={}", escape(next))
}

fn document(page: &str) -> String {
    format!("/api/private/document?path={}", escape(page))
}

#[track_caller]
fn refused(page: &Page, status: u16, error: &str) {
    let said = page.json();
    assert_eq!((page.status, &said["error"]), (status, &json!(error)), "{}", page.text);
    assert!(said["message"].is_string() && said.as_object().unwrap().len() == 2);
    assert_eq!(page.header("cache-control"), "no-store");
}

#[tokio::test]
async fn someone_signs_in_on_a_site_and_out_again() {
    let site = start().await;
    let (mei, auth) = site.with_password("Mei", &["family"], "mei@example.com").await;
    auth.submit("/logout", &[]).await;
    let reader = Reader::new(&site, auth);
    assert_eq!(reader.me().await, json!(null));

    let page = reader.sign_in("/blog/letters/#end").await;
    assert!(page.next().starts_with("/login?next=%2Fauth%3F"), "{}", page.next());
    let page = reader.auth.open(&page.next()).await;
    page.says(200, "to continue to example.com");
    let next = page.between("name=\"next\" value=\"", "\"").replace("&amp;", "&");
    let form = [
        ("email", "mei@example.com"),
        ("password", crate::site::PASSWORD),
        ("keep", "on"),
        ("next", &next),
    ];
    let page = reader.auth.submit("/login", &form).await;
    let page = reader.follow(reader.auth.open(&page.next()).await).await;
    page.goes_to("/blog/letters/#end");
    assert_eq!(page.cookies.len(), 1);
    let cookie = &page.cookies[0];
    assert!(cookie.starts_with("__Host-session="), "{cookie}");
    assert!(cookie.contains("; Path=/; HttpOnly; SameSite=Lax; Max-Age=31"), "{cookie}");
    assert!(cookie.ends_with("; Secure"), "{cookie}");
    assert_eq!(
        reader.me().await,
        json!({ "id": mei.id, "name": "Mei", "groups": ["family"], "admin": false })
    );
    // The next time there is no page in between.
    reader.site.cookies.borrow_mut().clear();
    reader.sign_in("/blog/letters/").await.goes_to("/blog/letters/");
    assert_eq!(reader.is().await.as_deref(), Some("Mei"));

    // Only the site's own pages sign anyone out.
    let answer =
        reader.site.ask(Method::POST, "/api/auth/logout", How::Program, &[], String::new());
    refused(&answer.await, 403, "forbidden");
    let elsewhere = [("origin", "https://evil.example")];
    let answer =
        reader.site.ask(Method::POST, "/api/auth/logout", How::Script, &elsewhere, String::new());
    refused(&answer.await, 403, "forbidden");
    assert_eq!(reader.is().await.as_deref(), Some("Mei"));

    let answer = reader.site.send("/api/auth/logout", &[]).await;
    let session = "https://auth.example.com/session/end?client_id=example.com&";
    assert!(answer.next().starts_with(session), "{}", answer.next());
    // Not only of the site, and without a question.
    assert_eq!(reader.auth.is().await, None);
    reader.follow(answer).await.goes_to("https://example.com/");
}

#[tokio::test]
async fn a_visit_that_isnt_to_last_ends_with_the_browser() {
    let site = start().await;
    let (_, auth) = site.with_password("Mei", &[], "mei@example.com").await;
    auth.submit("/logout", &[]).await;
    let form = [("email", "mei@example.com"), ("password", crate::site::PASSWORD)];
    auth.submit("/login", &form).await.goes_to("/account");
    let reader = Reader::new(&site, auth);
    let page = reader.sign_in("/").await;
    assert!(page.cookies[0].starts_with("__Host-session="));
    assert!(!page.cookies[0].contains("Max-Age"), "{}", page.cookies[0]);
}

#[tokio::test]
async fn a_sign_in_leads_only_to_pages_of_the_site() {
    let site = start().await;
    let (_, auth) = site.with_passkey("Mei", &[]).await;
    let reader = Reader::new(&site, auth);
    for elsewhere in ["https://evil.example/", "//evil.example/", "/\\evil.example", "blog/", ""] {
        reader.sign_in(elsewhere).await.goes_to("/");
    }
    reader.follow(reader.site.open("/api/auth/login").await).await.goes_to("/");
}

#[tokio::test]
async fn a_sign_in_ends_in_the_browser_where_it_began() {
    let site = start().await;
    let (_, auth) = site.with_passkey("Mei", &[]).await;
    let mei = Reader::new(&site, auth);
    let begin = async |reader: &Reader| {
        let page = reader.site.open(&login("/blog/lanterns/")).await;
        let page = reader.auth.open(page.next().strip_prefix(AUTH).unwrap()).await;
        page.next().strip_prefix(BLOG).unwrap().to_owned()
    };
    let back = begin(&mei).await;

    // Made up, or changed on the way.
    refused(&mei.site.open("/api/auth/callback?code=x&state=a.b").await, 400, "bad_request");
    refused(&mei.site.open("/api/auth/callback?code=x").await, 400, "bad_request");
    let changed = back.replacen("state=ey", "state=ez", 1);
    assert_ne!(changed, back);
    refused(&mei.site.open(&changed).await, 400, "bad_request");
    // One site's isn't another's.
    refused(&site.browser_at(WIKI).open(&back).await, 400, "bad_request");

    // An address that a stranger sends round signs no one in as them: it begins anew, as whoever
    // is signed in in that browser, or with the page to sign in on.
    let (_, auth) = site.with_passkey("Lan", &[]).await;
    let lan = Reader::new(&site, auth);
    let page = lan.site.open(&back).await;
    assert!(page.next().starts_with("https://auth.example.com/auth?"), "{}", page.next());
    lan.follow(page).await.goes_to("/blog/lanterns/");
    assert_eq!(lan.is().await.as_deref(), Some("Lan"));
    let no_one = Reader::new(&site, site.browser());
    let page = no_one.follow(no_one.site.open(&back).await).await;
    assert!(page.next().starts_with("/login?next="), "{}", page.next());

    // A browser that keeps no cookies isn't sent round for ever.
    let (_, auth) = site.with_passkey("Yan", &[]).await;
    let yan = Reader::new(&site, auth);
    let mut page = yan.site.open(&back).await;
    for _ in 0..2 {
        yan.site.cookies.borrow_mut().clear();
        let path = page.next();
        let Some(path) = path.strip_prefix(AUTH) else { break };
        let code = yan.auth.open(path).await;
        page = yan.site.open(code.next().strip_prefix(BLOG).unwrap()).await;
    }
    page.goes_to("/blog/lanterns/");
    assert_eq!(yan.is().await, None);

    // It still is good where it began. A browser with a service worker may come twice, both at
    // once, and go by either answer.
    let (one, other) = tokio::join!(mei.site.open(&back), mei.site.open(&back));
    for page in [&one, &other] {
        page.goes_to("/blog/lanterns/");
    }
    assert_eq!((one.cookies.len(), &one.cookies), (1, &other.cookies));
    assert_eq!(mei.is().await.as_deref(), Some("Mei"));
    // After its minute it opens nothing more, and ends nothing.
    site.sql("UPDATE codes SET expires_at = expires_at - 60", &[]);
    let late = mei.site.open(&back).await;
    late.goes_to("/blog/lanterns/");
    assert!(late.cookies.is_empty());
    assert_eq!(mei.is().await.as_deref(), Some("Mei"));

    // Two pages at once, each with its own.
    let (first, second) = (begin(&mei).await, begin(&mei).await);
    mei.site.open(&second).await.goes_to("/blog/lanterns/");
    mei.site.open(&first).await.goes_to("/blog/lanterns/");
    assert_eq!(mei.is().await.as_deref(), Some("Mei"));
}

#[tokio::test]
async fn whoever_would_rather_not_sign_in_goes_back() {
    let site = start().await;
    let reader = Reader::new(&site, site.browser());
    let page = reader.sign_in("/blog/lanterns/").await;
    let page = reader.auth.open(&page.next()).await;
    let cancel = page.between(r#"href="https://example.com"#, "\"").replace("&amp;", "&");
    let page = reader.site.open(&cancel).await;
    page.goes_to("/blog/lanterns/");
    assert_eq!(page.cookies.len(), 0);
}

#[tokio::test]
async fn a_document_opens_for_its_level_and_those_above() {
    let site = start().await;
    let outsider = Reader::new(&site, site.browser());
    // To them, a page that is locked is like one that isn't there.
    for page in ["/blog/hello/", "/blog/lanterns/", "/blog/letters/", "/blog/none/"] {
        refused(&outsider.read(page).await, 401, "unauthorized");
    }
    for (groups, opens) in [
        (&[][..], [false, false]),
        (&["friends"][..], [true, false]),
        (&["family"][..], [true, true]),
        (&["admin"][..], [true, true]),
    ] {
        let (_, auth) = site.with_passkey("Mei", groups).await;
        let reader = Reader::new(&site, auth);
        reader.sign_in("/").await;
        assert_eq!(reader.me().await["admin"], json!(groups == ["admin"]));
        let pages = [("/blog/lanterns/", LANTERNS), ("/blog/letters/", LETTERS)];
        for ((page, text), opens) in pages.into_iter().zip(opens) {
            let answer = reader.read(page).await;
            if opens {
                assert_eq!((answer.status, answer.text.as_str()), (200, text));
                assert_eq!(answer.header("content-type"), "application/json");
                assert_eq!(answer.header("cache-control"), "no-store");
            } else {
                refused(&answer, 403, "forbidden");
                assert!(!answer.text.contains("family"), "{}", answer.text);
            }
        }
        for page in ["/blog/hello/", "/blog/none/", "/blog/lanterns", "/manifest.json"] {
            refused(&reader.read(page).await, 404, "not_found");
        }
        refused(&reader.read("../../manifest.json").await, 400, "bad_request");
        refused(&reader.get("/api/private/document").await, 400, "bad_request");
    }
}

#[tokio::test]
async fn files_open_like_the_documents_they_belong_to() {
    let site = start().await;
    let outsider = Reader::new(&site, site.browser());
    refused(&outsider.get(PHOTO).await, 401, "unauthorized");
    let (_, auth) = site.with_passkey("Mei", &["friends"]).await;
    let reader = Reader::new(&site, auth);
    reader.sign_in("/").await;
    refused(&reader.get(NOTE).await, 403, "forbidden");
    for name in [
        "0000000000000000.png",
        "..%2Fmanifest.json",
        "%2E%2E%2F%2E%2E%2Fkeys.json",
        "..%2Fdocuments%2Fletters.json",
        "",
    ] {
        refused(&reader.get(&format!("/api/private/files/{name}")).await, 404, "not_found");
    }

    let photo = reader.get(PHOTO).await;
    photo.says(200, "all the light there is");
    assert_eq!(photo.header("content-type"), "image/png");
    assert_eq!(photo.header("cache-control"), "private, no-cache");
    assert_eq!(photo.header("x-content-type-options"), "nosniff");
    assert_eq!(photo.header("content-security-policy"), "");
    let ask = async |headers: &[(&str, &str)]| {
        reader.site.ask(Method::GET, PHOTO, How::Script, headers, String::new()).await
    };
    let part = ask(&[("range", "bytes=4-6")]).await;
    assert_eq!((part.status, part.text.as_str()), (206, "the"));
    assert_eq!(part.header("content-range"), "bytes 4-6/22");
    let same = ask(&[("if-modified-since", photo.header("last-modified"))]).await;
    assert_eq!((same.status, same.text.as_str()), (304, ""));
    // Opened by itself, a drawing could run scripts as the site.
    let drawing = reader.get(DRAWING).await;
    assert!(drawing.says(200, "<svg/>").header("content-security-policy").contains("sandbox"));
}

#[tokio::test]
async fn a_new_release_brings_its_own_documents() {
    let folder = folder();
    let link = folder.join("current");
    for release in ["1", "2"] {
        write_documents(&folder.join(release));
    }
    fs::write(folder.join("2/documents/lanterns.json"), "{}").unwrap();
    symlink("1", &link).unwrap();
    let site = Site::answering_for(&[(BLOG, link.clone())], AUTH, folder.clone()).await;
    let (_, auth) = site.with_passkey("Mei", &["friends"]).await;
    let reader = Reader::new(&site, auth);
    reader.sign_in("/").await;
    assert_eq!(reader.read("/blog/lanterns/").await.text, LANTERNS);
    fs::remove_file(&link).unwrap();
    refused(&reader.read("/blog/lanterns/").await, 500, "server_error");
    symlink("2", &link).unwrap();
    assert_eq!(reader.read("/blog/lanterns/").await.text, "{}");
}

#[tokio::test]
async fn a_session_ends_with_all_that_it_stands_on() {
    let site = start().await;
    let (mei, auth) = site.with_passkey("Mei", &["friends"]).await;
    let reader = Reader::new(&site, auth);
    reader.sign_in("/").await;
    assert_eq!(reader.read("/blog/lanterns/").await.status, 200);

    // What someone may read is asked anew each time.
    let away = "DELETE FROM memberships WHERE person_id = ?";
    site.sql(away, &[&mei.id]);
    refused(&reader.read("/blog/lanterns/").await, 403, "forbidden");

    site.sql("UPDATE people SET disabled_at = 1 WHERE id = ?", &[&mei.id]);
    assert_eq!(reader.is().await, None);
    site.sql("UPDATE people SET disabled_at = NULL WHERE id = ?", &[&mei.id]);
    assert_eq!(reader.is().await.as_deref(), Some("Mei"));

    // Signed out at the service, or from another device.
    site.auth.db.with(|db| devices::end_all(db, &mei.id, None)).unwrap();
    assert_eq!(reader.is().await, None);

    let key = std::mem::take(&mut *reader.auth.keys.borrow_mut());
    let again = Reader::new(&site, site.browser());
    *again.auth.keys.borrow_mut() = key;
    again.auth.use_passkey("/").await;
    again.sign_in("/").await;
    assert_eq!(again.is().await.as_deref(), Some("Mei"));
    site.sql("UPDATE tokens SET expires_at = expires_at - ?", &[&YEAR]);
    assert_eq!(again.is().await, None);
}

#[tokio::test]
async fn a_trusted_network_reads_without_signing_in() {
    let site = start().await;
    let (alicia, _) = site.with_passkey("Alicia", &["admin"]).await;
    let reader = Reader::new(&site, site.browser());
    for browser in [&reader.auth, &reader.site] {
        browser.network.replace("nyc".into());
    }
    refused(&reader.read("/blog/letters/").await, 401, "unauthorized");
    site.trust(Some(&alicia));
    assert_eq!(reader.is().await.as_deref(), Some("Alicia"));
    assert_eq!(reader.read("/blog/letters/").await.text, LETTERS);
    // No session is left behind, so whoever leaves the network is out.
    assert!(reader.site.cookies.borrow().is_empty());
    reader.site.network.replace(String::new());
    refused(&reader.read("/blog/letters/").await, 401, "unauthorized");
    reader.site.network.replace("nyc".into());

    // Only the site's own pages, or someone who opens the address.
    let ask = async |how: How, headers: &[(&str, &str)]| {
        let path = document("/blog/letters/");
        reader.site.ask(Method::GET, &path, how, headers, String::new()).await.status
    };
    assert_eq!(ask(How::Page, &[]).await, 200);
    assert_eq!(ask(How::Program, &[]).await, 401);
    for from in ["cross-site", "same-site"] {
        assert_eq!(ask(How::Script, &[("sec-fetch-site", from)]).await, 401);
    }
    // The name of a network counts only beside the key that Caddy shows.
    assert_eq!(ask(How::Script, &[("x-proxy-key", "a guess")]).await, 401);

    // Whoever signs out stays out, on the other site and at the service as well, and can come in
    // as someone else.
    let wiki = Reader::new(&site, site.browser()).on(&site, WIKI);
    wiki.site.network.replace("nyc".into());
    assert_eq!(wiki.is().await.as_deref(), Some("Alicia"));
    let page = reader.site.send("/api/auth/logout", &[]).await;
    let shared = page.cookies.iter().find(|line| line.contains("; Domain=example.com"));
    let (name, value) = shared.unwrap().split(';').next().unwrap().split_once('=').unwrap();
    wiki.site.cookies.borrow_mut().insert(name.into(), value.into());
    assert_eq!(wiki.is().await, None);
    reader.follow(page).await.goes_to("https://example.com/");
    assert_eq!(reader.is().await, None);
    let page = reader.sign_in("/").await;
    let page = reader.auth.open(&page.next()).await;
    page.says(200, "on a trusted network").says(200, ">Alicia</button>");
    let (_, mei) = site.with_passkey("Mei", &["friends"]).await;
    reader.auth.keys.swap(&mei.keys);
    reader.auth.use_passkey("/").await;
    reader.sign_in("/").await;
    assert_eq!(reader.is().await.as_deref(), Some("Mei"));
    refused(&reader.read("/blog/letters/").await, 403, "forbidden");
}

#[tokio::test]
async fn a_session_by_the_network_ends_where_the_network_does() {
    let site = start().await;
    let (alicia, _) = site.with_passkey("Alicia", &["admin"]).await;
    site.trust(Some(&alicia));
    let reader = Reader::new(&site, site.browser());
    for browser in [&reader.auth, &reader.site] {
        browser.network.replace("nyc".into());
    }
    reader.sign_in("/").await.goes_to("/");
    assert_eq!(reader.is().await.as_deref(), Some("Alicia"));
    reader.site.network.replace(String::new());
    assert_eq!(reader.is().await, None);
}

#[tokio::test]
async fn a_server_of_the_site_learns_who_asks() {
    let site = start().await;
    let (mei, auth) = site.with_passkey("小梅 Mei", &["family", "friends"]).await;
    let reader = Reader::new(&site, auth);
    assert_eq!(reader.get("/api/me").await.header("x-reader-id"), "");
    reader.sign_in("/").await;
    let answer = reader.get("/api/me").await;
    assert_eq!(answer.header("x-reader-id"), mei.id);
    assert_eq!(answer.header("x-reader-name"), "%E5%B0%8F%E6%A2%85%20Mei");
    assert_eq!(answer.header("x-reader-groups"), "family,friends");
}

#[tokio::test]
async fn every_host_has_pages_of_its_own() {
    let site = start().await;
    let (_, auth) = site.with_passkey("Mei", &[]).await;
    let reader = Reader::new(&site, auth);
    for path in ["/", "/account", "/login", "/token", "/healthz", "/api/none", "/static/auth.js"] {
        refused(&reader.get(path).await, 404, "not_found");
    }
    refused(&reader.site.send("/api/me", &[]).await, 405, "bad_request");
    for path in ["/api/me", "/api/auth/login", "/api/private/document?path=/"] {
        reader.auth.open(path).await.says(404, "There is no such page.");
    }
    assert_eq!(site.browser_at("https://other.example.com").open("/api/me").await.status, 421);

    // A session is for one site, and for nothing but its pages.
    reader.sign_in("/").await;
    let token = reader.site.cookies.borrow()["__Host-session"].clone();
    let wiki = Reader { auth: site.browser(), site: site.browser_at(WIKI) };
    wiki.site.cookies.borrow_mut().insert("__Host-session".into(), token.clone());
    assert_eq!(wiki.is().await, None);
    let program = Program::new(&site, register(&site, "blog", false));
    assert_eq!(program.knows(&token).await, None);
}

#[tokio::test]
async fn a_sites_code_is_of_no_use_elsewhere() {
    let site = start().await;
    let (_, auth) = site.with_passkey("Mei", &[]).await;
    let reader = Reader::new(&site, auth);
    let page = reader.site.open(&login("/")).await;
    let page = reader.auth.open(page.next().strip_prefix(AUTH).unwrap()).await;
    let code = page.sent("code").unwrap();
    let callback = format!("{BLOG}/api/auth/callback");
    let form = [
        ("grant_type", "authorization_code"),
        ("client_id", "example.com"),
        ("redirect_uri", &callback),
        ("code", &code),
    ];
    let answer = reader.auth.call("/token", "", &form).await;
    assert_eq!((answer.status, &answer.json()["error"]), (401, &json!("invalid_client")));
    // The other site asks for a sign-in of its own.
    let wiki = reader.on(&site, WIKI);
    wiki.sign_in("/kitchen/").await.goes_to("/kitchen/");
    assert_eq!(wiki.is().await.as_deref(), Some("Mei"));
    site.later(HOUR);
    assert_eq!(wiki.is().await.as_deref(), Some("Mei"));
}

#[tokio::test]
async fn sites_are_not_set_up_on_the_admin_pages() {
    let site = start().await;
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    register(&site, "blog", true);
    let page = admin.open("/admin/apps").await;
    page.says(200, "wiki.example.com").says(200, "Built in").says(200, "/admin/apps/blog");
    assert!(!page.text.contains("/admin/apps/example.com"));
    admin.open("/admin/apps/example.com").await.says(404, "There is no such app.");
    let gone = "/admin/apps/example.com/delete";
    admin.submit(gone, &[]).await.says(404, "There is no such app.");
    let id = [("id", "example.com"), ("name", "x"), ("redirect_uris", "https://evil.example/")];
    admin.submit("/admin/apps", &id).await.says(400, "An app id is");

    // One that isn't in the service's settings any more is forgotten, and no one else.
    let folder = site.folder.clone();
    let left = folder.with_extension("later");
    fs::create_dir_all(&left).unwrap();
    for name in ["auth.db", "auth.db-wal", "keys.json"] {
        let _ = fs::copy(folder.join(name), left.join(name));
    }
    let later = Site::answering_for(&[(WIKI, left.join("wiki"))], AUTH, left).await;
    let apps: String =
        later.ask("SELECT group_concat(id, ' ') FROM (SELECT id FROM apps ORDER BY id)");
    assert_eq!(apps, "blog wiki.example.com");
}
