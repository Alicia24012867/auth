//! What happened: sign-ins and changes, for the activity lists. A year of it is kept.

use anyhow::Result;
use rusqlite::{Connection, Row, params};

use crate::{db::now, web::visitor::Visitor};

#[derive(Debug)]
pub struct Event {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub person_id: Option<String>,
    pub person: Option<String>,
    pub actor: Option<String>,
    pub detail: Option<String>,
    pub ip: Option<String>,
    pub device: Option<String>,
}

/// Something to note down. `person` is whom it happened to, `actor` the administrator who did it.
#[derive(Default)]
pub struct Note<'a> {
    pub person: Option<&'a str>,
    pub actor: Option<&'a str>,
    pub detail: Option<&'a str>,
    pub visitor: Option<&'a Visitor>,
}

pub fn log(db: &Connection, kind: &str, note: &Note) -> Result<()> {
    db.execute(
        "INSERT INTO events (at, kind, person_id, actor_id, detail, ip, device)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
        params![
            now(),
            kind,
            note.person,
            note.actor,
            note.detail,
            note.visitor.and_then(|visitor| visitor.ip).map(|ip| ip.to_string()),
            note.visitor.map(|visitor| &visitor.label),
        ],
    )?;
    Ok(())
}

const EVENTS: &str = "SELECT e.id, e.at, e.kind, e.person_id, p.name, a.name, e.detail, e.ip,
    e.device FROM events e LEFT JOIN people p ON p.id = e.person_id
    LEFT JOIN people a ON a.id = e.actor_id";

fn event(row: &Row) -> rusqlite::Result<Event> {
    Ok(Event {
        id: row.get(0)?,
        at: row.get(1)?,
        kind: row.get(2)?,
        person_id: row.get(3)?,
        person: row.get(4)?,
        actor: row.get(5)?,
        detail: row.get(6)?,
        ip: row.get(7)?,
        device: row.get(8)?,
    })
}

/// The newest events before `before`: everyone's, or one person's.
pub fn list(
    db: &Connection,
    person_id: Option<&str>,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<Event>> {
    let mut events = db.prepare(&format!(
        "{EVENTS} WHERE (?1 IS NULL OR e.person_id = ?1) AND (?2 IS NULL OR e.id < ?2)
         ORDER BY e.id DESC LIMIT ?3"
    ))?;
    Ok(events.query_map(params![person_id, before, limit], event)?.collect::<Result<_, _>>()?)
}

/// The newest events of one kind.
pub fn of_kind(db: &Connection, kind: &str, limit: i64) -> Result<Vec<Event>> {
    let sql = format!("{EVENTS} WHERE e.kind = ? ORDER BY e.id DESC LIMIT ?");
    Ok(db.prepare(&sql)?.query_map(params![kind, limit], event)?.collect::<Result<_, _>>()?)
}
