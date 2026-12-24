//! One-time links, each for one person: whoever opens one chooses how they will sign in from then
//! on. Only a hash of each link's token is kept, so the database can't give one away.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{db::now, secrets};

#[derive(Clone, Debug)]
pub struct Link {
    pub id: String,
    pub person_id: String,
    pub person_name: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub used_at: Option<i64>,
}

const LINKS: &str = "SELECT l.id, l.person_id, p.name, l.created_at, l.expires_at, l.used_at
  FROM links l JOIN people p ON p.id = l.person_id";

fn link(row: &Row) -> rusqlite::Result<Link> {
    Ok(Link {
        id: row.get(0)?,
        person_id: row.get(1)?,
        person_name: row.get(2)?,
        created_at: row.get(3)?,
        expires_at: row.get(4)?,
        used_at: row.get(5)?,
    })
}

/// A new link's path; the token in it appears only here, to be shown once.
pub fn create(db: &Connection, person_id: &str, seconds: i64) -> Result<(String, i64)> {
    let token = secrets::random(32);
    let time = now();
    db.execute(
        "INSERT INTO links (id, token_hash, kind, person_id, created_at, expires_at)
         VALUES (?, ?, 'join', ?, ?, ?)",
        params![secrets::random(9), secrets::hash(&token), person_id, time, time + seconds],
    )?;
    Ok((format!("/join/{token}"), time + seconds))
}

/// The link a token belongs to, if it can still be used.
pub fn open(db: &Connection, token: &str) -> Result<Option<Link>> {
    let sql = format!("{LINKS} WHERE l.token_hash = ? AND l.used_at IS NULL AND l.expires_at > ?");
    Ok(db.query_row(&sql, params![secrets::hash(token), now()], link).optional()?)
}

/// Marks a link used. Of two requests racing with one link, only one wins.
pub fn spend(db: &Connection, id: &str) -> Result<bool> {
    let sql = "UPDATE links SET used_at = ?1 WHERE id = ?2 AND used_at IS NULL AND expires_at > ?1";
    Ok(db.execute(sql, params![now(), id])? == 1)
}

/// Links not yet used: everyone's, or one person's.
pub fn waiting(db: &Connection, person_id: Option<&str>) -> Result<Vec<Link>> {
    let sql = format!(
        "{LINKS} WHERE l.used_at IS NULL AND l.expires_at > ?1 AND (?2 IS NULL OR p.id = ?2)
         ORDER BY l.expires_at"
    );
    Ok(db.prepare(&sql)?.query_map(params![now(), person_id], link)?.collect::<Result<_, _>>()?)
}

/// Withdraws a link, and says whose it was.
pub fn delete(db: &Connection, id: &str) -> Result<Option<String>> {
    let sql = "DELETE FROM links WHERE id = ? RETURNING person_id";
    Ok(db.query_row(sql, [id], |row| row.get(0)).optional()?)
}

pub fn delete_of(db: &Connection, person_id: &str) -> Result<()> {
    db.execute("DELETE FROM links WHERE person_id = ? AND used_at IS NULL", [person_id])?;
    Ok(())
}
