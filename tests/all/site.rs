//! What the tests share: a running service, browsers that visit it, and passkeys without a device.

use std::{cell::RefCell, collections::BTreeMap, fs, path::PathBuf, sync::OnceLock};

use auth::{
    Auth, Service,
    config::{self, Config},
    db::DAY,
    links,
    oidc::keys::Keys,
    people::{self, Person},
    secrets::{self, decode, encode, hash_of},
    web,
};
use aws_lc_rs::{
    rand::SystemRandom,
    signature::{
        ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair, ML_DSA_44_SIGNING,
        PqdsaKeyPair,
    },
};
use reqwest::{Client, Method, header::HeaderMap, redirect::Policy};
use rusqlite::{ToSql, types::FromSql};
use serde_cbor_2::Value as Cbor;
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::oneshot};

/// What only Caddy and the service know.
pub const PROXY_KEY: &str = "what Caddy shows with every request";
pub const PASSWORD: &str = "lanterns over the quiet sea";

pub struct Site {
    pub auth: Auth,
    /// Where it listens, whatever its own address is.
    at: String,
    pub folder: PathBuf,
    _running: oneshot::Sender<()>,
}

pub fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("auth-test-{}", secrets::random(9)))
}

/// Making keys takes a while, so all sites here have the same.
fn put_keys(folder: &PathBuf) {
    static KEYS: OnceLock<Vec<u8>> = OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        let folder = self::folder();
        fs::create_dir_all(&folder).unwrap();
        Keys::load(&folder).unwrap();
        let keys = fs::read(folder.join("keys.json")).unwrap();
        fs::remove_dir_all(folder).unwrap();
        keys
    });
    fs::create_dir_all(folder).unwrap();
    fs::write(folder.join("keys.json"), keys).unwrap();
}

impl Site {
    /// As on the server: behind Caddy, at an address of its own.
    pub async fn start() -> Site {
        Site::on("https://auth.example.com", folder()).await
    }

    /// As on someone's own computer, where applications can hear of sign-outs.
    pub async fn local() -> Site {
        Site::on("", folder()).await
    }

    /// With what is already in a folder.
    pub async fn on(issuer: &str, folder: PathBuf) -> Site {
        Site::answering_for(&[], issuer, folder).await
    }

    /// With websites of its own (src/sites), each with the folder of its documents.
    pub async fn answering_for(sites: &[(&str, PathBuf)], issuer: &str, folder: PathBuf) -> Site {
        let sites = sites.iter().map(|(origin, documents)| config::Site {
            origin: (*origin).to_owned(),
            documents: documents.clone(),
        });
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let at = format!("http://localhost:{port}");
        let here = issuer.is_empty();
        if !folder.join("keys.json").exists() {
            put_keys(&folder);
        }
        let config = Config {
            issuer: if here { at.clone() } else { issuer.into() },
            home: "https://example.com/".into(),
            rp_id: if here { "localhost" } else { "example.com" }.into(),
            rp_name: "example.com".into(),
            data: folder.clone(),
            port,
            proxy_key: Some(PROXY_KEY.into()),
            sites: sites.collect(),
        };
        let auth = Service::new(config.checked().unwrap()).unwrap();
        let (running, stopped) = oneshot::channel::<()>();
        tokio::spawn(web::serve(auth.clone(), listener, async {
            let _ = stopped.await;
        }));
        Site { auth, at: format!("http://127.0.0.1:{port}"), folder, _running: running }
    }

    pub fn browser(&self) -> Browser {
        self.browser_at(&self.auth.config.issuer)
    }

    /// One that visits another host which the service answers on, where it has other cookies.
    pub fn browser_at(&self, origin: &str) -> Browser {
        Browser {
            at: self.at.clone(),
            origin: origin.into(),
            client: Client::builder().redirect(Policy::none()).no_proxy().build().unwrap(),
            cookies: RefCell::default(),
            ip: RefCell::new("203.0.113.7".into()),
            network: RefCell::default(),
            keys: RefCell::default(),
        }
    }

    pub fn add(&self, name: &str, groups: &[&str]) -> Person {
        let groups: Vec<_> = groups.iter().map(|&group| group.to_owned()).collect();
        self.auth.db.change(|db| people::create(db, name, &groups)).unwrap()
    }

    pub fn find(&self, person: &Person) -> Person {
        self.auth.db.with(|db| people::find(db, &person.id)).unwrap().unwrap()
    }

    /// The path of a new link.
    pub fn link(&self, person: &Person) -> String {
        self.auth.db.change(|db| links::create(db, &person.id, 7 * DAY)).unwrap().0
    }

    /// Someone new, in a browser where they made a passkey with a link.
    pub async fn with_passkey(&self, name: &str, groups: &[&str]) -> (Person, Browser) {
        let person = self.add(name, groups);
        let browser = self.browser();
        browser.make_passkey(&format!("{}/passkey", self.link(&person))).await.goes_to("/welcome");
        (self.find(&person), browser)
    }

    /// Someone new, in a browser where they set a password with a link.
    pub async fn with_password(
        &self,
        name: &str,
        groups: &[&str],
        email: &str,
    ) -> (Person, Browser) {
        let person = self.add(name, groups);
        let browser = self.browser();
        let form = [("email", email), ("password", PASSWORD)];
        let done = browser.send(&format!("{}/password", self.link(&person)), &form).await;
        done.goes_to("/welcome");
        (self.find(&person), browser)
    }

    /// Whom the trusted networks sign in.
    pub fn trust(&self, person: Option<&Person>) {
        let id = person.map(|person| person.id.as_str());
        self.auth.db.with(|db| auth::db::set_setting(db, "network_person", id)).unwrap();
    }

    /// Changes the database behind the service's back, such as to let time pass.
    pub fn sql(&self, sql: &str, values: &[&dyn ToSql]) -> usize {
        self.auth.db.with(|db| Ok(db.execute(sql, values)?)).unwrap()
    }

    pub fn ask<T: FromSql>(&self, sql: &str) -> T {
        self.auth.db.with(|db| Ok(db.query_row(sql, [], |row| row.get(0))?)).unwrap()
    }

    /// Lets time pass for everyone who is signed in.
    pub fn later(&self, seconds: i64) {
        self.sql(
            "UPDATE devices SET created_at = created_at - ?1, seen_at = seen_at - ?1,
               proven_at = proven_at - ?1, passkey_at = passkey_at - ?1,
               expires_at = expires_at - ?1",
            &[&seconds],
        );
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

pub struct Browser {
    at: String,
    pub origin: String,
    client: Client,
    pub cookies: RefCell<BTreeMap<String, String>>,
    pub ip: RefCell<String>,
    /// The trusted network it is on, as Caddy says.
    pub network: RefCell<String>,
    pub keys: RefCell<Vec<Key>>,
}

/// How a request comes about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Someone opens a page, or sends its form.
    Page,
    /// The page's own script asks.
    Script,
    /// Something else than a browser.
    Program,
}

impl Browser {
    /// Any request at all.
    pub async fn ask(
        &self,
        method: Method,
        path: &str,
        how: How,
        headers: &[(&str, &str)],
        body: String,
    ) -> Page {
        let mut all = BTreeMap::from([
            ("host", self.origin.split_once("://").unwrap().1.to_owned()),
            ("x-proxy-key", PROXY_KEY.into()),
            ("x-forwarded-for", self.ip.borrow().clone()),
            ("x-trusted-network", self.network.borrow().clone()),
        ]);
        if how != How::Program {
            let agent = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
                         (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";
            all.insert("user-agent", agent.into());
            let page = how == How::Page;
            all.insert("sec-fetch-mode", if page { "navigate" } else { "cors" }.into());
            all.insert("sec-fetch-dest", if page { "document" } else { "empty" }.into());
            let itself = page && method == Method::GET;
            all.insert("sec-fetch-site", if itself { "none" } else { "same-origin" }.into());
            all.insert("accept", if page { "text/html" } else { "application/json" }.into());
            if method != Method::GET {
                all.insert("origin", self.origin.clone());
            }
        }
        for (name, value) in headers {
            all.insert(name, (*value).into());
        }
        let cookies: Vec<_> =
            self.cookies.borrow().iter().map(|(name, value)| format!("{name}={value}")).collect();
        let mut request = self.client.request(method, format!("{}{path}", self.at)).body(body);
        for (name, value) in all.into_iter().filter(|(_, value)| !value.is_empty()) {
            request = request.header(name, value);
        }
        if !cookies.is_empty() {
            request = request.header("cookie", cookies.join("; "));
        }
        let answer = request.send().await.unwrap();
        let mut set = Vec::new();
        for line in answer.headers().get_all("set-cookie") {
            let line = line.to_str().unwrap().to_owned();
            let (name, value) = line.split(';').next().unwrap().split_once('=').unwrap();
            if line.contains("Max-Age=0") {
                self.cookies.borrow_mut().remove(name);
            } else {
                self.cookies.borrow_mut().insert(name.into(), value.into());
            }
            set.push(line);
        }
        Page {
            status: answer.status().as_u16(),
            headers: answer.headers().clone(),
            cookies: set,
            text: answer.text().await.unwrap(),
        }
    }

    /// Opens a page, without going on to where it leads.
    pub async fn open(&self, path: &str) -> Page {
        self.ask(Method::GET, path, How::Page, &[], String::new()).await
    }

    fn form(fields: &[(&str, &str)]) -> String {
        form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish()
    }

    /// Sends the form of a page, without a script.
    pub async fn submit(&self, path: &str, fields: &[(&str, &str)]) -> Page {
        self.ask(Method::POST, path, How::Page, &[], Browser::form(fields)).await
    }

    /// Sends it as the page's script does.
    pub async fn send(&self, path: &str, fields: &[(&str, &str)]) -> Page {
        self.ask(Method::POST, path, How::Script, &[], Browser::form(fields)).await
    }

    pub async fn send_json(&self, path: &str, body: &Value) -> Page {
        let headers = [("content-type", "application/json")];
        self.ask(Method::POST, path, How::Script, &headers, body.to_string()).await
    }

    /// What a server sends to another, with what it has to show.
    pub async fn call(&self, path: &str, bearer: &str, fields: &[(&str, &str)]) -> Page {
        let headers = [("authorization", bearer)];
        let headers = if bearer.is_empty() { &[][..] } else { &headers };
        self.ask(Method::POST, path, How::Program, headers, Browser::form(fields)).await
    }

    /// Makes a passkey, as the button for it does.
    pub async fn make_passkey(&self, at: &str) -> Page {
        let asked = self.send_json(&format!("{at}/options"), &json!({})).await;
        if asked.status != 200 || asked.json()["options"].is_null() {
            return asked;
        }
        let asked = asked.json();
        let (key, answer) = Key::make(&asked["options"], &self.origin);
        self.keys.borrow_mut().push(key);
        let answer = json!({ "asked": asked["asked"], "answer": answer });
        self.send_json(&format!("{at}/verify"), &answer).await
    }

    /// Signs in with the newest passkey here.
    pub async fn use_passkey(&self, next: &str) -> Page {
        let asked = self.send_json("/login/passkey/options", &json!({})).await.json();
        let answer = {
            let keys = self.keys.borrow();
            keys.last().unwrap().sign(&asked["options"], &self.origin, SURE)
        };
        let answer = json!({ "asked": asked["asked"], "answer": answer, "next": next });
        self.send_json("/login/passkey/verify", &answer).await
    }

    pub async fn use_password(&self, email: &str, password: &str) -> Page {
        self.send("/login", &[("email", email), ("password", password), ("keep", "on")]).await
    }

    /// Whom the account page greets, if anyone is signed in.
    pub async fn is(&self) -> Option<String> {
        let page = self.ask(Method::GET, "/account", How::Script, &[], String::new()).await;
        (page.status == 200 && page.text.contains("<h1>"))
            .then(|| page.between("<h1>", "</h1>").to_owned())
    }
}

pub struct Page {
    pub status: u16,
    pub headers: HeaderMap,
    pub cookies: Vec<String>,
    pub text: String,
}

impl Page {
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |value| value.to_str().unwrap())
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text)
            .unwrap_or_else(|_| panic!("{} isn't JSON: {}", self.status, self.text))
    }

    /// Where it leads, by an address or by what the script hears.
    pub fn next(&self) -> String {
        if self.status == 303 {
            return self.header("location").to_owned();
        }
        let said = serde_json::from_str::<Value>(&self.text).unwrap_or_default();
        said["redirect"].as_str().unwrap_or_default().to_owned()
    }

    #[track_caller]
    pub fn goes_to(&self, place: &str) -> &Page {
        assert_eq!(self.next(), place, "{} {}", self.status, self.text);
        self
    }

    /// The words on a page, without their markup.
    fn words(&self) -> String {
        let parts =
            self.text.split('<').map(|part| part.split_once('>').map_or(part, |(_, words)| words));
        parts.collect()
    }

    /// A page or an answer of this status, with these words or this markup in it.
    #[track_caller]
    pub fn says(&self, status: u16, words: &str) -> &Page {
        assert!(
            self.status == status && (self.text.contains(words) || self.words().contains(words)),
            "{status} “{words}” was expected of {} {}\n{}",
            self.status,
            self.header("location"),
            self.words()
        );
        self
    }

    #[track_caller]
    pub fn between(&self, before: &str, after: &str) -> &str {
        let found = self.text.split_once(before).and_then(|(_, rest)| rest.split_once(after));
        found.unwrap_or_else(|| panic!("no {before}…{after} in {}", self.text)).0
    }

    /// One of the values that came with the address it leads to.
    pub fn sent(&self, name: &str) -> Option<String> {
        let query = self.next().split_once('?')?.1.to_owned();
        form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    }
}

/// A passkey, as a phone or a password manager keeps it.
pub struct Key {
    pub id: Vec<u8>,
    secret: Secret,
    person: Vec<u8>,
}

/// The kinds of keys that devices make. This service asks for the first; its first version also
/// took the others.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Es256,
    Ed25519,
    MlDsa44,
}

enum Secret {
    Es256(EcdsaKeyPair),
    Ed25519(Ed25519KeyPair),
    MlDsa44(PqdsaKeyPair),
}

/// What an authenticator says of itself: someone is there, and it checked who.
const THERE: u8 = 1;
const CHECKED: u8 = 4;
const SYNCED: u8 = 8 | 16;
const HAS_KEY: u8 = 64;
pub const SURE: u8 = THERE | CHECKED | SYNCED;
pub const UNSURE: u8 = THERE | SYNCED;

impl Key {
    pub fn new(person: &str) -> Key {
        Key::of(Kind::Es256, person)
    }

    pub fn of(kind: Kind, person: &str) -> Key {
        let mut id = [0; 32];
        getrandom::fill(&mut id).unwrap();
        let secret = match kind {
            Kind::Es256 => {
                Secret::Es256(EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).unwrap())
            }
            Kind::Ed25519 => Secret::Ed25519(Ed25519KeyPair::generate().unwrap()),
            Kind::MlDsa44 => Secret::MlDsa44(PqdsaKeyPair::generate(&ML_DSA_44_SIGNING).unwrap()),
        };
        Key { id: id.to_vec(), secret, person: person.as_bytes().to_vec() }
    }

    pub fn id(&self) -> String {
        encode(&self.id)
    }

    /// The public half as COSE writes it.
    pub fn public(&self) -> Vec<u8> {
        let int = Cbor::Integer;
        let bytes = |bytes: &[u8]| Cbor::Bytes(bytes.to_vec());
        let parts = match &self.secret {
            Secret::Es256(key) => {
                let (x, y) = key.public_key().as_ref()[1..].split_at(32);
                vec![(1, int(2)), (3, int(-7)), (-1, int(1)), (-2, bytes(x)), (-3, bytes(y))]
            }
            Secret::Ed25519(key) => {
                let key = bytes(key.public_key().as_ref());
                vec![(1, int(1)), (3, int(-8)), (-1, int(6)), (-2, key)]
            }
            Secret::MlDsa44(key) => {
                vec![(1, int(7)), (3, int(-48)), (-1, bytes(key.public_key().as_ref()))]
            }
        };
        let map = parts.into_iter().map(|(name, value)| (int(name), value)).collect();
        serde_cbor_2::to_vec(&Cbor::Map(map)).unwrap()
    }

    fn signature(&self, message: &[u8]) -> Vec<u8> {
        match &self.secret {
            Secret::Es256(key) => {
                key.sign(&SystemRandom::new(), message).unwrap().as_ref().to_vec()
            }
            Secret::Ed25519(key) => key.sign(message).as_ref().to_vec(),
            Secret::MlDsa44(key) => {
                let mut signature = vec![0; ML_DSA_44_SIGNING.signature_len()];
                key.sign(message, &mut signature).unwrap();
                signature
            }
        }
    }

    fn data(domain: &Value, flags: u8) -> Vec<u8> {
        let mut data = hash_of(domain.as_str().unwrap().as_bytes()).to_vec();
        data.push(flags);
        data.extend([0; 4]);
        data
    }

    fn client(kind: &str, options: &Value, origin: &str) -> String {
        let challenge = &options["challenge"];
        json!({ "type": kind, "challenge": challenge, "origin": origin, "crossOrigin": false })
            .to_string()
    }

    fn make(options: &Value, origin: &str) -> (Key, Value) {
        let person = decode(options["user"]["id"].as_str().unwrap()).unwrap();
        let key = Key::new(std::str::from_utf8(&person).unwrap());
        let mut data = Key::data(&options["rp"]["id"], SURE | HAS_KEY);
        data.extend([0; 16]);
        data.extend((key.id.len() as u16).to_be_bytes());
        data.extend(&key.id);
        data.extend(key.public());
        let text = |text: &str| Cbor::Text(text.into());
        let attestation = Cbor::Map(BTreeMap::from([
            (text("fmt"), text("none")),
            (text("attStmt"), Cbor::Map(BTreeMap::new())),
            (text("authData"), Cbor::Bytes(data)),
        ]));
        let answer = json!({
            "id": key.id(),
            "rawId": key.id(),
            "type": "public-key",
            "response": {
                "clientDataJSON": encode(Key::client("webauthn.create", options, origin)),
                "attestationObject": encode(serde_cbor_2::to_vec(&attestation).unwrap()),
                "transports": ["internal"],
            },
        });
        (key, answer)
    }

    pub fn sign(&self, options: &Value, origin: &str, flags: u8) -> Value {
        let data = Key::data(&options["rpId"], flags);
        let client = Key::client("webauthn.get", options, origin);
        let message = [data.as_slice(), &hash_of(client.as_bytes())].concat();
        json!({
            "id": self.id(),
            "rawId": self.id(),
            "type": "public-key",
            "response": {
                "clientDataJSON": encode(client),
                "authenticatorData": encode(data),
                "signature": encode(self.signature(&message)),
                "userHandle": encode(&self.person),
            },
        })
    }
}
