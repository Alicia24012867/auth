//! Passwords: which ones are good enough, and how they are kept.

use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Result, anyhow, ensure};
use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use tokio::{sync::Semaphore, task::spawn_blocking};
use zxcvbn::Score;

pub const SHORTEST: usize = 10;
const LONGEST: usize = 128;
/// Argon2id with 64 MiB and three passes, the second choice of RFC 9106: slow to guess even on
/// many graphics cards, and a fifth of a second here.
const MEMORY: u32 = 64 * 1024;
const PASSES: u32 = 3;
/// The server has one processor and little memory, so passwords take turns.
const WAITING: usize = 8;

pub struct Passwords {
    turn: Semaphore,
    waiting: AtomicUsize,
    /// The hash of a password that no one has, to spend the same time on an unknown email.
    nobodys: String,
}

fn argon2() -> Argon2<'static> {
    let params = Params::new(MEMORY, PASSES, 1, None).expect("parameters that Argon2 takes");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

fn hash(password: &str) -> Result<String> {
    let hash = argon2().hash_password(password.as_bytes()).map_err(|error| anyhow!("{error}"))?;
    Ok(hash.to_string())
}

impl Passwords {
    pub fn new() -> Result<Passwords> {
        let nobodys = hash(&crate::secrets::random(32))?;
        Ok(Passwords { turn: Semaphore::new(1), waiting: AtomicUsize::new(0), nobodys })
    }

    /// Runs slow work when its turn comes. With too many waiting already, there is no turn.
    async fn take_turn<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T> {
        struct Leaving<'a>(&'a AtomicUsize);
        impl Drop for Leaving<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        let before = self.waiting.fetch_add(1, Ordering::Relaxed);
        let _leaving = Leaving(&self.waiting);
        ensure!(before < WAITING, "too many passwords at once");
        let _turn = self.turn.acquire().await?;
        Ok(spawn_blocking(work).await?)
    }

    pub async fn hash(&self, password: String) -> Result<String> {
        self.take_turn(move || hash(&password)).await?
    }

    /// Whether `password` is the one behind `hash`. Without a hash it never is, and takes as long.
    pub async fn matches(&self, password: String, hash: Option<String>) -> Result<bool> {
        let known = hash.is_some();
        let hash = hash.unwrap_or_else(|| self.nobodys.clone());
        let same = self
            .take_turn(move || {
                PasswordHash::new(&hash)
                    .is_ok_and(|hash| argon2().verify_password(password.as_bytes(), &hash).is_ok())
            })
            .await?;
        Ok(known && same)
    }
}

/// What is wrong with a new password, in words for the person choosing it. `about` holds what
/// others know of them: their name and email.
pub fn weakness(password: &str, about: &[&str]) -> Option<String> {
    let length = password.chars().count();
    if length < SHORTEST {
        return Some(format!(
            "Use at least {SHORTEST} characters. A few words in a row work well."
        ));
    }
    if length > LONGEST {
        return Some(format!("Use at most {LONGEST} characters."));
    }
    let mut known = vec!["nymphilia".to_owned(), "auth".to_owned()];
    for text in about {
        // As it is, its words, and its words without anything between them.
        let words = text.split(|c: char| !c.is_alphanumeric());
        known.extend([(*text).to_owned(), words.clone().collect()]);
        known.extend(words.filter(|word| word.len() > 2).map(str::to_owned));
    }
    let known: Vec<&str> = known.iter().map(String::as_str).collect();
    let strength = zxcvbn::zxcvbn(password, &known);
    if strength.score() >= Score::Three {
        return None;
    }
    let advice = strength.feedback();
    let warning = advice.and_then(|advice| advice.warning()).map(|warning| warning.to_string());
    let start = warning.unwrap_or_else(|| "This password would be easy to guess.".into());
    Some(format!("{} Try a few words that don’t belong together.", start.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_passwords_are_named_as_such() {
        let about = ["Mei Lin", "mei.lin@example.com"];
        for weak in [
            "short",
            "password123",
            "1234567890",
            "qwertyuiop",
            "aaaaaaaaaaaa",
            "nymphilia2026",
            "meilin2026",
            "mei.lin@example.com",
        ] {
            assert!(weakness(weak, &about).is_some(), "{weak}");
        }
        assert!(weakness(&"long enough ".repeat(20), &about).is_some());
        for strong in ["lantern orchid seventy", "wK7#pQz9!mRt2", "云海上立着一扇门跟随日夜"]
        {
            assert_eq!(weakness(strong, &about), None, "{strong}");
        }
    }

    #[tokio::test]
    async fn a_password_matches_its_own_hash_alone() {
        let passwords = Passwords::new().unwrap();
        let hash = passwords.hash("lantern orchid seventy".into()).await.unwrap();
        assert!(hash.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "{hash}");
        assert!(!hash.contains("lantern"));
        let matches =
            |word: &str, hash: Option<&String>| passwords.matches(word.to_owned(), hash.cloned());
        assert!(matches("lantern orchid seventy", Some(&hash)).await.unwrap());
        assert!(!matches("lantern orchid seventh", Some(&hash)).await.unwrap());
        assert!(!matches("lantern orchid seventy", None).await.unwrap());
        assert!(!matches("anything", Some(&"not a hash".into())).await.unwrap());
        assert_ne!(hash, passwords.hash("lantern orchid seventy".into()).await.unwrap());
    }
}
