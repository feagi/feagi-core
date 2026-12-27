//! Keeps count of the keys the step does not read, so that none is lost without a word.

use crate::migrator_legacy_v7::constants::IGNORED_KEYS;
use crate::migrator_legacy_v7::input::CatchAll;
use crate::migrator_legacy_v7::report::{IgnoredKey, UnaccountedKey};
use std::collections::BTreeMap;

/// Counts the keys found in the catch-all maps, by scope and key
#[derive(Debug, Default)]
pub struct KeyLedger {
    found: BTreeMap<(&'static str, String), u64>,
}

impl KeyLedger {
    /// Notes every key of one catch-all map
    pub fn note_all(&mut self, scope: &'static str, keys: &CatchAll) {
        for key in keys.keys() {
            self.note(scope, key);
        }
    }

    /// Notes one key
    pub fn note(&mut self, scope: &'static str, key: &str) {
        *self.found.entry((scope, key.to_string())).or_insert(0) += 1;
    }

    /// Splits what was found into keys with a reason and keys without one
    pub fn finish(self) -> (Vec<IgnoredKey>, Vec<UnaccountedKey>) {
        let mut ignored = Vec::new();
        let mut unaccounted = Vec::new();
        for ((scope, key), count) in self.found {
            match IGNORED_KEYS.iter().find(|(s, k, _)| *s == scope && *k == key) {
                Some((_, _, reason)) => ignored.push(IgnoredKey {
                    scope: scope.to_string(),
                    key,
                    count,
                    reason: (*reason).to_string(),
                }),
                None => unaccounted.push(UnaccountedKey {
                    scope: scope.to_string(),
                    key,
                    count,
                }),
            }
        }
        (ignored, unaccounted)
    }
}
