//! Counts tries, so that no one can guess a password by trying many. The counts are in memory: they
//! start again with the service, which no visitor can bring about.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use crate::db::{MINUTE, now};

const WINDOW: i64 = 15 * MINUTE;
/// More than this many counts at once is an attack; the oldest make room.
const MOST: usize = 20_000;

#[derive(Default)]
pub struct Tries(Mutex<HashMap<String, (u32, i64)>>);

impl Tries {
    /// Counts one try of `what`, and says which it is. Over the `limit`, it is refused, with the
    /// seconds to wait. The try counts before its outcome is known, so many at once don't slip
    /// through.
    pub fn count(&self, what: &str, limit: u32) -> Result<u32, i64> {
        let time = now();
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if counts.len() >= MOST && !counts.contains_key(what) {
            counts.retain(|_, (_, since)| time - *since < WINDOW);
            if counts.len() >= MOST {
                let oldest = counts.iter().min_by_key(|(_, (_, since))| *since);
                if let Some(oldest) = oldest.map(|(what, _)| what.clone()) {
                    counts.remove(&oldest);
                }
            }
        }
        let (count, since) = counts.entry(what.to_owned()).or_insert((0, time));
        if time - *since >= WINDOW {
            (*count, *since) = (0, time);
        }
        if *count >= limit {
            return Err(*since + WINDOW - time);
        }
        *count += 1;
        Ok(*count)
    }

    pub fn forget(&self, what: &str) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(what);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries_run_out_and_can_be_forgiven() {
        let tries = Tries::default();
        for nth in 1..=5 {
            assert_eq!(tries.count("mei", 5), Ok(nth));
        }
        assert!(tries.count("mei", 5).is_err_and(|wait| wait > 0 && wait <= WINDOW));
        assert_eq!(tries.count("lin", 5), Ok(1));
        tries.forget("mei");
        assert_eq!(tries.count("mei", 5), Ok(1));
    }

    #[test]
    fn a_flood_of_names_takes_no_more_room() {
        let tries = Tries::default();
        for name in 0..MOST + 500 {
            tries.count(&name.to_string(), 5).unwrap();
        }
        assert_eq!(tries.0.lock().unwrap().len(), MOST);
    }
}
