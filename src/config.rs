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
    /// The domain that the service and its sites belong to: nymphilia.com rather than
    /// auth.nymphilia.com, so passkeys are saved under the site's own name.
    pub rp_id: String,
    /// The name a password manager shows beside a passkey, and the pages show in their corner.
    pub rp_name: String,
    /// Holds the database and the keys.
    pub data: PathBuf,
    pub port: u16,
    /// What Caddy sends with every request, to show that it came through Caddy. Without it, the
    /// service believes nothing that a request says of its own origin.
    pub proxy_key: Option<String>,
    /// The websites it answers for, since they have no server of their own.
    pub sites: Vec<Site>,
}

/// A website without a server of its own, such as blog.nymphilia.com. See sites/.
#[derive(Clone, Debug)]
pub struct Site {
    /// Where it is: https://blog.nymphilia.com.
    pub origin: String,
    /// The folder with its locked documents. See sites/documents.rs.
    pub documents: PathBuf,
}

impl Site {
    /// Its address without the scheme. It is also the id and the name of the site as an app.
    pub fn host(&self) -> &str {
        self.origin.split_once("://").map_or(&self.origin, |(_, host)| host)
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }
}

/// An address that is nothing but a scheme, a host and perhaps a port.
fn origin(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    let plain = matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    plain.then_some(url)
}

/// AUTH_SITES: each site and the folder with its documents, `https://blog.nymphilia.com=/private`,
/// with spaces between them.
fn sites(text: &str) -> Result<Vec<Site>> {
    let site = |words: &str| {
        let (origin, documents) = words.split_once('=').with_context(|| {
            format!("AUTH_SITES: {words} needs a folder, as in {words}=/private")
        })?;
        Ok(Site { origin: origin.into(), documents: documents.into() })
    };
    text.split_whitespace().map(site).collect()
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
            sites: sites(&var("AUTH_SITES").unwrap_or_default())?,
            issuer,
            proxy_key,
        }
        .checked()
    }

    /// The same settings, once they make sense together.
    pub fn checked(mut self) -> Result<Config> {
        let issuer = origin(&self.issuer)
            .context("AUTH_ISSUER must be an origin, such as https://auth.nymphilia.com")?;
        let host = issuer.host_str().unwrap_or_default().to_owned();
        if self.rp_id.is_empty() {
            self.rp_id.clone_from(&host);
        }
        let domain = self.rp_id.clone();
        let belongs = |host: &str| host == domain || host.ends_with(&format!(".{domain}"));
        ensure!(belongs(&host), "AUTH_RP_ID must be {host} or a domain it belongs to");
        ensure!(
            self.proxy_key.as_ref().is_none_or(|key| key.len() >= 32),
            "The key in AUTH_PROXY_KEY_FILE must have at least 32 characters"
        );
        self.issuer = issuer.origin().ascii_serialization();
        self.home = Url::parse(&self.home).context("AUTH_HOME must be an address")?.into();
        for site in &mut self.sites {
            // Whether cookies are Secure is the same for all.
            let url = origin(&site.origin).filter(|url| url.scheme() == issuer.scheme());
            let url = url.with_context(|| {
                format!("AUTH_SITES: {} must be an origin, {}://…", site.origin, issuer.scheme())
            })?;
            site.origin = url.origin().ascii_serialization();
            ensure!(site.origin != self.issuer, "AUTH_SITES: {} is this service", site.origin);
            // They share the mark of someone who signed out.
            ensure!(
                belongs(url.host_str().unwrap_or_default()),
                "AUTH_SITES: {} doesn’t belong to {domain} (AUTH_RP_ID)",
                site.origin
            );
        }
        Ok(self)
    }

    /// Over https, cookies are Secure and named with the __Host- prefix. Without it, the service
    /// runs on someone's own computer.
    pub fn secure(&self) -> bool {
        self.issuer.starts_with("https:")
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.issuer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(text: &str) -> Result<Vec<String>> {
        let config = Config {
            issuer: "https://auth.example.com".into(),
            home: "https://example.com/".into(),
            rp_id: "example.com".into(),
            rp_name: "example.com".into(),
            data: "data".into(),
            port: 0,
            proxy_key: None,
            sites: sites(text)?,
        };
        let sites = config.checked()?.sites.into_iter();
        Ok(sites.map(|site| format!("{} {}", site.host(), site.documents.display())).collect())
    }

    #[test]
    fn a_site_is_an_origin_and_a_folder() {
        assert!(checked("").unwrap().is_empty());
        let two = "https://example.com=/private/current  https://Wiki.example.com/=/private/wiki\n";
        let sites = checked(two).unwrap();
        assert_eq!(sites, ["example.com /private/current", "wiki.example.com /private/wiki"]);
        for wrong in [
            "https://example.com",
            "example.com=/private",
            "http://example.com=/private",
            "https://example.com/blog=/private",
            "https://auth.example.com=/private",
            "https://example.org=/private",
        ] {
            let trouble = checked(wrong).unwrap_err().to_string();
            assert!(trouble.starts_with("AUTH_SITES: "), "{wrong}: {trouble}");
        }
    }
}
