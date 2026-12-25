//! What applications rely on: OpenID Connect, as their servers and pages speak it.

use std::{cell::RefCell, sync::Arc, time::Duration};

use auth::{
    apps::{self, App, Settings},
    db::{DAY, HOUR, MINUTE},
    secrets::{encode, hash, random},
};
use axum::{Router, extract::State, routing::post};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::{
    net::TcpListener,
    sync::{Mutex, mpsc},
};

use crate::site::{Browser, How, Page, Site};

pub struct Registered {
    pub app: App,
    secret: Option<String>,
}

/// Registers an application at https://<id>.example.com. With a secret, it is a server.
pub fn register(site: &Site, id: &str, confidential: bool) -> Registered {
    let settings = Settings {
        name: format!("The {id}"),
        redirect_uris: vec![format!("https://{id}.example.com/callback")],
        post_logout_redirect_uris: vec![format!("https://{id}.example.com/")],
        refresh_tokens: true,
        confidential,
        ..Settings::default()
    };
    save(site, App { id: id.into(), settings })
}

fn save(site: &Site, app: App) -> Registered {
    assert_eq!(app.trouble(), None);
    let secret = site.auth.db.with(|db| apps::save(db, &app, false)).unwrap();
    Registered { app, secret }
}

/// An application, as far as this service sees it.
pub struct Program {
    pub app: App,
    pub secret: Option<String>,
    http: Browser,
    pub scope: String,
    pub redirect_uri: String,
    verifier: RefCell<String>,
    state: RefCell<String>,
    nonce: RefCell<String>,
}

#[derive(Debug)]
pub struct Tokens {
    pub claims: Value,
    pub access: String,
    pub refresh: String,
    pub all: Value,
}

impl Program {
    pub fn new(site: &Site, Registered { app, secret }: Registered) -> Program {
        Program {
            redirect_uri: app.settings.redirect_uris[0].clone(),
            app,
            secret,
            http: site.browser(),
            scope: "openid profile email groups".into(),
            verifier: RefCell::default(),
            state: RefCell::default(),
            nonce: RefCell::default(),
        }
    }

    /// The address it sends people to, with a new challenge each time.
    pub fn ask(&self) -> String {
        self.verifier.replace(random(32));
        self.state.replace(random(9));
        self.nonce.replace(random(9));
        let challenge = encode(hash(&self.verifier.borrow()));
        let query = form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("client_id", self.app.id.as_str()),
                ("response_type", "code"),
                ("redirect_uri", &self.redirect_uri),
                ("scope", &self.scope),
                ("state", &self.state.borrow()),
                ("nonce", &self.nonce.borrow()),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
            ])
            .finish();
        format!("/auth?{query}")
    }

    /// The code that someone brings back, once everything beside it is as it should be.
    #[track_caller]
    pub fn code(&self, back: &Page) -> String {
        let place = back.next();
        assert!(place.starts_with(&format!("{}?", self.redirect_uri)), "{place} {}", back.text);
        assert_eq!(back.sent("state").as_deref(), Some(self.state.borrow().as_str()));
        assert_eq!(back.sent("iss").as_deref(), Some(self.http.origin.as_str()));
        back.sent("code").unwrap_or_else(|| panic!("no code in {place}"))
    }

    fn shows(&self) -> String {
        self.secret.as_ref().map_or(String::new(), |secret| {
            format!("Basic {}", STANDARD.encode(format!("{}:{secret}", self.app.id)))
        })
    }

    /// Any request from its server.
    pub async fn call(&self, path: &str, fields: &[(&str, &str)]) -> Page {
        let mut all = fields.to_vec();
        if self.secret.is_none() {
            all.push(("client_id", &self.app.id));
        }
        self.http.call(path, &self.shows(), &all).await
    }

    pub async fn trade(&self, code: &str) -> Page {
        let verifier = self.verifier.borrow().clone();
        self.call(
            "/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &self.redirect_uri),
                ("code_verifier", &verifier),
            ],
        )
        .await
    }

    pub async fn refresh(&self, token: &str) -> Page {
        self.call("/token", &[("grant_type", "refresh_token"), ("refresh_token", token)]).await
    }

    /// What is in the tokens, whose signature is checked.
    pub fn read(&self, site: &Site, answer: &Page) -> Tokens {
        answer.says(200, "id_token");
        let all = answer.json();
        let claims = site.auth.keys.read(all["id_token"].as_str().unwrap()).unwrap();
        assert_eq!(
            (&claims["iss"], &claims["aud"]),
            (&json!(self.http.origin), &json!(self.app.id))
        );
        let access = all["access_token"].as_str().unwrap().to_owned();
        assert_eq!(claims["at_hash"], encode(&hash(&access)[..16]));
        let refresh = all["refresh_token"].as_str().unwrap_or_default().to_owned();
        Tokens { claims, access, refresh, all }
    }

    /// The whole way, for someone who is signed in already.
    pub async fn sign_in(&self, browser: &Browser) -> Tokens {
        let back = browser.open(&self.ask()).await;
        let answer = self.trade(&self.code(&back)).await;
        answer.says(200, "id_token");
        let all = answer.json();
        let body = all["id_token"].as_str().unwrap().split('.').nth(1).unwrap().to_owned();
        let claims = auth::secrets::decode(&body).unwrap();
        let claims: Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!(claims["nonce"], json!(*self.nonce.borrow()));
        Tokens {
            claims,
            access: all["access_token"].as_str().unwrap().into(),
            refresh: all["refresh_token"].as_str().unwrap_or_default().into(),
            all,
        }
    }

    /// What an access token still tells, if anything.
    pub async fn knows(&self, access: &str) -> Option<Value> {
        let headers = [("authorization", &*format!("Bearer {access}"))];
        let answer = self.http.ask(Method::GET, "/me", How::Program, &headers, String::new()).await;
        if answer.status == 401 {
            assert_eq!(answer.header("www-authenticate"), "Bearer error=\"invalid_token\"");
            return None;
        }
        Some(answer.says(200, "sub").json())
    }
}

#[track_caller]
fn refused(answer: &Page, status: u16, error: &str) {
    assert_eq!(
        (answer.status, &answer.json()["error"]),
        (status, &json!(error)),
        "{}",
        answer.text
    );
}

#[tokio::test]
async fn an_app_finds_everything_by_itself() {
    let site = Site::start().await;
    let browser = site.browser();
    let page = browser.open("/.well-known/openid-configuration").await;
    let found = page.says(200, "issuer").json();
    let at = |name: &str| format!("https://auth.example.com{name}");
    for (name, value) in [
        ("issuer", at("")),
        ("authorization_endpoint", at("/auth")),
        ("token_endpoint", at("/token")),
        ("userinfo_endpoint", at("/me")),
        ("jwks_uri", at("/jwks")),
        ("revocation_endpoint", at("/token/revocation")),
        ("end_session_endpoint", at("/session/end")),
    ] {
        assert_eq!(found[name], value);
    }
    let keys = browser.open("/jwks").await.json();
    let key = &keys["keys"][0];
    assert_eq!(
        (&key["kty"], &key["alg"], &key["use"]),
        (&json!("RSA"), &json!("RS256"), &json!("sig"))
    );
    for private in ["d", "p", "q", "dp", "dq", "qi"] {
        assert!(key[private].is_null(), "{private} is private");
    }
}

#[tokio::test]
async fn someone_signs_in_on_the_way_to_an_app() {
    let site = Site::start().await;
    let (mei, browser) = site.with_password("Mei", &["family"], "mei@example.com").await;
    browser.submit("/logout", &[]).await;
    let blog = Program::new(&site, register(&site, "blog", true));

    let ask = blog.ask();
    let page = browser.open(&ask).await;
    let form = page.next();
    assert!(form.starts_with("/login?next=%2Fauth%3F"), "{form}");
    let page = browser.open(&form).await;
    page.says(200, "to continue to The blog");
    let next = page.between("name=\"next\" value=\"", "\"").replace("&amp;", "&");
    assert_eq!(next, ask);
    let form = [("email", "mei@example.com"), ("password", crate::site::PASSWORD), ("next", &next)];
    browser.submit("/login", &form).await.goes_to(&ask);

    let answer = blog.trade(&blog.code(&browser.open(&ask).await)).await;
    let tokens = blog.read(&site, &answer);
    assert_eq!(answer.header("cache-control"), "no-store");
    let claims = &tokens.claims;
    assert_eq!(claims["sub"], mei.id);
    assert_eq!((&claims["name"], &claims["groups"]), (&json!("Mei"), &json!(["family"])));
    assert_eq!(
        (&claims["email"], &claims["email_verified"]),
        (&json!("mei@example.com"), &json!(false))
    );
    assert_eq!(claims["amr"], json!(["password"]));
    let life = claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap();
    assert_eq!((life, &tokens.all["expires_in"]), (10 * MINUTE, &json!(600)));
    let known = blog.knows(&tokens.access).await.unwrap();
    assert_eq!((&known["sub"], &known["name"]), (&json!(mei.id), &json!("Mei")));
    assert!(claims["sid"].is_string() && known["sid"].is_null());

    // The next time, and in the next app, there is no page in between.
    let mut wiki = Program::new(&site, register(&site, "wiki", false));
    wiki.scope = "openid".into();
    let tokens = wiki.sign_in(&browser).await;
    assert!(tokens.claims["name"].is_null() && tokens.claims["email"].is_null());
    assert_eq!(wiki.knows(&tokens.access).await.unwrap(), json!({ "sub": mei.id }));
}

#[tokio::test]
async fn nothing_leads_to_an_address_that_isnt_registered() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let mut blog = Program::new(&site, register(&site, "blog", true));
    blog.redirect_uri = "https://blog.example.com/callback/../evil".into();
    let page = browser.open(&blog.ask()).await;
    page.says(400, "The blog asked to lead back to an address that isn’t registered for it.");
    let page = browser.open(&blog.ask().replace("client_id=blog", "client_id=blag")).await;
    page.says(400, "This app isn’t registered here.");
    blog.redirect_uri = "https://blog.example.com/callback".into();
    let twice = blog.ask() + "&client_id=blog";
    browser.open(&twice).await.says(400, "more than once");
}

#[tokio::test]
async fn an_app_hears_what_is_wrong_with_its_request() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let blog = Program::new(&site, register(&site, "blog", true));
    let without = |ask: &str, name: &str| {
        let parts = ask.split('&').filter(|part| !part.starts_with(&format!("{name}=")));
        parts.collect::<Vec<_>>().join("&")
    };
    for (request, error) in [
        (without(&blog.ask(), "code_challenge"), "invalid_request"),
        (without(&blog.ask(), "code_challenge_method"), "invalid_request"),
        (blog.ask().replace("S256", "plain"), "invalid_request"),
        (blog.ask().replace("=code&", "=token&"), "unsupported_response_type"),
        (blog.ask().replace("scope=openid", "scope=open"), "invalid_scope"),
        (blog.ask() + "&request=x", "request_not_supported"),
        (blog.ask() + "&request_uri=x", "request_uri_not_supported"),
        (blog.ask() + "&response_mode=fragment", "invalid_request"),
        (blog.ask() + "&prompt=none%20login", "invalid_request"),
        (blog.ask() + "&max_age=soon", "invalid_request"),
    ] {
        let back = browser.open(&request).await;
        assert!(back.next().starts_with("https://blog.example.com/callback?"), "{}", back.next());
        assert_eq!(back.sent("error").as_deref(), Some(error), "{request}");
        assert_eq!(back.sent("iss").as_deref(), Some("https://auth.example.com"));
        assert!(back.sent("state").is_some() && back.sent("code").is_none());
    }
}

#[tokio::test]
async fn a_silent_request_shows_no_page() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let blog = Program::new(&site, register(&site, "blog", true));
    blog.code(&browser.open(&(blog.ask() + "&prompt=none")).await);
    let silent = blog.ask() + "&prompt=none&max_age=60";
    blog.code(&browser.open(&silent).await);
    site.later(HOUR);
    let back = browser.open(&silent).await;
    assert_eq!(back.sent("error").as_deref(), Some("login_required"));
    browser.submit("/logout", &[]).await;
    let back = browser.open(&(blog.ask() + "&prompt=none")).await;
    assert_eq!(back.sent("error").as_deref(), Some("login_required"));
}

#[tokio::test]
async fn an_app_can_ask_them_to_show_it_again() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let blog = Program::new(&site, register(&site, "blog", true));
    for more in ["&prompt=login", "&prompt=select_account", "&max_age=0"] {
        site.later(MINUTE);
        let form = browser.open(&(blog.ask() + more)).await.next();
        assert!(form.starts_with("/login?again=1&next=%2Fauth%3F"), "{form}");
        let page = browser.open(&form).await;
        page.says(200, "Confirm it’s you, Mei")
            .says(200, "The blog asks you to sign in once more.");
        let next = page.between("data-next=\"", "\"").replace("&amp;", "&");
        // Going on without it, or with a time of one's own making, leads back to the question.
        assert!(browser.open(&next).await.next().starts_with("/login?again=1"));
        let forged = next.replace("_since=1", "_since=0");
        assert!(browser.open(&forged).await.next().starts_with("/login?again=1"));
        browser.use_passkey(&next).await.goes_to(&next);
        let tokens = blog.read(&site, &blog.trade(&blog.code(&browser.open(&next).await)).await);
        assert_eq!(tokens.claims["amr"], json!(["passkey"]));
    }
}

#[tokio::test]
async fn someone_can_go_back_without_signing_in() {
    let site = Site::start().await;
    let browser = site.browser();
    let blog = Program::new(&site, register(&site, "blog", true));
    let form = browser.open(&blog.ask()).await.next();
    let page = browser.open(&form).await;
    page.says(200, "Back to The blog</a>");
    let cancel = page.between("<a href=\"https://blog.example.com", "\"").replace("&amp;", "&");
    let (place, query) = cancel.split_once('?').unwrap();
    assert_eq!(place, "/callback");
    assert!(query.contains("error=access_denied") && query.contains("state="), "{query}");
}

#[tokio::test]
async fn a_code_is_good_once_for_a_minute_and_for_one_app() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let blog = Program::new(&site, register(&site, "blog", true));
    let wiki = Program::new(&site, register(&site, "wiki", true));
    let new_code = async || blog.code(&browser.open(&blog.ask()).await);

    let code = new_code().await;
    refused(&wiki.trade(&code).await, 400, "invalid_grant");
    let tokens = blog.read(&site, &blog.trade(&code).await);
    assert!(blog.knows(&tokens.access).await.is_some());
    // Whoever has it a second time may have stolen it, so what it gave is void as well.
    refused(&blog.trade(&code).await, 400, "invalid_grant");
    assert_eq!(blog.knows(&tokens.access).await, None);
    refused(&blog.refresh(&tokens.refresh).await, 400, "invalid_grant");

    let code = new_code().await;
    blog.verifier.replace(random(32));
    refused(&blog.trade(&code).await, 400, "invalid_grant");

    let code = new_code().await;
    site.sql("UPDATE codes SET expires_at = expires_at - 60", &[]);
    refused(&blog.trade(&code).await, 400, "invalid_grant");

    let code = new_code().await;
    let elsewhere = [
        ("grant_type", "authorization_code"),
        ("code", &*code),
        ("redirect_uri", "https://blog.example.com/other"),
        ("code_verifier", &*blog.verifier.borrow().clone()),
    ];
    refused(&blog.call("/token", &elsewhere).await, 400, "invalid_grant");

    refused(&blog.trade("no such code").await, 400, "invalid_grant");
    refused(
        &blog.call("/token", &[("grant_type", "password")]).await,
        400,
        "unsupported_grant_type",
    );
    refused(&blog.call("/token", &[]).await, 400, "invalid_request");
}

#[tokio::test]
async fn a_server_has_to_show_its_secret() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let mut blog = Program::new(&site, register(&site, "blog", true));
    let code = blog.code(&browser.open(&blog.ask()).await);
    let right = blog.secret.replace("a guess".into());
    refused(&blog.trade(&code).await, 401, "invalid_client");
    blog.secret = None;
    refused(&blog.trade(&code).await, 401, "invalid_client");
    // The code is still good for the one it was made for.
    blog.secret = right;
    blog.read(&site, &blog.trade(&code).await);

    // The first version kept secrets as they were. They still count.
    let old = "a secret from before";
    site.sql("UPDATE apps SET secret_hash = NULL, secret = ?", &[&old]);
    refused(&blog.refresh("x").await, 401, "invalid_client");
    blog.secret = Some(old.into());
    refused(&blog.refresh("x").await, 400, "invalid_grant");

    // A page in a browser has none, and isn't believed if it sends one.
    let mut page = Program::new(&site, register(&site, "page", false));
    let code = page.code(&browser.open(&page.ask()).await);
    page.secret = Some("x".into());
    refused(&page.trade(&code).await, 401, "invalid_client");
}

#[tokio::test]
async fn refresh_tokens_bring_what_has_changed() {
    let site = Site::start().await;
    let (mei, browser) = site.with_passkey("Mei", &["family"]).await;
    let blog = Program::new(&site, register(&site, "blog", true));
    let first = blog.sign_in(&browser).await;
    site.sql("UPDATE people SET name = 'Mei Lin' WHERE id = ?", &[&mei.id]);
    site.sql("DELETE FROM memberships WHERE person_id = ?", &[&mei.id]);
    let second = blog.read(&site, &blog.refresh(&first.refresh).await);
    assert_eq!((&second.claims["name"], &second.claims["groups"]), (&json!("Mei Lin"), &json!([])));
    assert_eq!(second.claims["sid"], first.claims["sid"]);
    assert_eq!(second.claims["auth_time"], first.claims["auth_time"]);
    assert!(second.claims["nonce"].is_null());
    // A server keeps its token until it is worn; then there is a new one, and the old one ends all.
    assert_eq!(second.refresh, first.refresh);
    site.sql("UPDATE tokens SET issued_at = issued_at - ?", &[&(22 * DAY)]);
    let third = blog.read(&site, &blog.refresh(&first.refresh).await);
    assert_ne!(third.refresh, first.refresh);
    refused(&blog.refresh(&first.refresh).await, 400, "invalid_grant");
    refused(&blog.refresh(&third.refresh).await, 400, "invalid_grant");
    assert_eq!(blog.knows(&third.access).await, None);

    // Less than before is fine, more isn't.
    let tokens = blog.sign_in(&browser).await;
    let ask = async |scope| {
        let fields = [
            ("grant_type", "refresh_token"),
            ("refresh_token", &*tokens.refresh),
            ("scope", scope),
        ];
        blog.call("/token", &fields).await
    };
    let less = blog.read(&site, &ask("openid").await);
    assert!(less.claims["name"].is_null());
    refused(&ask("openid offline_access").await, 400, "invalid_scope");
    assert_eq!(blog.read(&site, &blog.refresh(&tokens.refresh).await).claims["name"], "Mei Lin");
}

#[tokio::test]
async fn a_page_gets_a_new_refresh_token_every_time() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let page = Program::new(&site, register(&site, "page", false));
    let first = page.sign_in(&browser).await;
    let second = page.read(&site, &page.refresh(&first.refresh).await);
    assert_ne!(second.refresh, first.refresh);
    // A thief uses the one from before.
    refused(&page.refresh(&first.refresh).await, 400, "invalid_grant");
    refused(&page.refresh(&second.refresh).await, 400, "invalid_grant");
    assert_eq!(page.knows(&second.access).await, None);
}

#[tokio::test]
async fn tokens_can_be_handed_back() {
    let site = Site::start().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let blog = Program::new(&site, register(&site, "blog", true));
    let wiki = Program::new(&site, register(&site, "wiki", true));
    let hand_back = async |program: &Program, token: &str| {
        let answer = program.call("/token/revocation", &[("token", token)]).await;
        assert_eq!(answer.status, 200);
    };
    let tokens = blog.sign_in(&browser).await;
    hand_back(&wiki, &tokens.access).await;
    hand_back(&blog, "no such token").await;
    assert!(blog.knows(&tokens.access).await.is_some());
    hand_back(&blog, &tokens.access).await;
    assert_eq!(blog.knows(&tokens.access).await, None);
    let next = blog.read(&site, &blog.refresh(&tokens.refresh).await);
    hand_back(&blog, &tokens.refresh).await;
    assert_eq!(blog.knows(&next.access).await, None);
    refused(&blog.refresh(&tokens.refresh).await, 400, "invalid_grant");
}

#[tokio::test]
async fn tokens_end_with_the_device_and_the_person() {
    let site = Site::start().await;
    let (mei, browser) = site.with_password("Mei", &[], "mei@example.com").await;
    let blog = Program::new(&site, register(&site, "blog", true));
    let mut plain = register(&site, "plain", true);
    plain.app.settings.refresh_tokens = false;
    let plain = Program::new(&site, save(&site, plain.app));
    let plain = Program { secret: Some(renew(&site, &plain.app)), ..plain };
    assert_eq!(plain.sign_in(&browser).await.refresh, "");

    // Nothing lasts longer than the device: here it has five minutes left.
    site.sql("UPDATE devices SET expires_at = unixepoch() + 300", &[]);
    let tokens = blog.sign_in(&browser).await;
    let left = tokens.all["expires_in"].as_i64().unwrap();
    assert!((295..=300).contains(&left), "{left}");
    site.later(300);
    refused(&blog.refresh(&tokens.refresh).await, 400, "invalid_grant");

    browser.use_password("mei@example.com", crate::site::PASSWORD).await;
    let tokens = blog.sign_in(&browser).await;
    site.sql("UPDATE people SET disabled_at = 1 WHERE id = ?", &[&mei.id]);
    assert_eq!(blog.knows(&tokens.access).await, None);
    refused(&blog.refresh(&tokens.refresh).await, 400, "invalid_grant");
    site.sql("UPDATE people SET disabled_at = NULL WHERE id = ?", &[&mei.id]);
    assert!(blog.knows(&tokens.access).await.is_some());
    browser.submit("/logout", &[]).await;
    assert_eq!(blog.knows(&tokens.access).await, None);
    refused(&blog.refresh(&tokens.refresh).await, 400, "invalid_grant");
}

fn renew(site: &Site, app: &App) -> String {
    site.auth.db.with(|db| apps::save(db, app, true)).unwrap().unwrap()
}

/// An application's server that writes down which sign-outs it hears of.
struct Listener {
    app: Registered,
    heard: Mutex<mpsc::UnboundedReceiver<Value>>,
}

impl Listener {
    async fn start(site: &Site, id: &str) -> Listener {
        let (hears, heard) = mpsc::unbounded_channel();
        let socket = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let at = format!("http://127.0.0.1:{}", socket.local_addr().unwrap().port());
        let auth = Arc::clone(&site.auth);
        let hear = async move |State(hears): State<mpsc::UnboundedSender<Value>>, body: String| {
            let token = form_urlencoded::parse(body.as_bytes()).next().unwrap();
            assert_eq!(token.0, "logout_token");
            hears.send(auth.keys.read(&token.1).unwrap()).unwrap();
        };
        let router = Router::new().route("/sign-out", post(hear)).with_state(hears);
        tokio::spawn(async move { axum::serve(socket, router).await.unwrap() });
        let settings = Settings {
            name: format!("The {id}"),
            redirect_uris: vec!["http://localhost/callback".into()],
            post_logout_redirect_uris: vec!["http://localhost/".into()],
            backchannel_logout_uri: Some(format!("{at}/sign-out")),
            refresh_tokens: true,
            native: true,
            confidential: true,
            ..Settings::default()
        };
        let app = save(site, App { id: id.into(), settings });
        Listener { app, heard: heard.into() }
    }

    fn program(&self, site: &Site) -> Program {
        let app = self.app.app.clone();
        let mut program = Program::new(site, Registered { app, secret: self.app.secret.clone() });
        // On someone's own computer, the port is free anew each time.
        program.redirect_uri = "http://localhost:51234/callback".into();
        program
    }

    /// The session it hears the end of.
    async fn hears(&self) -> Value {
        let mut heard = self.heard.lock().await;
        let token = tokio::time::timeout(Duration::from_secs(5), heard.recv()).await;
        let token = token.expect("nothing was heard").unwrap();
        assert_eq!(token["aud"], self.app.app.id);
        assert!(token["jti"].is_string() && token["nonce"].is_null());
        let event = "http://schemas.openid.net/event/backchannel-logout";
        assert_eq!(token["events"][event], json!({}));
        token["sid"].clone()
    }

    async fn heard_nothing(&self) -> bool {
        tokio::time::sleep(Duration::from_millis(150)).await;
        self.heard.lock().await.is_empty()
    }
}

#[tokio::test]
async fn apps_hear_of_every_sign_out() {
    let site = Site::local().await;
    let (_, admin) = site.with_passkey("Alicia", &["admin"]).await;
    let (mei, browser) = site.with_password("Mei", &[], "mei@example.com").await;
    let blog = Listener::start(&site, "blog").await;
    let program = blog.program(&site);
    let session = async || program.sign_in(&browser).await.claims["sid"].clone();

    let sid = session().await;
    browser.submit("/logout", &[]).await;
    assert_eq!(blog.hears().await, sid);

    browser.use_password("mei@example.com", crate::site::PASSWORD).await;
    let sid = session().await;
    let device = browser.cookies.borrow()["device"].split('.').next().unwrap().to_owned();
    admin.submit(&format!("/admin/devices/{device}/delete"), &[]).await;
    assert_eq!(blog.hears().await, sid);

    browser.use_password("mei@example.com", crate::site::PASSWORD).await;
    let sid = session().await;
    admin.submit(&format!("/admin/people/{}/off", mei.id), &[]).await;
    assert_eq!(blog.hears().await, sid);
    admin.submit(&format!("/admin/people/{}/on", mei.id), &[]).await;

    // Someone else signs in on the same browser.
    browser.use_password("mei@example.com", crate::site::PASSWORD).await;
    let sid = session().await;
    browser.keys.swap(&admin.keys);
    browser.use_passkey("/account").await;
    assert_eq!(blog.hears().await, sid);
    assert_eq!(browser.is().await.as_deref(), Some("Alicia"));

    let sid = session().await;
    browser.keys.swap(&admin.keys);
    admin.submit("/admin/apps/blog/delete", &[]).await.goes_to("/admin/apps");
    assert_eq!(blog.hears().await, sid);
    assert!(blog.heard_nothing().await);
}

#[tokio::test]
async fn an_app_leads_someone_here_to_sign_out() {
    let site = Site::local().await;
    let (_, browser) = site.with_passkey("Mei", &[]).await;
    let (blog, wiki) = (Listener::start(&site, "blog").await, Listener::start(&site, "wiki").await);
    let program = blog.program(&site);
    let tokens = program.sign_in(&browser).await;
    let other = wiki.program(&site).sign_in(&browser).await;
    let hint = tokens.all["id_token"].as_str().unwrap();
    let back = "http://localhost:4321/";
    let fields = [("id_token_hint", hint), ("post_logout_redirect_uri", back), ("state", "s 1")];
    let query = form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish();
    let page = browser.open(&format!("/session/end?{query}")).await;
    page.says(200, "Sign out everywhere?").says(200, "You’re signed out of The blog already.");
    assert!(browser.is().await.is_some());

    // Of this app alone,
    browser.submit("/session/end/confirm", &fields).await.goes_to(&format!("{back}?state=s+1"));
    assert_eq!(program.knows(&tokens.access).await, None);
    assert!(wiki.program(&site).knows(&other.access).await.is_some());
    assert!(browser.is().await.is_some());
    assert!(blog.heard_nothing().await && wiki.heard_nothing().await);
    // or of all of them.
    let mut all = fields.to_vec();
    all.push(("all", "1"));
    browser.submit("/session/end/confirm", &all).await.goes_to(&format!("{back}?state=s+1"));
    assert_eq!(browser.is().await, None);
    assert_eq!(wiki.hears().await, other.claims["sid"]);
    // No one is left to ask.
    browser.open(&format!("/session/end?{query}")).await.goes_to(&format!("{back}?state=s+1"));
    browser.open("/session/end").await.goes_to("/signed-out");

    let bad = async |query: &str| browser.open(&format!("/session/end?{query}")).await;
    let elsewhere = "client_id=blog&post_logout_redirect_uri=https%3A%2F%2Fevil.example%2F";
    bad(elsewhere).await.says(400, "an address that isn’t registered");
    bad("post_logout_redirect_uri=http%3A%2F%2Flocalhost%2F").await.says(400, "isn’t registered");
    bad("id_token_hint=a.b.c").await.says(400, "a token that isn’t from here");
    bad(&format!("id_token_hint={hint}&client_id=wiki")).await.says(400, "belongs to another one");
}

#[tokio::test]
async fn a_form_from_another_site_goes_on_as_an_address() {
    let site = Site::start().await;
    let blog = Program::new(&site, register(&site, "blog", true));
    let browser = site.browser();
    let ask = blog.ask();
    let headers = [("origin", "https://blog.example.com")];
    let body = ask.strip_prefix("/auth?").unwrap().to_owned();
    let answer = browser.ask(Method::POST, "/auth", How::Page, &headers, body).await;
    let mut sent: Vec<_> = answer.next().split(['?', '&']).map(str::to_owned).collect();
    let mut asked: Vec<_> = ask.split(['?', '&']).map(str::to_owned).collect();
    sent.sort();
    asked.sort();
    assert_eq!(sent, asked);
}
