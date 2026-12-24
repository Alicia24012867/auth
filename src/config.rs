//! How the service runs, from its environment.

use std::{env, path::PathBuf};

use anyhow::{Context, Result, ensure};
use url::Url;

#[derive(Clone, Debug)]
pub struct Config {
    /// The service's own address, by which applications find it: https://auth.nymphilia.com.
    pub issuer: String,
    /// Where the sign-in pages lead back to, and where people go after signing in here.
    pub home: String,
    /// The domain passkeys belong to: nymphilia.com rather than auth.nymphilia.com, so a passkey
    /// is saved under the site's own name.
    pub rp_id: String,
    /// The name a password manager shows beside a passkey, and the pages show in their corner.
    pub rp_name: String,
    /// Holds the database and the keys.
    pub data: PathBuf,
    pub port: u16,
    /// What Caddy sends with every request, to show that it came through Caddy. Without it, the
    /// service believes nothing that a request says of its own origin.
    pub proxy_key: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Config> {
        let var = |name: &str| env::var(name).ok().filter(|value| !value.is_empty());
        let issuer = var("AUTH_ISSUER").unwrap_or_else(|| "http://localhost:3000".into());
        let proxy_key = match var("AUTH_PROXY_KEY_FILE") {
            Some(file) => {
                let key = std::fs::read_to_string(&file)
                    .with_context(|| format!("AUTH_PROXY_KEY_FILE: can't read {file}"))?;
                Some(key.trim().to_owned())
            }
            None => None,
        };
        Config {
            home: var("AUTH_HOME").unwrap_or_else(|| "https://nymphilia.com/".into()),
            rp_id: var("AUTH_RP_ID").unwrap_or_default(),
            rp_name: var("AUTH_RP_NAME").unwrap_or_else(|| "nymphilia.com".into()),
            data: var("AUTH_DATA").unwrap_or_else(|| "data".into()).into(),
            port: var("PORT")
                .map_or(Ok(3000), |port| port.parse())
                .context("PORT must be a port")?,
            issuer,
            proxy_key,
        }
        .checked()
    }

    /// The same settings, once they make sense together.
    pub fn checked(mut self) -> Result<Config> {
        let issuer = Url::parse(&self.issuer).context("AUTH_ISSUER must be an address")?;
        ensure!(
            matches!(issuer.scheme(), "http" | "https")
                && issuer.path() == "/"
                && issuer.query().is_none()
                && issuer.fragment().is_none(),
            "AUTH_ISSUER must be an origin, such as https://auth.nymphilia.com"
        );
        let host = issuer.host_str().context("AUTH_ISSUER needs a host")?.to_owned();
        if self.rp_id.is_empty() {
            self.rp_id.clone_from(&host);
        }
        ensure!(
            host == self.rp_id || host.ends_with(&format!(".{}", self.rp_id)),
            "AUTH_RP_ID must be {host} or a domain it belongs to"
        );
        ensure!(
            self.proxy_key.as_ref().is_none_or(|key| key.len() >= 32),
            "The key in AUTH_PROXY_KEY_FILE must have at least 32 characters"
        );
        self.issuer = issuer.origin().ascii_serialization();
        self.home = Url::parse(&self.home).context("AUTH_HOME must be an address")?.into();
        Ok(self)
    }

    /// Over https, cookies are Secure and named with the __Host- prefix. Without it, the service
    /// runs on someone's own computer.
    pub fn secure(&self) -> bool {
        self.issuer.starts_with("https:")
    }

    /// The name on every page: that of the domain, whose apps all sign people in here.
    pub fn brand(&self) -> &str {
        self.rp_name.split('.').next().unwrap_or(&self.rp_name)
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.issuer)
    }
}
