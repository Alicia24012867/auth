//! Signing out: from an application, which leads people here, and telling the other applications
//! that someone is gone.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use anyhow::Result;
use axum::response::Response;
use reqwest::{
    Client,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
};
use rusqlite::{Connection, params};
use serde_json::json;
use url::{Host, Url};

use crate::{
    Service,
    apps::{self, App},
    config::Config,
    db::{MINUTE, now},
    secrets,
    web::http::{Failure, Fields, Form, go},
};

/// One application's part of a session that ended.
#[derive(Clone, Debug)]
pub struct Ending {
    uri: String,
    app_id: String,
    person_id: String,
    sid: String,
}

/// Whose sessions end.
#[derive(Clone, Copy)]
pub enum Of<'a> {
    Device(&'a str),
    App(&'a str),
}

/// The applications that have to hear of it, read before the sessions are deleted.
pub fn endings(db: &Connection, of: Of) -> Result<Vec<Ending>> {
    let (column, id) = match of {
        Of::Device(id) => ("device_id", id),
        Of::App(id) => ("app_id", id),
    };
    let sql = format!("SELECT app_id, person_id, sid FROM app_sessions WHERE {column} = ?");
    let mut sessions = db.prepare(&sql)?;
    let sessions = sessions.query_map([id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
    })?;
    let mut endings = Vec::new();
    for session in sessions {
        let (app_id, person_id, sid) = session?;
        let app = apps::find(db, &app_id)?;
        if let Some(uri) = app.and_then(|app| app.settings.backchannel_logout_uri) {
            endings.push(Ending { uri, app_id, person_id, sid });
        }
    }
    Ok(endings)
}

/// Ends one application's session on a device, while the device stays signed in.
pub fn end_app_session(db: &Connection, device_id: &str, app_id: &str) -> Result<()> {
    let sql = "DELETE FROM app_sessions WHERE device_id = ? AND app_id = ?";
    db.execute(sql, params![device_id, app_id])?;
    Ok(())
}

/// Whether an address is out on the internet, rather than this server or one beside it.
fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_broadcast()
                || ip.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (b == 18 || b == 19)))
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            // Everything that is routed lies in 2000::/3, but for addresses that hold an IPv4 one.
            (0x2000..0x4000).contains(&first)
                && first != 0x2002
                && !(first == 0x2001 && ip.segments()[1] < 0x200)
                && !(first == 0x2001 && ip.segments()[1] == 0xdb8)
        }
    }
}

/// Finds only public addresses, so that no registered address can turn this service against its
/// neighbours, whatever its name points to at the moment.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found.filter(|at| is_public(at.ip())).collect();
            if public.is_empty() {
                return Err("it has no public address".into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

/// Tells applications of sign-outs, each with a signed token (OpenID Connect Back-Channel Logout).
pub struct Messenger {
    client: Client,
    /// On someone's own computer, applications are there too.
    anywhere: bool,
}

impl Messenger {
    pub fn new(config: &Config) -> Result<Messenger> {
        let mut client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10));
        if config.secure() {
            client = client.https_only(true).dns_resolver(Arc::new(PublicOnly));
        }
        Ok(Messenger { client: client.build()?, anywhere: !config.secure() })
    }

    async fn send(&self, uri: &str, token: &str) -> Result<()> {
        // A number instead of a name is never looked up, so it is checked here.
        let ip = match Url::parse(uri)?.host() {
            Some(Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
            Some(Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
            _ => None,
        };
        anyhow::ensure!(self.anywhere || ip.is_none_or(is_public), "it isn’t a public address");
        let body = form_urlencoded::Serializer::new(String::new())
            .append_pair("logout_token", token)
            .finish();
        let answer = self
            .client
            .post(uri)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await?;
        anyhow::ensure!(answer.status().is_success(), "it answered {}", answer.status());
        Ok(())
    }
}

/// Tells each application, at once and beside other work. One that is away is told again a little
/// later, twice.
pub fn tell(auth: Arc<Service>, endings: Vec<Ending>) {
    for ending in endings {
        let auth = auth.clone();
        tokio::spawn(async move {
            for wait in [0, 5, 60] {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                let sent = match token(&auth, &ending) {
                    Ok(token) => auth.messenger.send(&ending.uri, &token).await,
                    Err(error) => Err(error),
                };
                match sent {
                    Ok(()) => return,
                    Err(error) => eprintln!("telling {} of a sign-out: {error:#}", ending.app_id),
                }
            }
        });
    }
}

fn token(auth: &Service, ending: &Ending) -> Result<String> {
    let claims = json!({
        "iss": auth.config.issuer,
        "aud": ending.app_id,
        "sub": ending.person_id,
        "sid": ending.sid,
        "iat": now(),
        "exp": now() + 2 * MINUTE,
        "jti": secrets::random(16),
        "events": { "http://schemas.openid.net/event/backchannel-logout": {} },
    });
    auth.keys.sign("logout+jwt", &claims)
}

/// An application's wish to sign someone out, once it is known to lead back to it.
#[derive(Debug, Default)]
pub struct Leaving {
    pub app: Option<App>,
    /// Where they go afterwards.
    pub back: Option<String>,
}

impl Leaving {
    /// From the address an application leads to, or from the form on the page that asks.
    pub fn read(auth: &Service, fields: &Fields) -> Result<Leaving, Failure> {
        // The hint is an ID token of this service, however old.
        let hint = fields.get("id_token_hint").map(|token| auth.keys.read(token));
        let hinted = match hint {
            Some(None) => return Err(Failure::bad("The app sent a token that isn’t from here.")),
            Some(Some(claims)) => claims["aud"].as_str().map(str::to_owned),
            None => None,
        };
        let named = fields.get("client_id").map(str::to_owned);
        if let (Some(hinted), Some(named)) = (&hinted, &named)
            && hinted != named
        {
            return Err(Failure::bad("The app sent a token that belongs to another one."));
        }
        let app = match hinted.or(named) {
            Some(id) => auth.db.with(|db| apps::find(db, &id))?,
            None => None,
        };
        let Some(uri) = fields.get("post_logout_redirect_uri") else {
            return Ok(Leaving { app, back: None });
        };
        if !app.as_ref().is_some_and(|app| app.may_go_after_logout(uri)) {
            return Err(Failure::bad("The app asked to lead to an address that isn’t registered."));
        }
        let mut back = Url::parse(uri)?;
        if let Some(state) = fields.get("state") {
            back.query_pairs_mut().append_pair("state", state);
        }
        Ok(Leaving { app, back: Some(back.into()) })
    }
}

/// As with a sign-in, the wish goes on as an address, with which browsers send the cookie.
pub async fn by_form(Form(form): Form) -> Response {
    go(&format!("/session/end?{}", form.query()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_are_not_public() {
        for ip in [
            "127.0.0.1",
            "10.77.0.2",
            "172.18.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "198.18.0.1",
            "192.0.0.8",
            "224.0.0.1",
            "::1",
            "::",
            "fd46:1215:1f00::2",
            "fe80::1",
            "::ffff:10.0.0.1",
            "2002:a00:1::",
            "2001:db8::1",
            "64:ff9b::a00:1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["107.170.11.167", "1.1.1.1", "2606:4700:4700::1111", "2604:a880::1"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }
}
