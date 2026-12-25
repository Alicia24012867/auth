//! People and the groups they belong to.

use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};

use crate::db::now;

#[derive(Clone, Debug)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub disabled_at: Option<i64>,
    pub created_at: i64,
    pub password_at: Option<i64>,
    pub groups: Vec<String>,
    pub passkeys: i64,
    /// When one of their devices was last here.
    pub seen_at: Option<i64>,
}

#[derive(Debug)]
pub struct Group {
    pub name: String,
    pub label: String,
    pub members: i64,
}

const PEOPLE: &str = "SELECT p.id, p.name, p.email, p.disabled_at, p.created_at, p.password_at,
    (SELECT group_concat(group_name, ' ') FROM memberships WHERE person_id = p.id),
    (SELECT count(*) FROM passkeys WHERE person_id = p.id),
    (SELECT max(seen_at) FROM devices WHERE person_id = p.id)
  FROM people p";

fn person(row: &Row) -> rusqlite::Result<Person> {
    let groups: Option<String> = row.get(6)?;
    let mut groups: Vec<_> =
        groups.unwrap_or_default().split_whitespace().map(str::to_owned).collect();
    groups.sort();
    Ok(Person {
        id: row.get(0)?,
        name: row.get(1)?,
        email: row.get(2)?,
        disabled_at: row.get(3)?,
        created_at: row.get(4)?,
        password_at: row.get(5)?,
        groups,
        passkeys: row.get(7)?,
        seen_at: row.get(8)?,
    })
}

impl Person {
    pub fn is_admin(&self) -> bool {
        self.groups.iter().any(|group| group == "admin")
    }

    /// Whether they can sign in again by themself, without a new link.
    pub fn has_key(&self) -> bool {
        self.passkeys > 0 || self.has_password()
    }

    pub fn has_password(&self) -> bool {
        self.password_at.is_some() && self.email.is_some()
    }

    /// Whether they can show, without a new link, that it is them who changes how they sign in.
    /// See `SignedIn::is_fresh`.
    pub fn can_confirm(&self) -> bool {
        self.passkeys > 0 || (self.has_password() && !self.is_admin())
    }

    /// What applications may learn about someone, by the scopes they asked for.
    pub fn claims(&self, scope: &str) -> Value {
        let mut claims = json!({ "sub": self.id });
        for scope in scope.split(' ') {
            match (scope, &self.email) {
                ("profile", _) => claims["name"] = json!(self.name),
                ("groups", _) => claims["groups"] = json!(self.groups),
                ("email", Some(email)) => {
                    claims["email"] = json!(email);
                    // Written in by the person or the admin; no mail was ever sent there.
                    claims["email_verified"] = json!(false);
                }
                _ => {}
            }
        }
        claims
    }
}

pub fn find(db: &Connection, id: &str) -> Result<Option<Person>> {
    Ok(db.query_row(&format!("{PEOPLE} WHERE p.id = ?"), [id], person).optional()?)
}

/// Someone who may sign in: known, and not turned off.
pub fn active(db: &Connection, id: &str) -> Result<Option<Person>> {
    Ok(find(db, id)?.filter(|person| person.disabled_at.is_none()))
}

pub fn by_email(db: &Connection, email: &str) -> Result<Option<Person>> {
    let sql = format!("{PEOPLE} WHERE lower(p.email) = lower(?)");
    Ok(db.query_row(&sql, [email], person).optional()?)
}

pub fn list(db: &Connection) -> Result<Vec<Person>> {
    let mut people = db.prepare(&format!("{PEOPLE} ORDER BY p.name COLLATE NOCASE"))?;
    Ok(people.query_map([], person)?.collect::<Result<_, _>>()?)
}

pub fn groups(db: &Connection) -> Result<Vec<Group>> {
    let mut groups = db.prepare(
        "SELECT g.name, g.label, count(m.person_id) FROM groups g
         LEFT JOIN memberships m ON m.group_name = g.name
         GROUP BY g.name ORDER BY g.name = 'admin' DESC, g.name",
    )?;
    let group =
        |row: &Row| Ok(Group { name: row.get(0)?, label: row.get(1)?, members: row.get(2)? });
    Ok(groups.query_map([], group)?.collect::<Result<_, _>>()?)
}

/// Names are what applications see in the groups claim, so they stay short and plain.
pub fn is_plain_name(name: &str, shortest: usize) -> bool {
    (shortest..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn create_group(db: &Connection, name: &str, label: &str) -> Result<()> {
    let sql = "INSERT INTO groups (name, label, created_at) VALUES (?, ?, ?)";
    db.execute(sql, params![name, label, now()])?;
    Ok(())
}

pub fn delete_group(db: &Connection, name: &str) -> Result<()> {
    ensure!(name != "admin", "The admin group stays");
    db.execute("DELETE FROM groups WHERE name = ?", [name])?;
    Ok(())
}

fn set_groups(db: &Connection, id: &str, groups: &[String]) -> Result<()> {
    db.execute("DELETE FROM memberships WHERE person_id = ?", [id])?;
    for group in groups {
        let sql = "INSERT OR IGNORE INTO memberships (person_id, group_name) VALUES (?, ?)";
        db.execute(sql, [id, group])?;
    }
    Ok(())
}

pub fn create(db: &Connection, name: &str, groups: &[String]) -> Result<Person> {
    let id = uuid::Builder::from_random_bytes(random_id()).into_uuid().to_string();
    let sql = "INSERT INTO people (id, name, created_at) VALUES (?, ?, ?)";
    db.execute(sql, params![id, name, now()])?;
    set_groups(db, &id, groups)?;
    Ok(find(db, &id)?.expect("the person just made"))
}

fn random_id() -> [u8; 16] {
    let mut id = [0; 16];
    getrandom::fill(&mut id).expect("the system gives random bytes");
    id
}

pub fn update(
    db: &Connection,
    id: &str,
    name: &str,
    email: Option<&str>,
    groups: &[String],
) -> Result<()> {
    db.execute("UPDATE people SET name = ?, email = ? WHERE id = ?", params![name, email, id])?;
    if email.is_none() {
        remove_password(db, id)?;
    }
    set_groups(db, id, groups)
}

/// The email and the password belong together: neither signs anyone in alone.
pub fn set_password(db: &Connection, id: &str, email: &str, hash: &str) -> Result<()> {
    let sql = "UPDATE people SET email = ?, password_hash = ?, password_at = ? WHERE id = ?";
    db.execute(sql, params![email, hash, now(), id])?;
    Ok(())
}

pub fn remove_password(db: &Connection, id: &str) -> Result<()> {
    let sql = "UPDATE people SET password_hash = NULL, password_at = NULL WHERE id = ?";
    db.execute(sql, [id])?;
    Ok(())
}

pub fn password_hash(db: &Connection, id: &str) -> Result<Option<String>> {
    let sql = "SELECT password_hash FROM people WHERE id = ?";
    Ok(db.query_row(sql, [id], |row| row.get(0)).optional()?.flatten())
}

pub fn set_disabled(db: &Connection, id: &str, disabled: bool) -> Result<()> {
    let sql = "UPDATE people SET disabled_at = ? WHERE id = ?";
    db.execute(sql, params![disabled.then(now), id])?;
    Ok(())
}

pub fn delete(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM people WHERE id = ?", [id])?;
    Ok(())
}

/// An address as far as it can be told without writing to it: something, an @, and a domain.
pub fn is_email(text: &str) -> bool {
    let parts = text.split_once('@');
    text.len() <= 120
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
        && parts.is_some_and(|(name, domain)| {
            !name.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        })
}
