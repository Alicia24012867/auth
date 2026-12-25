//! Browsers that people signed in on. Each one is the session of its person: applications sign them
//! in without asking, as long as the device and the person last.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{
    Service,
    db::{self, HOUR, MINUTE, YEAR, now},
    oidc::logout::{self, Ending},
    people::{self, Person},
    secrets,
    web::visitor::Visitor,
};

/// How someone showed who they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    Passkey,
    Password,
    /// A one-time link from the administrator.
    Link,
    /// Nothing but where they came from: one of the addresses that Caddy trusts.
    Network,
}

impl Proof {
    /// Also what applications are told, in the `amr` claim.
    pub fn name(self) -> &'static str {
        match self {
            Proof::Passkey => "passkey",
            Proof::Password => "password",
            Proof::Link => "link",
            Proof::Network => "network",
        }
    }

    fn named(name: &str) -> Proof {
        match name {
            // The first version's link for making a passkey ended with one.
            "passkey" | "setup" => Proof::Passkey,
            "password" => Proof::Password,
            "network" => Proof::Network,
            _ => Proof::Link,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub person_id: String,
    pub label: String,
    pub ip: Option<String>,
    pub proof: Proof,
    pub created_at: i64,
    pub seen_at: i64,
    pub expires_at: i64,
    /// When a passkey last signed in here; the admin pages ask for one every 12 hours.
    pub passkey_at: Option<i64>,
    /// When they last showed who they are here, in any way but by the network.
    pub proven_at: i64,
}

impl Device {
    /// Whether the admin pages open here.
    pub fn has_fresh_passkey(&self) -> bool {
        self.had_passkey_within(12 * HOUR)
    }

    fn had_passkey_within(&self, seconds: i64) -> bool {
        self.passkey_at.is_some_and(|at| now() - at < seconds)
    }
}

#[derive(Clone, Debug)]
pub struct SignedIn {
    pub device: Device,
    pub person: Person,
}

impl SignedIn {
    /// Changing how someone signs in needs them to have shown who they are a moment ago, so that
    /// a device left open isn't enough to take an account over. An administrator shows a passkey:
    /// whoever knew no more than their password could add one of their own, and open the admin
    /// pages with it.
    pub fn is_fresh(&self) -> bool {
        const FRESH: i64 = 15 * MINUTE;
        if self.person.is_admin() {
            return self.device.had_passkey_within(FRESH);
        }
        self.device.proof != Proof::Network && now() - self.device.proven_at < FRESH
    }
}

const DEVICES: &str = "SELECT id, person_id, label, ip, method, created_at, seen_at, expires_at,
    passkey_at, coalesce(proven_at, passkey_at, created_at), secret_hash FROM devices";

fn device(row: &Row) -> rusqlite::Result<Device> {
    Ok(Device {
        id: row.get(0)?,
        person_id: row.get(1)?,
        label: row.get(2)?,
        ip: row.get(3)?,
        proof: Proof::named(&row.get::<_, String>(4)?),
        created_at: row.get(5)?,
        seen_at: row.get(6)?,
        expires_at: row.get(7)?,
        passkey_at: row.get(8)?,
        proven_at: row.get(9)?,
    })
}

/// The device this browser's cookie names, if the cookie is genuine and current.
fn of_cookie(db: &Connection, visitor: &Visitor) -> Result<Option<Device>> {
    let Some((id, secret)) = visitor.device.as_deref().and_then(|cookie| cookie.split_once('.'))
    else {
        return Ok(None);
    };
    let sql = format!("{DEVICES} WHERE id = ? AND expires_at > ?");
    let found = db
        .query_row(&sql, params![id, now()], |row| Ok((device(row)?, row.get::<_, Vec<u8>>(10)?)))
        .optional()?;
    Ok(found.filter(|(_, hash)| secrets::same(hash, secrets::hash(secret))).map(|(found, _)| found))
}

/// Who this browser is signed in as, if anyone.
pub fn current(db: &Connection, visitor: &Visitor) -> Result<Option<SignedIn>> {
    match of_cookie(db, visitor)? {
        Some(device) => still(db, visitor, device),
        None => Ok(None),
    }
}

/// Who is signed in on a device that this visitor turned out to have, if they still may be.
pub fn still(db: &Connection, visitor: &Visitor, mut device: Device) -> Result<Option<SignedIn>> {
    // Whoever came in by the network alone is out as soon as they leave it.
    if device.proof == Proof::Network
        && (visitor.network.is_none() || network_person(db)?.as_ref() != Some(&device.person_id))
    {
        return Ok(None);
    }
    let Some(mut person) = people::active(db, &device.person_id)? else { return Ok(None) };
    let ip = visitor.ip.map(|ip| ip.to_string());
    if now() - device.seen_at > 5 * MINUTE || device.ip != ip {
        device.seen_at = now();
        device.ip = ip;
        person.seen_at = Some(device.seen_at);
        let sql = "UPDATE devices SET seen_at = ?, ip = ? WHERE id = ?";
        db.execute(sql, params![device.seen_at, device.ip, device.id])?;
    }
    Ok(Some(SignedIn { device, person }))
}

/// The setting for whom the trusted networks sign in.
const NETWORK_PERSON: &str = "network_person";

/// The id of the person whom the trusted networks sign in, if that is on.
pub fn network_person(db: &Connection) -> Result<Option<String>> {
    db::setting(db, NETWORK_PERSON)
}

/// Chooses whom the trusted networks sign in, or no one. Whoever came in as the person before is
/// out.
pub fn set_network_person(db: &Connection, person_id: Option<&str>) -> Result<Vec<Ending>> {
    let before = network_person(db)?.filter(|before| Some(before.as_str()) != person_id);
    db::set_setting(db, NETWORK_PERSON, person_id)?;
    before.map_or_else(|| Ok(Vec::new()), |before| end_by_network(db, &before))
}

/// A cookie to hand to a browser: `value` until `max_age` runs out, or until the browser closes.
pub struct Keep {
    pub value: String,
    pub max_age: Option<i64>,
}

impl Keep {
    /// What is meant for this visit alone is forgotten as soon as the browser closes.
    pub fn lasting(value: String, seconds: i64) -> Keep {
        Keep { value, max_age: (seconds > 12 * HOUR).then_some(seconds) }
    }
}

/// Signs this browser in as `person`, in place of whoever was signed in here. With `keep`, it stays
/// signed in for a year; without, for 12 hours or, if it is the same person again, for as long as
/// it would have been anyway.
pub fn sign_in(
    auth: &Service,
    visitor: &Visitor,
    person: &Person,
    proof: Proof,
    keep: bool,
) -> Result<Keep> {
    let time = now();
    let secret = secrets::random(32);
    let hash = secrets::hash(&secret);
    let passkey_at = (proof == Proof::Passkey).then_some(time);
    let mut expires_at = time + if keep { YEAR } else { 12 * HOUR };
    let (id, endings) = auth.db.change(|db| {
        let mut endings = Vec::new();
        let ip = visitor.ip.map(|ip| ip.to_string());
        if let Some(previous) = of_cookie(db, visitor)? {
            if previous.person_id == person.id {
                // The device goes on, with a new secret.
                if previous.proof != Proof::Network {
                    expires_at = expires_at.max(previous.expires_at);
                }
                db.execute(
                    "UPDATE devices SET secret_hash = ?, method = ?, seen_at = ?5, proven_at = ?5,
                       expires_at = ?3, passkey_at = coalesce(?4, passkey_at), ip = ?6, label = ?7
                     WHERE id = ?8",
                    params![
                        hash,
                        proof.name(),
                        expires_at,
                        passkey_at,
                        time,
                        ip,
                        visitor.label,
                        previous.id
                    ],
                )?;
                return Ok((previous.id, endings));
            }
            endings = end(db, &previous.id)?;
        }
        let id = secrets::random(12);
        db.execute(
            "INSERT INTO devices (id, person_id, secret_hash, method, label, ip, created_at,
               seen_at, proven_at, expires_at, passkey_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7, ?8, ?9)",
            params![
                id,
                person.id,
                hash,
                proof.name(),
                visitor.label,
                ip,
                time,
                expires_at,
                passkey_at
            ],
        )?;
        Ok((id, endings))
    })?;
    auth.tell(endings);
    Ok(Keep::lasting(format!("{id}.{secret}"), expires_at - time))
}

/// Forgets a device, and with it all that applications hold because of it. They hear of it once the
/// caller passes what this returns to `Service::tell`.
pub fn end(db: &Connection, id: &str) -> Result<Vec<Ending>> {
    let endings = logout::endings(db, logout::Of::Device(id))?;
    db.execute("DELETE FROM devices WHERE id = ?", [id])?;
    Ok(endings)
}

/// Forgets every device of a person, but `except` that one.
pub fn end_all(db: &Connection, person_id: &str, except: Option<&str>) -> Result<Vec<Ending>> {
    let mut endings = Vec::new();
    for device in of(db, person_id)? {
        if Some(device.id.as_str()) != except {
            endings.extend(end(db, &device.id)?);
        }
    }
    Ok(endings)
}

/// Forgets the devices that came in as this person by the network alone.
fn end_by_network(db: &Connection, person_id: &str) -> Result<Vec<Ending>> {
    let mut endings = Vec::new();
    for device in of(db, person_id)? {
        if device.proof == Proof::Network {
            endings.extend(end(db, &device.id)?);
        }
    }
    Ok(endings)
}

pub fn of(db: &Connection, person_id: &str) -> Result<Vec<Device>> {
    let sql = format!("{DEVICES} WHERE person_id = ? AND expires_at > ? ORDER BY seen_at DESC");
    Ok(db.prepare(&sql)?.query_map(params![person_id, now()], device)?.collect::<Result<_, _>>()?)
}

pub fn find(db: &Connection, id: &str) -> Result<Option<Device>> {
    Ok(db.query_row(&format!("{DEVICES} WHERE id = ?"), [id], device).optional()?)
}

/// A short name for a browser, such as “WeChat on iPhone”, from what it says about itself.
pub fn label(agent: &str) -> String {
    let first = |names: &[(&str, &str)]| {
        names.iter().find(|(part, _)| agent.contains(part)).map(|(_, name)| (*name).to_owned())
    };
    let browser = first(&[
        ("MicroMessenger", "WeChat"),
        ("QQ/", "QQ"),
        ("EdgA/", "Edge"),
        ("EdgiOS/", "Edge"),
        ("Edg/", "Edge"),
        ("OPR/", "Opera"),
        ("Firefox/", "Firefox"),
        ("FxiOS", "Firefox"),
        ("CriOS", "Chrome"),
        ("Chrome/", "Chrome"),
        ("Safari/", "Safari"),
    ]);
    let system = first(&[
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Macintosh", "Mac"),
        ("Windows", "Windows"),
        ("CrOS", "ChromeOS"),
        ("Linux", "Linux"),
    ]);
    let browser = browser.unwrap_or_else(|| "A browser".into());
    system.map_or(browser.clone(), |system| format!("{browser} on {system}"))
}
