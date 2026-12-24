//! The service's keys, and the tokens signed with them. They are made on first start and kept in
//! the data folder beside the database. They never leave the server: a new server would make new
//! ones, and everyone signs in again.

use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};

use anyhow::{Context, Result, anyhow};
use getrandom::SysRng;
use rsa::{
    BoxedUint, PrivateKey, PublicKey,
    pkcs1v15::{Signature, SigningKey, VerifyingKey},
    sha2::Sha256,
    signature::{RandomizedSigner, SignatureEncoding, Verifier},
    traits::{PrivateKeyParts, PublicKeyParts},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::secrets;

/// The file as the first version wrote it, which another OpenID provider could read as well.
#[derive(Serialize, Deserialize)]
struct File {
    jwks: Set,
    /// Seals what the service hands out and takes back.
    cookies: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Set {
    keys: Vec<Jwk>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Jwk {
    kty: String,
    kid: String,
    alg: String,
    #[serde(rename = "use")]
    usage: String,
    n: String,
    e: String,
    d: String,
    p: String,
    q: String,
    dp: String,
    dq: String,
    qi: String,
}

pub struct Keys {
    signing: SigningKey<Sha256>,
    checking: VerifyingKey<Sha256>,
    kid: String,
    /// The public half, as applications fetch it.
    pub public: Value,
    pub seal: Vec<u8>,
}

fn number(text: &str) -> Result<BoxedUint> {
    let bytes = secrets::decode(text).context("a key's numbers are base64url")?;
    Ok(BoxedUint::from_be_slice_vartime(&bytes))
}

impl Keys {
    pub fn load(folder: &Path) -> Result<Keys> {
        let path = folder.join("keys.json");
        if !path.exists() {
            create(&path)?;
        }
        let file = fs::read(&path).context("can't read keys.json")?;
        let file: File = serde_json::from_slice(&file).context("keys.json isn't what it was")?;
        let jwk = file.jwks.keys.first().context("keys.json holds no key")?;
        let private = PrivateKey::from_components(
            number(&jwk.n)?,
            number(&jwk.e)?,
            number(&jwk.d)?,
            vec![number(&jwk.p)?, number(&jwk.q)?],
        )
        .map_err(|error| anyhow!("the key in keys.json is broken: {error}"))?;
        let public = json!({ "keys": [{
            "kty": jwk.kty, "use": jwk.usage, "alg": jwk.alg, "kid": jwk.kid,
            "n": jwk.n, "e": jwk.e,
        }] });
        Ok(Keys {
            checking: VerifyingKey::new(PublicKey::from(&private)),
            signing: SigningKey::new(private),
            kid: jwk.kid.clone(),
            public,
            seal: file.cookies.first().context("keys.json holds no seal")?.clone().into_bytes(),
        })
    }

    /// A signed token that says `claims`. `kind` is what sort of token it is, such as JWT.
    pub fn sign(&self, kind: &str, claims: &Value) -> Result<String> {
        let header = json!({ "alg": "RS256", "typ": kind, "kid": self.kid });
        let message = format!(
            "{}.{}",
            secrets::encode(header.to_string()),
            secrets::encode(claims.to_string())
        );
        let signature = self
            .signing
            .try_sign_with_rng(&mut SysRng, message.as_bytes())
            .map_err(|error| anyhow!("can't sign: {error}"))?;
        Ok(format!("{message}.{}", secrets::encode(signature.to_bytes())))
    }

    /// What a token of this service says, expired or not. A forged one says nothing.
    pub fn read(&self, token: &str) -> Option<Value> {
        let (message, signature) = token.rsplit_once('.')?;
        let (header, claims) = message.split_once('.')?;
        let header: Value = serde_json::from_slice(&secrets::decode(header)?).ok()?;
        if header["alg"] != "RS256" {
            return None;
        }
        let signature = Signature::try_from(secrets::decode(signature)?.as_slice()).ok()?;
        self.checking.verify(message.as_bytes(), &signature).ok()?;
        serde_json::from_slice(&secrets::decode(claims)?).ok()
    }
}

fn create(path: &Path) -> Result<()> {
    let key = PrivateKey::new(&mut SysRng, 2048).map_err(|error| anyhow!("{error}"))?;
    let text = |number: &BoxedUint| secrets::encode(number.to_be_bytes_trimmed_vartime());
    let part = |number: Option<&BoxedUint>| number.map(text).context("a key without its parts");
    let (n, e) = (text(key.n()), text(key.e()));
    // RFC 7638: the key's id is a hash of its public parts, so it names the key exactly.
    let kid = secrets::encode(secrets::hash(&format!(r#"{{"e":"{e}","kty":"RSA","n":"{n}"}}"#)));
    let [p, q] = key.primes() else { anyhow::bail!("a key of two primes was asked for") };
    let jwk = Jwk {
        kty: "RSA".into(),
        kid,
        alg: "RS256".into(),
        usage: "sig".into(),
        n,
        e,
        d: text(key.d()),
        p: text(p),
        q: text(q),
        dp: part(key.dp())?,
        dq: part(key.dq())?,
        qi: text(&key.crt_coefficient().context("a key without its parts")?),
    };
    let file = File { jwks: Set { keys: vec![jwk] }, cookies: vec![secrets::random(32)] };
    // Written aside, then linked into place, which fails if another process got there first.
    let draft = path.with_extension(format!("json.{}", std::process::id()));
    let mut out = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&draft)?;
    writeln!(out, "{}", serde_json::to_string_pretty(&file)?)?;
    let linked = fs::hard_link(&draft, path);
    fs::remove_file(&draft)?;
    match linked {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => Err(error.into()),
        _ => Ok(()),
    }
}
