//! Who is asking, as far as a request shows it.

use std::{
    convert::Infallible,
    net::{IpAddr, SocketAddr},
};

use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::{HeaderMap, request::Parts},
};

use crate::{Auth, config::Config, devices, secrets};

#[derive(Clone, Debug, Default)]
pub struct Visitor {
    pub ip: Option<IpAddr>,
    /// The trusted network they come from, by the name Caddy gives it.
    pub network: Option<String>,
    /// The browser, such as “Safari on iPhone”.
    pub label: String,
    /// The cookie of a signed-in device.
    pub device: Option<String>,
    /// Left behind by an earlier sign-in with a password.
    pub known: Option<String>,
    /// They signed out on purpose, so the network doesn't sign them back in.
    pub stays_out: bool,
    /// On one of the sites (sites/): the session there, and the mark of a sign-in under way.
    pub session: Option<String>,
    pub signing_in: Option<String>,
    /// A person opens a page in a browser. Programs don't say so, nor do scripts and pictures.
    pub opens_page: bool,
    /// A page of the same origin asks, or no page at all: someone opens the address itself.
    pub from_same_origin: bool,
    /// The page's own script is asking, which shows errors itself.
    pub wants_json: bool,
}

/// The cookies this service sets, by their short names.
pub const DEVICE: &str = "device";
pub const KNOWN: &str = "known";
/// The one that all hosts of the domain share: whoever signs out does so everywhere.
pub const STAYS_OUT: &str = "signed-out";
pub const SESSION: &str = "session";
pub const SIGNING_IN: &str = "signing-in";

/// Over https, the prefix makes browsers refuse such a cookie from anyone but this very host, or
/// for a shared one, from a page without https.
pub fn cookie_name(config: &Config, name: &str) -> String {
    match name {
        _ if !config.secure() => name.into(),
        STAYS_OUT => format!("__Secure-{name}"),
        _ => format!("__Host-{name}"),
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default()
}

impl Visitor {
    pub fn new(config: &Config, headers: &HeaderMap, peer: Option<IpAddr>) -> Visitor {
        let cookie = |name| {
            let name = cookie_name(config, name);
            let mut pairs = header(headers, "cookie").split(';');
            let value = pairs.find_map(|pair| pair.trim().strip_prefix(&name)?.strip_prefix('='));
            value.map(str::to_owned)
        };
        // Only Caddy knows the key. Anything else that can reach the service, such as another
        // container, can't pass its own word for Caddy's.
        let by_caddy = config
            .proxy_key
            .as_ref()
            .is_some_and(|key| secrets::same(key, header(headers, "x-proxy-key")));
        let (ip, network) = if by_caddy {
            let forwarded = header(headers, "x-forwarded-for").rsplit(',').next();
            let network =
                Some(header(headers, "x-trusted-network")).filter(|name| !name.is_empty());
            (forwarded.and_then(|ip| ip.trim().parse().ok()), network.map(str::to_owned))
        } else {
            (peer, None)
        };
        Visitor {
            ip: ip.map(|ip: IpAddr| ip.to_canonical()),
            network,
            label: devices::label(header(headers, "user-agent")),
            device: cookie(DEVICE),
            known: cookie(KNOWN),
            stays_out: cookie(STAYS_OUT).is_some(),
            session: cookie(SESSION),
            signing_in: cookie(SIGNING_IN),
            opens_page: header(headers, "sec-fetch-mode") == "navigate"
                && header(headers, "sec-fetch-dest") == "document",
            from_same_origin: matches!(header(headers, "sec-fetch-site"), "same-origin" | "none"),
            wants_json: header(headers, "accept").contains("application/json"),
        }
    }

    /// What counts as one address when tries are counted: with IPv6, everyone has a whole /64.
    pub fn neighbourhood(&self) -> String {
        match self.ip {
            Some(IpAddr::V6(ip)) => {
                let [a, b, c, d, ..] = ip.segments();
                format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
            }
            Some(ip) => ip.to_string(),
            None => "unknown".into(),
        }
    }
}

impl FromRequestParts<Auth> for Visitor {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, auth: &Auth) -> Result<Visitor, Infallible> {
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|peer| peer.0.ip());
        Ok(Visitor::new(&auth.config, &parts.headers, peer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visitor(proxy_key: Option<&str>, headers: &[(&'static str, &str)]) -> Visitor {
        let config = Config {
            issuer: "https://auth.example.com".into(),
            home: "https://example.com/".into(),
            rp_id: "example.com".into(),
            rp_name: "example.com".into(),
            data: "data".into(),
            port: 0,
            proxy_key: proxy_key.map(str::to_owned),
            sites: Vec::new(),
        };
        let headers =
            headers.iter().map(|(name, value)| (name.parse().unwrap(), value.parse().unwrap()));
        Visitor::new(&config, &headers.collect(), Some("172.18.0.4".parse().unwrap()))
    }

    const KEY: &str = "a key that only Caddy and the service know";

    #[test]
    fn only_caddy_is_believed() {
        let claims = [("x-forwarded-for", "203.0.113.7"), ("x-trusted-network", "nyc")];
        for (key, sent) in [(None, KEY), (Some(KEY), "a guess"), (Some(KEY), "")] {
            let visitor = visitor(key, &[claims[0], claims[1], ("x-proxy-key", sent)]);
            assert_eq!(visitor.network, None);
            assert_eq!(visitor.ip.unwrap().to_string(), "172.18.0.4");
        }
        let visitor = visitor(Some(KEY), &[claims[0], claims[1], ("x-proxy-key", KEY)]);
        assert_eq!(visitor.network.as_deref(), Some("nyc"));
        assert_eq!(visitor.ip.unwrap().to_string(), "203.0.113.7");
    }

    #[test]
    fn a_cookie_without_the_prefix_is_no_cookie() {
        let visitor = visitor(None, &[("cookie", "device=forged; __Host-device=a.b; x=y")]);
        assert_eq!(visitor.device.as_deref(), Some("a.b"));
    }

    #[test]
    fn one_household_counts_as_one() {
        let of = |ip| visitor(Some(KEY), &[("x-proxy-key", KEY), ("x-forwarded-for", ip)]);
        assert_eq!(of("2001:db8:1:2:3::9").neighbourhood(), "2001:db8:1:2::/64");
        assert_eq!(of("::ffff:203.0.113.7").neighbourhood(), "203.0.113.7");
    }
}
