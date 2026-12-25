//! The sign-in service of every app under nymphilia.com.
//!
//! - web/: the pages, and what keeps them safe. pages/ is what they look like.
//! - oidc/: OpenID Connect, by which applications sign people in here.
//! - sites/: the websites without a server of their own, which this service answers for.
//! - people, devices, links, passkeys, passwords, apps, events: what the service knows, each with
//!   its part of the database.

pub mod apps;
pub mod config;
pub mod db;
pub mod devices;
pub mod events;
pub mod limits;
pub mod links;
pub mod oidc;
pub mod pages;
pub mod passkeys;
pub mod passwords;
pub mod people;
pub mod secrets;
pub mod sites;
pub mod web;
pub mod when;

use std::sync::{Arc, Weak};

use anyhow::Result;

use crate::{
    config::Config,
    db::Db,
    limits::Tries,
    oidc::{
        keys::Keys,
        logout::{self, Ending, Messenger},
    },
    passkeys::Passkeys,
    passwords::Passwords,
};

/// Everything a request may need.
pub struct Service {
    pub config: Config,
    pub db: Db,
    pub keys: Keys,
    pub passkeys: Passkeys,
    pub passwords: Passwords,
    pub tries: Tries,
    messenger: Messenger,
    itself: Weak<Service>,
}

pub type Auth = Arc<Service>;

impl Service {
    pub fn new(config: Config) -> Result<Auth> {
        let db = Db::open(&config.data)?;
        db.change(|db| sites::register(db, &config.sites))?;
        let keys = Keys::load(&config.data)?;
        let passkeys = Passkeys::new(&config)?;
        let passwords = Passwords::new()?;
        let messenger = Messenger::new(&config)?;
        Ok(Arc::new_cyclic(|itself| Service {
            config,
            db,
            keys,
            passkeys,
            passwords,
            tries: Tries::default(),
            messenger,
            itself: itself.clone(),
        }))
    }

    /// Lets the applications know that these sessions of theirs are over.
    pub fn tell(&self, endings: Vec<Ending>) {
        if let Some(auth) = self.itself.upgrade() {
            logout::tell(auth, endings);
        }
    }
}
