//! The database: one SQLite file, which the server and the command line share.

use std::{
    path::Path,
    sync::{Mutex, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub const MINUTE: i64 = 60;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;
pub const YEAR: i64 = 365 * DAY;

/// Times are whole seconds since 1970, as in tokens.
pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_secs().cast_signed()
}

/// Each step brings an older database up to date. Steps are only ever added, never changed, and
/// only ever add: the version before must still run with the database, or there is no way back to
/// it. The first is the database of the service's first version, which was written in TypeScript;
/// that one refuses a database whose `user_version` isn't 1, so the steps since are counted in a
/// table of their own.
const STEPS: [&str; 2] = [
    include_str!("../migrations/1-first.sql"),
    include_str!("../migrations/2-passwords-and-tokens.sql"),
];

/// SQLite answers in microseconds, so requests ask it right where they are, one at a time.
pub struct Db(Mutex<Connection>);

impl Db {
    pub fn open(folder: &Path) -> Result<Db> {
        std::fs::create_dir_all(folder).with_context(|| format!("can't make {folder:?}"))?;
        let mut connection = Connection::open(folder.join("auth.db"))?;
        // The server and the command line each wait briefly for the other's writes.
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&mut connection)?;
        Ok(Db(Mutex::new(connection)))
    }

    /// Reads, or makes one change.
    pub fn with<T>(&self, work: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        work(&self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Makes several changes as one: all of them happen, or none.
    pub fn change<T>(&self, work: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        self.attempt(work)
    }

    /// The same, for work that may end with an error of its own kind.
    pub fn attempt<T, E: From<rusqlite::Error>>(
        &self,
        work: impl FnOnce(&Transaction) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut connection = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let change = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let done = work(&change)?;
        change.commit()?;
        Ok(done)
    }
}

fn migrate(connection: &mut Connection) -> Result<()> {
    let change = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let first: i64 = change.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if first == 0 {
        change.execute_batch(STEPS[0])?;
        change.pragma_update(None, "user_version", 1)?;
    }
    change
        .execute_batch("CREATE TABLE IF NOT EXISTS steps (step INTEGER PRIMARY KEY, at INTEGER)")?;
    let last = "SELECT coalesce(max(step), 1) FROM steps";
    let last: i64 = change.query_row(last, [], |row| row.get(0))?;
    for (step, sql) in (1..).zip(STEPS).filter(|(step, _)| *step > last) {
        change.execute_batch(sql)?;
        change.execute("INSERT INTO steps (step, at) VALUES (?, ?)", params![step, now()])?;
    }
    change.commit()?;
    Ok(())
}

/// Deletes what has run out: links, devices with all that hangs on them, tokens and old events.
pub fn sweep(db: &Connection) -> Result<()> {
    let time = now();
    db.execute("DELETE FROM codes WHERE expires_at <= ?", [time])?;
    db.execute("DELETE FROM tokens WHERE expires_at <= ?", [time])?;
    db.execute("DELETE FROM devices WHERE expires_at <= ?", [time])?;
    // Used and expired links stay a month, so the admin pages can show what became of them.
    db.execute("DELETE FROM links WHERE expires_at <= ?", [time - 30 * DAY])?;
    db.execute("DELETE FROM events WHERE at <= ?", [time - YEAR])?;
    Ok(())
}

/// A setting that the admin pages change, by its name.
pub fn setting(db: &Connection, name: &str) -> Result<Option<String>> {
    let sql = "SELECT value FROM settings WHERE name = ?";
    Ok(db.query_row(sql, [name], |row| row.get(0)).optional()?)
}

pub fn set_setting(db: &Connection, name: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => db.execute(
            "INSERT INTO settings (name, value) VALUES (?1, ?2)
             ON CONFLICT (name) DO UPDATE SET value = ?2",
            params![name, value],
        )?,
        None => db.execute("DELETE FROM settings WHERE name = ?", [name])?,
    };
    Ok(())
}
