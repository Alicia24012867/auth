//! The applications that sign people in here, such as the blog. The admin pages register them.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::{db::now, people::is_plain_name, secrets};

#[derive(Clone, Debug, Default)]
pub struct App {
    pub id: String,
    pub settings: Settings,
}

/// Kept as JSON, under the names the first version gave them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    /// Where the application hears that someone signed out or was turned off.
    pub backchannel_logout_uri: Option<String>,
    pub refresh_tokens: bool,
    /// Runs on someone's own computer, such as a backend in development on localhost.
    pub native: bool,
    /// Keeps a secret, as a server does; a page in a browser can't.
    pub confidential: bool,
    /// A website that this service answers for (sites/), so it isn't set up on the admin pages.
    #[serde(default)]
    pub site: bool,
}

fn app(row: &Row) -> rusqlite::Result<App> {
    let settings: String = row.get(1)?;
    let settings = serde_json::from_str(&settings).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, error.into())
    })?;
    Ok(App { id: row.get(0)?, settings })
}

pub fn list(db: &Connection) -> Result<Vec<App>> {
    let mut apps = db.prepare("SELECT id, metadata FROM apps ORDER BY id")?;
    Ok(apps.query_map([], app)?.collect::<Result<_, _>>()?)
}

pub fn find(db: &Connection, id: &str) -> Result<Option<App>> {
    let sql = "SELECT id, metadata FROM apps WHERE id = ?";
    Ok(db.query_row(sql, [id], app).optional()?)
}

pub fn has_secret(db: &Connection, id: &str, secret: &str) -> Result<bool> {
    let sql = "SELECT secret_hash, secret FROM apps WHERE id = ?";
    let kept: Option<(Option<Vec<u8>>, Option<String>)> =
        db.query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
    let sent = secrets::hash(secret);
    Ok(match kept {
        Some((Some(hash), _)) => secrets::same(hash, sent),
        // The first version kept secrets as they are.
        Some((None, Some(old))) => secrets::same(secrets::hash(&old), sent),
        _ => false,
    })
}

/// Saves an application, new or changed. One that keeps a secret gets one if it has none or if
/// `renew` asks for it; that is returned, and shown only once.
pub fn save(db: &Connection, app: &App, renew: bool) -> Result<Option<String>> {
    let sql = "SELECT secret_hash IS NOT NULL OR secret IS NOT NULL FROM apps WHERE id = ?";
    let has: bool = db.query_row(sql, [&app.id], |row| row.get(0)).optional()?.unwrap_or(false);
    let confidential = app.settings.confidential;
    let fresh = (confidential && (renew || !has)).then(|| secrets::random(32));
    let settings = serde_json::to_string(&app.settings)?;
    db.execute(
        "INSERT INTO apps (id, metadata, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT (id) DO UPDATE SET metadata = ?2, updated_at = ?3",
        params![app.id, settings, now()],
    )?;
    if !confidential || fresh.is_some() {
        let sql = "UPDATE apps SET secret = NULL, secret_hash = ? WHERE id = ?";
        db.execute(sql, params![fresh.as_deref().map(secrets::hash), app.id])?;
    }
    Ok(fresh)
}

pub fn delete(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM apps WHERE id = ?", [id])?;
    Ok(())
}

fn is_this_computer(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

impl App {
    /// What is wrong with the settings, in words for the administrator.
    pub fn trouble(&self) -> Option<String> {
        let Settings { name, redirect_uris, post_logout_redirect_uris, native, .. } =
            &self.settings;
        if !is_plain_name(&self.id, 2) {
            return Some("An app id is 2 to 32 of a-z, 0-9 and -, starting with a letter.".into());
        }
        if name.is_empty() || name.chars().count() > 60 {
            return Some("An app needs a name of at most 60 characters.".into());
        }
        if redirect_uris.is_empty() {
            return Some("An app needs at least one redirect address.".into());
        }
        for uri in redirect_uris.iter().chain(post_logout_redirect_uris) {
            let fits = Url::parse(uri).is_ok_and(|url| {
                url.fragment().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && match url.scheme() {
                        "https" => true,
                        "http" => *native && is_this_computer(&url),
                        // A program's own scheme, named after its domain backwards (RFC 8252).
                        scheme => *native && scheme.contains('.'),
                    }
            });
            if !fits {
                return Some(format!(
                    "{uri} won’t do. Use https:// and no #, or, for an app on someone’s own \
                     computer, http://localhost."
                ));
            }
        }
        let backchannel = self.settings.backchannel_logout_uri.as_ref()?;
        let fits = Url::parse(backchannel).is_ok_and(|url| {
            let scheme = url.scheme() == "https" || (*native && is_this_computer(&url));
            scheme && url.fragment().is_none()
        });
        (!fits).then(|| format!("{backchannel} won’t do as the address for sign-outs."))
    }

    /// Whether sign-ins may lead to `uri`: to exactly what was registered. On someone's own
    /// computer the port may be any, since it is free anew each time (RFC 8252).
    pub fn may_redirect_to(&self, uri: &str) -> bool {
        self.fits(&self.settings.redirect_uris, uri)
    }

    pub fn may_go_after_logout(&self, uri: &str) -> bool {
        self.fits(&self.settings.post_logout_redirect_uris, uri)
    }

    fn fits(&self, registered: &[String], uri: &str) -> bool {
        if registered.iter().any(|known| known == uri) {
            return true;
        }
        let Some(mut sent) = Url::parse(uri).ok().filter(|_| self.settings.native) else {
            return false;
        };
        sent.scheme() == "http"
            && is_this_computer(&sent)
            && registered.iter().filter_map(|known| Url::parse(known).ok()).any(|known| {
                is_this_computer(&known)
                    && sent.set_port(known.port()).is_ok()
                    && sent.as_str() == known.as_str()
            })
    }
}

/// Where a form here may end up through a redirect: the applications' own origins.
pub fn origins(db: &Connection) -> Result<String> {
    let mut origins: Vec<String> = Vec::new();
    for App { settings, .. } in list(db)? {
        for uri in settings.redirect_uris.iter().chain(&settings.post_logout_redirect_uris) {
            let Ok(url) = Url::parse(uri) else { continue };
            let origin = match (url.scheme(), url.host_str()) {
                ("http", Some(host)) if settings.native => format!("http://{host}:*"),
                ("http" | "https", _) => url.origin().ascii_serialization(),
                _ => continue,
            };
            if !origins.contains(&origin) {
                origins.push(origin);
            }
        }
    }
    Ok(origins.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(native: bool, uris: &[&str]) -> App {
        let redirect_uris = uris.iter().map(|uri| (*uri).to_owned()).collect();
        let settings = Settings { name: "App".into(), redirect_uris, native, ..Default::default() };
        App { id: "app".into(), settings }
    }

    #[test]
    fn redirects_match_exactly() {
        let blog = app(false, &["https://example.com/callback"]);
        assert!(blog.may_redirect_to("https://example.com/callback"));
        for other in [
            "https://example.com/callback/",
            "https://example.com/callback?x=1",
            "https://example.com:8443/callback",
            "https://example.com.evil.example/callback",
            "https://example.com@evil.example/callback",
            "https://example.com/callback/../other",
            "http://example.com/callback",
            "https://EXAMPLE.com/callback",
            "http://localhost:8080/callback",
            "",
        ] {
            assert!(!blog.may_redirect_to(other), "{other}");
        }
    }

    #[test]
    fn on_ones_own_computer_the_port_may_be_any() {
        let dev = app(true, &["http://localhost/callback", "http://127.0.0.1:1/x"]);
        assert!(dev.may_redirect_to("http://localhost:8080/callback"));
        assert!(dev.may_redirect_to("http://127.0.0.1:9999/x"));
        for other in [
            "http://localhost:8080/other",
            "http://127.0.0.1:8080/callback",
            "http://localhost.evil.example:8080/callback",
            "http://localhost:80@evil.example/callback",
            "https://localhost:8080/callback",
        ] {
            assert!(!dev.may_redirect_to(other), "{other}");
        }
        assert!(
            !app(false, &["http://localhost/callback"])
                .may_redirect_to("http://localhost:1/callback")
        );
    }

    #[test]
    fn addresses_are_checked_before_they_are_saved() {
        assert_eq!(app(false, &["https://a.example/cb"]).trouble(), None);
        assert_eq!(app(true, &["http://localhost/cb", "com.example.app:/cb"]).trouble(), None);
        for uris in [
            &[][..],
            &["not an address"],
            &["http://a.example/cb"],
            &["http://localhost/cb"],
            &["https://a.example/cb#x"],
            &["https://user@a.example/cb"],
            &["javascript:alert(1)"],
        ] {
            assert!(app(false, uris).trouble().is_some(), "{uris:?}");
        }
        assert!(app(true, &["http://a.example/cb"]).trouble().is_some());
    }
}
