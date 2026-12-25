//! The database of the first version, which was written in TypeScript, goes on as it is.

use std::fs;

use auth::{
    db::{DAY, now},
    secrets::{hash, random},
};
use rusqlite::{Connection, params};

use crate::site::{Key, Kind, Site, folder};

const ALICIA: &str = "6f2b1a94-3c5d-4e8f-9a0b-1c2d3e4f5a6b";
const MEI: &str = "0b9c8d7e-6f5a-4b3c-8d2e-1f0a9b8c7d6e";

#[tokio::test]
async fn everyone_comes_in_as_before() {
    let folder = folder();
    fs::create_dir_all(&folder).unwrap();
    let old = Connection::open(folder.join("auth.db")).unwrap();
    old.pragma_update(None, "journal_mode", "WAL").unwrap();
    old.execute_batch(include_str!("../../migrations/1-first.sql")).unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    let time = now() - DAY;
    // Where a device could make one, it was of the kind that withstands quantum computers.
    let key = Key::of(Kind::MlDsa44, ALICIA);
    let (secret, token) = (random(32), random(32));
    let app = r#"{"name":"The blog","redirectUris":["https://blog.example.com/callback"],
        "postLogoutRedirectUris":["https://blog.example.com/"],"refreshTokens":true,
        "native":false,"confidential":true}"#;
    let people = "INSERT INTO people (id, name, email, created_at) VALUES (?, ?, ?, ?)";
    old.execute(people, params![ALICIA, "Alicia", None::<String>, time]).unwrap();
    old.execute(people, params![MEI, "Mei", "mei@example.com", time]).unwrap();
    old.execute("INSERT INTO memberships VALUES (?, 'admin')", [ALICIA]).unwrap();
    old.execute(
        "INSERT INTO passkeys (id, person_id, public_key, counter, transports, label, backed_up,
           created_at) VALUES (?, ?, ?, 0, '[\"internal\",\"hybrid\"]', 'Safari on Mac', 1, ?)",
        params![key.id(), ALICIA, key.public(), time],
    )
    .unwrap();
    old.execute(
        "INSERT INTO devices (id, person_id, secret_hash, method, label, created_at, seen_at,
           expires_at, passkey_at) VALUES ('old-device', ?1, ?2, 'setup', 'Safari on Mac', ?3, ?3,
           ?3 + 31536000, ?3)",
        params![ALICIA, hash(&secret), time],
    )
    .unwrap();
    old.execute(
        "INSERT INTO links (id, token_hash, kind, person_id, created_at, expires_at)
         VALUES ('old-link', ?, 'invite', ?, ?, ?)",
        params![hash(&token), MEI, time, time + 7 * DAY],
    )
    .unwrap();
    old.execute("INSERT INTO apps VALUES ('blog', 'kept as it is', ?, 1, 1)", [app]).unwrap();
    old.execute(
        "INSERT INTO events (at, kind, person_id) VALUES (?, 'setup', ?)",
        params![time, ALICIA],
    )
    .unwrap();
    drop(old);

    let site = Site::on("https://auth.example.com", folder.clone()).await;
    // A device from before is still signed in.
    let browser = site.browser();
    let cookie = format!("old-device.{secret}");
    browser.cookies.borrow_mut().insert("__Host-device".into(), cookie);
    assert_eq!(browser.is().await.as_deref(), Some("Alicia"));
    browser
        .open("/account")
        .await
        .says(200, "by passkey")
        .says(200, "Created a passkey with a link");
    browser.open("/admin").await.goes_to("/login?next=%2Fadmin");
    // So is a passkey, more than once.
    browser.keys.borrow_mut().push(key);
    browser.use_passkey("/admin").await.goes_to("/admin");
    browser.submit("/logout", &[]).await;
    browser.use_passkey("/admin").await.goes_to("/admin");
    browser.open("/admin").await.says(200, "Mei</a>");
    browser.open("/admin/apps").await.says(200, "The blog</a>");
    // Links and applications go on as well.
    let mei = site.browser();
    let link = format!("/invite/{token}");
    let place = mei.open(&link).await.next();
    mei.send(&format!("{place}/device"), &[]).await.goes_to("/welcome");
    assert_eq!(mei.is().await.as_deref(), Some("Mei"));
    let known = site.auth.db.with(|db| auth::apps::has_secret(db, "blog", "kept as it is"));
    assert!(known.unwrap());

    // The version before refuses a database from its future. This one still passes for its own.
    assert_eq!(site.ask::<i64>("PRAGMA user_version"), 1);
    assert_eq!(site.ask::<i64>("SELECT max(step) FROM steps"), 2);
    // Opened again, there is nothing left to do.
    auth::db::Db::open(&folder).unwrap();
}
