//! An application trades a code for tokens, uses them, and hands them back.

use anyhow::Result;
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};

use super::Refused;
use crate::{
    Auth, Service,
    apps::{self, App},
    db::{DAY, MINUTE, now},
    people::{self, Person},
    secrets,
    web::http::{Fields, Form},
};

const ACCESS: i64 = 10 * MINUTE;
const REFRESH: i64 = 30 * DAY;

/// The application a request comes from. One that keeps a secret has to show it.
fn application(auth: &Service, headers: &HeaderMap, fields: &Fields) -> Result<App, Refused> {
    const WRONG: Refused = Refused("invalid_client", "Unknown client, or not its secret");
    let basic = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
    let (id, secret) = match basic {
        Some(basic) => {
            let (scheme, sent) = basic.split_once(' ').ok_or(WRONG)?;
            let sent =
                STANDARD.decode(sent.trim()).ok().and_then(|sent| String::from_utf8(sent).ok());
            let sent = sent.filter(|_| scheme.eq_ignore_ascii_case("basic")).ok_or(WRONG)?;
            let (id, secret) = sent.split_once(':').ok_or(WRONG)?;
            // RFC 6749: both are encoded as in a form before they are put together.
            let plain = |text: &str| {
                let pair = format!("x={text}");
                let mut pairs = form_urlencoded::parse(pair.as_bytes());
                pairs.next().map(|(_, value)| value.into_owned()).unwrap_or_default()
            };
            (plain(id), Some(plain(secret)))
        }
        None => (fields.get("client_id").unwrap_or_default().to_owned(), None),
    };
    if fields.get("client_id").is_some_and(|named| named != id) {
        return Err(WRONG);
    }
    auth.db.with(|db| {
        let Some(app) = apps::find(db, &id)? else { return Ok(Err(WRONG)) };
        let shown = match (app.settings.confidential, secret) {
            (true, Some(secret)) => apps::has_secret(db, &id, &secret)?,
            (false, None) => true,
            _ => false,
        };
        Ok(if shown { Ok(app) } else { Err(WRONG) })
    })?
}

/// What an application is given: whose it is, and since when.
pub struct Grant {
    pub sid: String,
    app_id: String,
    person: Person,
    scope: String,
    pub nonce: Option<String>,
    proven_at: i64,
    proof: String,
    /// The device's own end, which nothing outlasts.
    pub until: i64,
}

struct Issued {
    access: String,
    refresh: Option<String>,
}

fn random_token(db: &Connection, kind: &str, grant: &Grant, life: i64) -> Result<String> {
    let token = secrets::random(32);
    save(db, &token, kind, grant, life)?;
    Ok(token)
}

pub fn save(db: &Connection, token: &str, kind: &str, grant: &Grant, life: i64) -> Result<()> {
    let time = now();
    db.execute(
        "INSERT INTO tokens (hash, kind, sid, scope, issued_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?)",
        params![
            secrets::hash(token),
            kind,
            grant.sid,
            grant.scope,
            time,
            grant.until.min(time + life)
        ],
    )?;
    Ok(())
}

/// Ends all that a sign-in gave an application. Someone other than it may hold a part.
fn revoke_all(db: &Connection, sid: &str) -> Result<()> {
    db.execute("DELETE FROM tokens WHERE sid = ?", [sid])?;
    Ok(())
}

const INVALID: Refused = Refused("invalid_grant", "The code or token isn’t valid");

pub async fn token(State(auth): State<Auth>, headers: HeaderMap, Form(fields): Form) -> Response {
    let answer = match fields.get("grant_type") {
        _ if fields.repeated().is_some() => {
            Err(Refused("invalid_request", "Each parameter comes once"))
        }
        Some("authorization_code") => by_code(&auth, &headers, &fields),
        Some("refresh_token") => by_refresh_token(&auth, &headers, &fields),
        Some(_) => Err(Refused("unsupported_grant_type", "Use a code or a refresh token")),
        None => Err(Refused("invalid_request", "The grant_type is missing")),
    };
    let mut answer = answer.map_or_else(IntoResponse::into_response, IntoResponse::into_response);
    answer.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    answer
}

/// What comes with a code, to show that it is in the right hands.
pub struct Trade<'a> {
    pub app_id: &'a str,
    pub code: &'a str,
    pub redirect_uri: &'a str,
    pub verifier: &'a str,
    /// The browser comes with it itself, on one of the sites. It may come twice, both at once: a
    /// service worker makes some browsers open an address so. A server comes once.
    pub by_browser: bool,
}

/// What a code stands for, once: it is used up, whether or not the rest fits.
pub fn redeem(db: &Connection, trade: &Trade) -> Result<Option<Grant>> {
    let code = secrets::hash(trade.code);
    type Found = (String, String, String, String, Option<String>, i64, Option<i64>, String);
    let found: Option<Found> = db
        .query_row(
            "SELECT c.sid, c.redirect_uri, c.challenge, c.scope, c.nonce, c.expires_at,
               c.used_at, s.app_id
             FROM codes c JOIN app_sessions s ON s.sid = c.sid WHERE c.hash = ?",
            [&code],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((sid, redirect_uri, asked, scope, nonce, expires_at, used_at, app_id)) = found else {
        return Ok(None);
    };
    if app_id != trade.app_id {
        return Ok(None);
    }
    // RFC 7636: 43 to 128 letters.
    let verifier_fits = (43..=128).contains(&trade.verifier.len())
        && secrets::same(secrets::encode(secrets::hash(trade.verifier)), asked);
    if used_at.is_some() && !(trade.by_browser && verifier_fits) {
        // Someone has a code that was used already, so either use may have been a thief's.
        revoke_all(db, &sid)?;
        return Ok(None);
    }
    db.execute("UPDATE codes SET used_at = ? WHERE hash = ?", params![now(), code])?;
    if expires_at <= now() || trade.redirect_uri != redirect_uri || !verifier_fits {
        return Ok(None);
    }
    grant(db, &sid, scope, nonce)
}

fn by_code(auth: &Service, headers: &HeaderMap, fields: &Fields) -> Result<Json<Value>, Refused> {
    let app = application(auth, headers, fields)?;
    let get = |name| fields.get(name).unwrap_or_default();
    let trade = Trade {
        app_id: &app.id,
        code: get("code"),
        redirect_uri: get("redirect_uri"),
        verifier: get("code_verifier"),
        by_browser: false,
    };
    let granted = auth.db.change(|db| {
        let Some(grant) = redeem(db, &trade)? else { return Ok(None) };
        let refresh = app.settings.refresh_tokens;
        let refresh = refresh.then(|| random_token(db, "refresh", &grant, REFRESH)).transpose()?;
        let access = random_token(db, "access", &grant, ACCESS)?;
        Ok(Some((grant, Issued { access, refresh })))
    })?;
    let (grant, issued) = granted.ok_or(INVALID)?;
    answer(auth, &grant, &issued)
}

fn by_refresh_token(
    auth: &Service,
    headers: &HeaderMap,
    fields: &Fields,
) -> Result<Json<Value>, Refused> {
    let app = application(auth, headers, fields)?;
    let sent = secrets::hash(fields.get("refresh_token").unwrap_or_default());
    let granted = auth.db.change(|db| {
        type Found = (String, String, i64, i64, Option<i64>);
        let found: Option<Found> = db
            .query_row(
                "SELECT t.sid, t.scope, t.issued_at, t.expires_at, t.used_at
                 FROM tokens t JOIN app_sessions s ON s.sid = t.sid
                 WHERE t.hash = ? AND t.kind = 'refresh' AND s.app_id = ?",
                params![sent, app.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?;
        let Some((sid, scope, issued_at, expires_at, used_at)) = found else {
            return Ok(Err(INVALID));
        };
        if used_at.is_some() {
            // It was replaced, so one of the two who hold it is a thief.
            revoke_all(db, &sid)?;
            return Ok(Err(INVALID));
        }
        if expires_at <= now() {
            return Ok(Err(INVALID));
        }
        // An application may ask for less than it had, never for more.
        let narrower = match fields.get("scope") {
            Some(asked) => {
                if asked.split(' ').any(|part| !scope.split(' ').any(|had| had == part)) {
                    return Ok(Err(Refused("invalid_scope", "That is more than was granted")));
                }
                asked.to_owned()
            }
            None => scope.clone(),
        };
        let Some(mut grant) = grant(db, &sid, scope, None)? else { return Ok(Err(INVALID)) };
        // One without a secret gets a new refresh token each time: whoever stole the last one is
        // noticed. A server's is bound to its secret, and is replaced as it nears its end.
        let worn = (now() - issued_at) * 10 >= REFRESH * 7;
        let refresh = if !app.settings.confidential || worn {
            db.execute("UPDATE tokens SET used_at = ? WHERE hash = ?", params![now(), sent])?;
            Some(random_token(db, "refresh", &grant, REFRESH)?)
        } else {
            None
        };
        grant.scope = narrower;
        let access = random_token(db, "access", &grant, ACCESS)?;
        Ok(Ok((grant, Issued { access, refresh })))
    })?;
    let (grant, mut issued) = granted?;
    if issued.refresh.is_none() {
        issued.refresh = fields.get("refresh_token").map(str::to_owned);
    }
    answer(auth, &grant, &issued)
}

/// The session a code or token belongs to, if its person may still sign in.
fn grant(
    db: &Connection,
    sid: &str,
    scope: String,
    nonce: Option<String>,
) -> Result<Option<Grant>> {
    let (app_id, person_id, proven_at, proof, until): (String, String, i64, String, i64) = db
        .query_row(
            "SELECT s.app_id, s.person_id, coalesce(d.proven_at, d.passkey_at, d.created_at),
               d.method, d.expires_at
             FROM app_sessions s JOIN devices d ON d.id = s.device_id WHERE s.sid = ?",
            [sid],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )?;
    if until <= now() {
        return Ok(None);
    }
    let Some(person) = people::active(db, &person_id)? else { return Ok(None) };
    Ok(Some(Grant { sid: sid.into(), app_id, person, scope, nonce, proven_at, proof, until }))
}

fn answer(auth: &Service, grant: &Grant, issued: &Issued) -> Result<Json<Value>, Refused> {
    let time = now();
    let mut claims = grant.person.claims(&grant.scope);
    claims["iss"] = json!(auth.config.issuer);
    claims["aud"] = json!(grant.app_id);
    claims["iat"] = json!(time);
    claims["exp"] = json!(time + ACCESS);
    claims["auth_time"] = json!(grant.proven_at);
    claims["amr"] = json!([grant.proof]);
    claims["sid"] = json!(grant.sid);
    // Half of the access token's hash, so the two can't be mixed up.
    claims["at_hash"] = json!(secrets::encode(&secrets::hash(&issued.access)[..16]));
    if let Some(nonce) = &grant.nonce {
        claims["nonce"] = json!(nonce);
    }
    let mut body = json!({
        "access_token": issued.access,
        "token_type": "Bearer",
        "expires_in": ACCESS.min(grant.until - time),
        "scope": grant.scope,
        "id_token": auth.keys.sign("JWT", &claims)?,
    });
    if let Some(refresh) = &issued.refresh {
        body["refresh_token"] = json!(refresh);
    }
    Ok(Json(body))
}

/// Hands a token back. One that isn't valid, or isn't theirs, is as good as returned (RFC 7009).
pub async fn revoke(State(auth): State<Auth>, headers: HeaderMap, Form(fields): Form) -> Response {
    let done = application(&auth, &headers, &fields).and_then(|app| {
        let sent = secrets::hash(fields.get("token").unwrap_or_default());
        let find = |row: &Row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?));
        Ok(auth.db.change(|db| {
            let found = db
                .query_row(
                    "SELECT t.kind, t.sid FROM tokens t JOIN app_sessions s ON s.sid = t.sid
                     WHERE t.hash = ? AND s.app_id = ?",
                    params![sent, app.id],
                    find,
                )
                .optional()?;
            match found {
                Some((kind, sid)) if kind == "refresh" => revoke_all(db, &sid),
                Some(_) => {
                    db.execute("DELETE FROM tokens WHERE hash = ?", [sent])?;
                    Ok(())
                }
                None => Ok(()),
            }
        })?)
    });
    done.map_or_else(IntoResponse::into_response, |()| StatusCode::OK.into_response())
}

/// Whom an access token stands for, as the scopes allow.
pub async fn userinfo(State(auth): State<Auth>, headers: HeaderMap) -> Response {
    let sent = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
    let token = sent.and_then(|sent| sent.split_once(' '));
    let token = token.filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"));
    let found = auth.db.with(|db| {
        let Some((_, token)) = token else { return Ok(None) };
        let found: Option<(String, String)> = db
            .query_row(
                "SELECT s.person_id, t.scope FROM tokens t JOIN app_sessions s ON s.sid = t.sid
                 WHERE t.hash = ? AND t.kind = 'access' AND t.expires_at > ?",
                params![secrets::hash(token.trim()), now()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((person_id, scope)) = found else { return Ok(None) };
        Ok(people::active(db, &person_id)?.map(|person| person.claims(&scope)))
    });
    match found {
        Ok(Some(claims)) => ([(header::CACHE_CONTROL, "no-store")], Json(claims)).into_response(),
        Ok(None) => {
            let ask = if token.is_some() { "Bearer error=\"invalid_token\"" } else { "Bearer" };
            (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, ask)]).into_response()
        }
        Err(error) => Refused::from(error).into_response(),
    }
}
