//! Passkeys, checked by webauthn-rs. What is kept of each one is its public half, as it came from
//! the device, so nothing here depends on how that library stores things.
//!
//! New passkeys have keys of the kinds that every device can make: ES256 or RS256. The first
//! version of this service also took Ed25519 and ML-DSA-44, which withstands quantum computers. The
//! library can't check those, so their signatures are checked here; see `stand_in`.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, PoisonError},
};

use anyhow::{Context, Result, anyhow};
use aws_lc_rs::{
    rand::SystemRandom,
    signature::{
        ECDSA_P256_SHA256_ASN1_SIGNING, ED25519, EcdsaKeyPair, KeyPair, ML_DSA_44,
        UnparsedPublicKey, VerificationAlgorithm,
    },
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_cbor_2::Value as Cbor;
use serde_json::Value;
use url::Url;
use uuid::Uuid;
use webauthn_rs::{
    Webauthn, WebauthnBuilder,
    prelude::{DiscoverableAuthentication, PasskeyRegistration, PublicKeyCredential},
};
use webauthn_rs_core::proto::{
    AttestationFormat, AuthenticatorSelectionCriteria, COSEAlgorithm, COSEEC2Key, COSEKey,
    COSEKeyType, Credential, ECDSACurve, ParsedAttestation, RegisterPublicKeyCredential,
    RegisteredExtensions, ResidentKeyRequirement, UserVerificationPolicy,
};

use crate::{
    config::Config,
    db::{MINUTE, now},
    people::Person,
    secrets,
    web::visitor::Visitor,
};

#[derive(Debug)]
pub struct Passkey {
    pub id: String,
    pub label: String,
    /// Kept in the person's password manager, and so on their other devices too.
    pub synced: bool,
    pub created_at: i64,
    pub used_at: Option<i64>,
}

/// What a browser was asked to sign, until it answers.
enum Asked {
    ToRegister(String, PasskeyRegistration),
    ToSignIn(DiscoverableAuthentication),
}

/// A browser has a quarter of an hour to answer, once.
const PATIENCE: i64 = 15 * MINUTE;
const MOST: usize = 2_000;

pub struct Passkeys {
    webauthn: Webauthn,
    asked: Mutex<HashMap<String, (i64, Asked)>>,
}

/// What can go wrong with a passkey that isn't this service's own fault.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    TooLate,
    Unknown,
    NotAccepted,
}

impl Refusal {
    pub fn message(&self) -> &'static str {
        match self {
            Refusal::TooLate => "That took too long. Please try again.",
            Refusal::Unknown => "This passkey isn’t known here. It may have been removed.",
            Refusal::NotAccepted => "The passkey wasn’t accepted. Please try again.",
        }
    }
}

impl Passkeys {
    pub fn new(config: &Config) -> Result<Passkeys> {
        let origin = Url::parse(&config.issuer)?;
        let webauthn = WebauthnBuilder::new(&config.rp_id, &origin)
            .and_then(|builder| builder.rp_name(&config.rp_name).build())
            .map_err(|error| anyhow!("passkeys can't work with this address: {error}"))?;
        Ok(Passkeys { webauthn, asked: Mutex::default() })
    }

    fn ask(&self, asked: Asked) -> String {
        let time = now();
        let id = secrets::random(18);
        let mut all = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, (since, _)| time - *since < PATIENCE);
        if all.len() >= MOST {
            let oldest = all.iter().min_by_key(|(_, (since, _))| *since).map(|(id, _)| id.clone());
            all.remove(&oldest.unwrap_or_default());
        }
        all.insert(id.clone(), (time, asked));
        id
    }

    fn take(&self, id: &str) -> Option<Asked> {
        let mut all = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        all.remove(id).filter(|(since, _)| now() - since < PATIENCE).map(|(_, asked)| asked)
    }

    /// What a browser needs to make a passkey for `person`, and the id to answer under.
    pub fn start_registration(&self, db: &Connection, person: &Person) -> Result<(String, Value)> {
        let mut known = db.prepare("SELECT id FROM passkeys WHERE person_id = ?")?;
        // A browser that already holds one of this person's passkeys won't make a second.
        let known = known
            .query_map([&person.id], |row| row.get::<_, String>(0))?
            .filter_map(|id| secrets::decode(&id.ok()?))
            .collect();
        let id = Uuid::parse_str(&person.id).context("people's ids are UUIDs")?;
        let name = person.email.as_ref().unwrap_or(&person.name);
        let (mut options, state) =
            self.webauthn.start_passkey_registration(id, name, &person.name, Some(known))?;
        // Saved on the device itself, or it couldn't sign anyone in without a name first.
        options.public_key.authenticator_selection = Some(AuthenticatorSelectionCriteria {
            authenticator_attachment: None,
            resident_key: Some(ResidentKeyRequirement::Required),
            require_resident_key: true,
            user_verification: UserVerificationPolicy::Required,
        });
        // The id as the first version wrote it, so a new passkey takes the place of an old one.
        options.public_key.user.id = person.id.clone().into_bytes();
        let asked = self.ask(Asked::ToRegister(person.id.clone(), state));
        Ok((asked, serde_json::to_value(options.public_key)?))
    }

    /// Saves the passkey that a browser made for `person`.
    pub fn finish_registration(
        &self,
        db: &Connection,
        visitor: &Visitor,
        person: &Person,
        asked: &str,
        answer: Value,
    ) -> Result<Result<String, Refusal>> {
        let Some(Asked::ToRegister(for_person, state)) = self.take(asked) else {
            return Ok(Err(Refusal::TooLate));
        };
        if for_person != person.id {
            return Ok(Err(Refusal::NotAccepted));
        }
        let transports = answer["response"]["transports"].clone();
        let Ok(answer) = serde_json::from_value::<RegisterPublicKeyCredential>(answer) else {
            return Ok(Err(Refusal::NotAccepted));
        };
        let passkey = match self.webauthn.finish_passkey_registration(&answer, &state) {
            Ok(passkey) => Credential::from(passkey),
            Err(error) => {
                eprintln!("a new passkey was refused: {error}");
                return Ok(Err(Refusal::NotAccepted));
            }
        };
        let id = secrets::encode(&passkey.cred_id);
        let taken =
            db.query_row("SELECT 1 FROM passkeys WHERE id = ?", [&id], |_| Ok(())).optional()?;
        if taken.is_some() {
            return Ok(Err(Refusal::NotAccepted));
        }
        db.execute(
            "INSERT INTO passkeys (id, person_id, public_key, counter, transports, label,
               backed_up, backup_eligible, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                id,
                person.id,
                cose(&passkey.cred)?,
                passkey.counter,
                if transports.is_array() { transports.to_string() } else { "[]".into() },
                visitor.label,
                passkey.backup_state,
                passkey.backup_eligible,
                now(),
            ],
        )?;
        Ok(Ok(id))
    }

    /// What a browser needs to sign in with any passkey made here, and the id to answer under.
    pub fn start_sign_in(&self) -> Result<(String, Value)> {
        let (options, state) = self.webauthn.start_discoverable_authentication()?;
        let asked = self.ask(Asked::ToSignIn(state));
        Ok((asked, serde_json::to_value(options.public_key)?))
    }

    /// The id of the person whose passkey answered.
    pub fn finish_sign_in(
        &self,
        db: &Connection,
        asked: &str,
        answer: Value,
    ) -> Result<Result<String, Refusal>> {
        let Some(Asked::ToSignIn(state)) = self.take(asked) else {
            return Ok(Err(Refusal::TooLate));
        };
        let Ok(mut answer) = serde_json::from_value::<PublicKeyCredential>(answer) else {
            return Ok(Err(Refusal::NotAccepted));
        };
        let id = secrets::encode(answer.get_credential_id());
        let known = db
            .query_row(
                "SELECT person_id, public_key, counter, backed_up, backup_eligible
                 FROM passkeys WHERE id = ?",
                [&id],
                |row| {
                    let key: Vec<u8> = row.get(1)?;
                    let kept: (u32, bool, Option<bool>) = (row.get(2)?, row.get(3)?, row.get(4)?);
                    Ok((row.get::<_, String>(0)?, key, kept))
                },
            )
            .optional()?;
        let Some((person_id, key, (counter, backed_up, eligible))) = known else {
            return Ok(Err(Refusal::Unknown));
        };
        let key = serde_cbor_2::from_slice::<Cbor>(&key)?;
        let key = match of_another_kind(&key) {
            None => COSEKey::try_from(&key)?,
            Some((algorithm, key)) => match stand_in(&mut answer, algorithm, key)? {
                Some(key) => key,
                None => return Ok(Err(Refusal::NotAccepted)),
            },
        };
        // Not written down before the second version: then what the passkey itself says, once.
        let says_eligible = answer.response.authenticator_data.get(32).is_some_and(|f| f & 8 != 0);
        let credential = Credential {
            cred_id: answer.get_credential_id().to_vec(),
            cred: key,
            counter,
            transports: None,
            user_verified: true,
            backup_eligible: eligible.unwrap_or(says_eligible),
            backup_state: backed_up,
            registration_policy: UserVerificationPolicy::Required,
            extensions: RegisteredExtensions::none(),
            attestation: ParsedAttestation::default(),
            attestation_format: AttestationFormat::None,
        };
        let done = match self.webauthn.finish_discoverable_authentication_v2(
            &answer,
            state,
            &credential,
        ) {
            Ok(done) if done.user_verified() => done,
            Ok(_) => return Ok(Err(Refusal::NotAccepted)),
            Err(error) => {
                eprintln!("a passkey was refused: {error}");
                return Ok(Err(Refusal::NotAccepted));
            }
        };
        db.execute(
            "UPDATE passkeys SET counter = ?, backed_up = ?, backup_eligible = ?, used_at = ?
             WHERE id = ?",
            params![done.counter(), done.backup_state(), done.backup_eligible(), now(), id],
        )?;
        Ok(Ok(person_id))
    }
}

/// A key that the library can't check: how it signs, and its public half.
fn of_another_kind(key: &Cbor) -> Option<(&'static dyn VerificationAlgorithm, &[u8])> {
    let Cbor::Map(key) = key else { return None };
    let part = |name| key.get(&Cbor::Integer(name));
    let int = |name| if let Some(Cbor::Integer(value)) = part(name) { Some(*value) } else { None };
    let bytes = |name| if let Some(Cbor::Bytes(value)) = part(name) { Some(value) } else { None };
    match (int(1)?, int(3)?) {
        // An octet key pair (RFC 9053) on the curve Ed25519.
        (1, -8) if int(-1)? == 6 => Some((&ED25519, bytes(-2)?)),
        // An algorithm key pair, for ML-DSA-44.
        (7, -48) => Some((&ML_DSA_44, bytes(-1)?)),
        _ => None,
    }
}

/// Checks what such a key signed. If it is right, a key that exists for this moment alone signs the
/// very same bytes in its place, and is returned: so the library checks all the rest as it does for
/// any passkey, such as which question was answered, on which site, and that a person was there.
fn stand_in(
    answer: &mut PublicKeyCredential,
    algorithm: &'static dyn VerificationAlgorithm,
    key: &[u8],
) -> Result<Option<COSEKey>> {
    let response = &mut answer.response;
    let client = secrets::hash_of(&response.client_data_json);
    let signed = [response.authenticator_data.as_slice(), &client].concat();
    if UnparsedPublicKey::new(algorithm, key).verify(&signed, &response.signature).is_err() {
        return Ok(None);
    }
    let failed = |_| anyhow!("no key could be made");
    let key = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).map_err(failed)?;
    let signature = key.sign(&SystemRandom::new(), &signed).map_err(failed)?;
    response.signature = signature.as_ref().to_vec();
    // The point itself comes after a byte that says how it is written.
    let (x, y) = key.public_key().as_ref()[1..].split_at(32);
    let key = COSEEC2Key { curve: ECDSACurve::SECP256R1, x: x.to_vec(), y: y.to_vec() };
    Ok(Some(COSEKey { type_: COSEAlgorithm::ES256, key: COSEKeyType::EC_EC2(key) }))
}

/// A public key as devices write it (RFC 9052).
fn cose(key: &COSEKey) -> Result<Vec<u8>> {
    let int = |n: i128| Cbor::Integer(n);
    let mut map = BTreeMap::from([(int(3), int(key.type_ as i128))]);
    match &key.key {
        COSEKeyType::EC_EC2(key) => {
            map.insert(int(1), int(2));
            map.insert(int(-1), int(key.curve.clone() as i128));
            map.insert(int(-2), Cbor::Bytes(key.x.clone()));
            map.insert(int(-3), Cbor::Bytes(key.y.clone()));
        }
        COSEKeyType::EC_OKP(key) => {
            map.insert(int(1), int(1));
            map.insert(int(-1), int(key.curve.clone() as i128));
            map.insert(int(-2), Cbor::Bytes(key.x.clone()));
        }
        COSEKeyType::RSA(key) => {
            map.insert(int(1), int(3));
            map.insert(int(-1), Cbor::Bytes(key.n.clone()));
            map.insert(int(-2), Cbor::Bytes(key.e.to_vec()));
        }
    }
    Ok(serde_cbor_2::to_vec(&Cbor::Map(map))?)
}

pub fn of(db: &Connection, person_id: &str) -> Result<Vec<Passkey>> {
    let passkey = |row: &Row| {
        Ok(Passkey {
            id: row.get(0)?,
            label: row.get(1)?,
            synced: row.get(2)?,
            created_at: row.get(3)?,
            used_at: row.get(4)?,
        })
    };
    let mut passkeys = db.prepare(
        "SELECT id, label, backed_up, created_at, used_at FROM passkeys
         WHERE person_id = ? ORDER BY created_at",
    )?;
    Ok(passkeys.query_map([person_id], passkey)?.collect::<Result<_, _>>()?)
}

/// The id of the person whose passkey this is.
pub fn owner(db: &Connection, id: &str) -> Result<Option<String>> {
    let sql = "SELECT person_id FROM passkeys WHERE id = ?";
    Ok(db.query_row(sql, [id], |row| row.get(0)).optional()?)
}

/// Whether there was such a passkey of theirs.
pub fn delete(db: &Connection, id: &str, person_id: &str) -> Result<bool> {
    let sql = "DELETE FROM passkeys WHERE id = ? AND person_id = ?";
    Ok(db.execute(sql, [id, person_id])? == 1)
}
