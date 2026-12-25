//! This service as the blog meets it, for the blog's own checks that it keeps to what both agreed
//! on (docs/api/ and web/scripts/api/check.mjs in the blog's repository), which count on what is
//! said here. It runs on this computer with an empty database of its own, which is gone when it
//! stops:
//!
//!   cargo run --example contract_issuer -- [--port 3999] [--site http://localhost:8080]
//!     [--documents <folder>]
//!
//! It listens at `--port` as itself and at `--site` as Caddy lets it answer for the blog, whose
//! locked documents are in `--documents`. Five readers are already signed in on devices whose
//! cookies the checks ask for, so a sign-in never stops at a page. For the checks alone:
//!
//!   GET  /api/health                     what there is to check at the site
//!   GET  /contract/readers               each reader's id, name, groups and device cookie
//!   POST /contract/readers/<role>/off    turns a reader off, as the admin page does
//!   POST /contract/readers/<role>/on     turns them back on, on a new device

use std::{
    collections::BTreeMap,
    env, fs,
    net::SocketAddr,
    path::{Path as Folder, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, bail};
use auth::{
    Auth, Service,
    config::{Config, Site},
    db::{DAY, now},
    devices,
    people::{self, Person},
    secrets, web,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use rusqlite::params;
use serde_json::{Map, Value, json};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};
use url::Url;

/// The last one is turned off by the checks, to see them out of the blog as well.
const ROLES: [(&str, &str, &[&str]); 5] = [
    ("admin", "测试管理员", &["admin"]),
    ("family", "测试家人", &["family"]),
    ("friend", "测试朋友", &["friends"]),
    ("guest", "测试访客", &[]),
    ("leaver", "测试离开的人", &["friends"]),
];

struct Reader {
    person: Person,
    cookie: String,
}

struct Contract {
    auth: Auth,
    readers: Mutex<BTreeMap<String, Reader>>,
}

fn main() -> ExitCode {
    let folder = env::temp_dir().join(format!("contract-issuer-{}", secrets::random(9)));
    let done = run(&folder);
    // The database is for this run alone, however it ends.
    let _ = fs::remove_dir_all(&folder);
    if let Err(error) = done {
        eprintln!("{error:#}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[tokio::main]
async fn run(folder: &Folder) -> Result<()> {
    let (mut port, mut site) = (3999, "http://localhost:8080".to_owned());
    let mut documents = folder.join("no documents");
    let mut words = env::args().skip(1);
    while let Some(word) = words.next() {
        let value = words.next().with_context(|| format!("{word} needs a value"))?;
        match word.as_str() {
            "--port" => port = value.parse().context("--port must be a port")?,
            "--site" => site = value,
            "--documents" => documents = PathBuf::from(value),
            _ => bail!("unknown option {word}"),
        }
    }
    let address = Url::parse(&site).context("--site must be an address")?;
    let origin = address.origin().ascii_serialization();
    let site_port = address.port_or_known_default().context("--site must have a port")?;
    let itself = listen(port, "--port").await?;
    let for_site = listen(site_port, "--site").await?;
    let config = Config {
        issuer: format!("http://localhost:{port}"),
        home: format!("{origin}/"),
        rp_id: "localhost".into(),
        rp_name: "nymphilia.com".into(),
        data: folder.to_owned(),
        port,
        proxy_key: None,
        sites: vec![Site { origin: origin.clone(), documents }],
    };
    let auth = Service::new(config.checked()?)?;
    let mut readers = BTreeMap::new();
    for (role, name, groups) in ROLES {
        let groups: Vec<String> = groups.iter().map(|&group| group.into()).collect();
        let person = auth.db.change(|db| people::create(db, name, &groups))?;
        let cookie = remember(&auth, &person, role)?;
        readers.insert(role.to_owned(), Reader { person, cookie });
    }
    println!("测试用登录服务：http://localhost:{port}");
    println!("  替网站 {origin} 回答 /api/auth/、/api/me 和 /api/private/");

    let contract = Contract { auth: auth.clone(), readers: readers.into() };
    // The checks' own addresses come first; everything else is the service as it always runs.
    let router = Router::new()
        .route("/api/health", get(health))
        .route("/contract/readers", get(list))
        .route("/contract/readers/{role}/{way}", post(turn))
        .with_state(Arc::new(contract))
        .fallback_service(web::router(auth));
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    let (mut term, mut int) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
    tokio::select! {
        done = axum::serve(itself, service.clone()) => done?,
        done = axum::serve(for_site, service) => done?,
        _ = term.recv() => {}
        _ = int.recv() => {}
    }
    Ok(())
}

async fn listen(port: u16, option: &str) -> Result<TcpListener> {
    let taken = || format!("端口 {port} 已被占用：先停掉占用它的程序，或者换一个 {option}");
    web::listen(port).await.ok().with_context(taken)
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "version": "contract", "features": ["auth", "private"] }))
}

/// A device that remembers `person`, as a link or a passkey would leave it.
fn remember(auth: &Service, person: &Person, role: &str) -> Result<String> {
    let id = format!("contract-{role}-{}", secrets::random(9));
    let secret = secrets::random(32);
    let passkey_at = person.is_admin().then(now);
    auth.db.with(|db| {
        db.execute(
            "INSERT INTO devices (id, person_id, secret_hash, method, label, created_at, seen_at,
               proven_at, expires_at, passkey_at)
             VALUES (?1, ?2, ?3, ?4, 'Contract tests', ?5, ?5, ?5, ?6, ?7)",
            params![
                id,
                person.id,
                secrets::hash(&secret),
                if passkey_at.is_some() { "passkey" } else { "invite" },
                now(),
                now() + DAY,
                passkey_at
            ],
        )?;
        Ok(())
    })?;
    Ok(format!("device={id}.{secret}"))
}

async fn list(State(contract): State<Arc<Contract>>) -> Json<Value> {
    let config = &contract.auth.config;
    let site = &config.sites[0];
    let readers = contract.readers.lock().unwrap();
    let readers = readers.iter().map(|(role, Reader { person, cookie })| {
        let (id, name, groups) = (&person.id, &person.name, &person.groups);
        (role.clone(), json!({ "id": id, "name": name, "groups": groups, "cookie": cookie }))
    });
    Json(json!({
        "issuer": config.issuer,
        "clientId": site.host(),
        "site": site.origin,
        "readers": readers.collect::<Map<_, _>>(),
    }))
}

async fn turn(
    State(contract): State<Arc<Contract>>,
    Path((role, way)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let nothing = || (StatusCode::NOT_FOUND, "no such reader".to_owned());
    let mut readers = contract.readers.lock().unwrap();
    let reader = readers.get_mut(&role).ok_or_else(nothing)?;
    let off = match way.as_str() {
        "off" => true,
        "on" => false,
        _ => return Err(nothing()),
    };
    let auth = &contract.auth;
    let mut done = || -> Result<()> {
        let endings = auth.db.change(|db| {
            people::set_disabled(db, &reader.person.id, off)?;
            if off { devices::end_all(db, &reader.person.id, None) } else { Ok(Vec::new()) }
        })?;
        auth.tell(endings);
        if !off {
            reader.cookie = remember(auth, &reader.person, &role)?;
        }
        Ok(())
    };
    done().map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, format!("{error:#}")))?;
    Ok(Json(json!({ "cookie": reader.cookie })))
}
