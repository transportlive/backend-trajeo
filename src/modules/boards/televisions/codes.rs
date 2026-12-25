//! Televisions that show a code and wait. In memory only: after a restart of the server
//! they ask for another code by themselves. Neither a code nor a secret is kept, only
//! what recognises them.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Mutex, MutexGuard};

use sha2::{Digest, Sha256};

use super::model::CODE_SECONDS;
use crate::core::random::random_bytes;

/// Without those that are taken for one another when read from afar or written by hand:
/// no 0 O Q D, no 1 I L, and one only of 2 Z, 5 S, 6 G, 8 B, U V. No vowel, so no word.
const LETTERS: &[u8; 22] = b"23456789CFHJKMNPRTVWXY";
/// 22^8 is 55 thousand million: see `docs/security/televisions.md` for what guessing costs.
pub const CODE_LENGTH: usize = 8;

/// Waiting at once: some 300 bytes each.
const MOST: usize = 10_000;
/// Behind one address, and behind a block of neighbours.
const MOST_PER_NETWORK: usize = 20;
const MOST_PER_BLOCK: usize = 200;
/// They ask every 5 seconds. When room is short, a silent one loses its place.
const SILENCE: i64 = 30;

type Hash = [u8; 32];

struct Waiting {
    code: Hash,
    network: u64,
    block: u64,
    since: i64,
    seen: i64,
    /// Somebody is connecting it right now.
    is_taken: bool,
}

#[derive(Default)]
struct Table {
    /// By the hash of the secret.
    waiting: HashMap<Hash, Waiting>,
    /// From the hash of a code to the one of the secret.
    codes: HashMap<Hash, Hash>,
    /// When the places were last looked through.
    swept: i64,
}

impl Table {
    fn keep(&mut self, keep: impl Fn(&Waiting) -> bool) {
        // One that is being connected is let go by whoever connects it.
        self.waiting.retain(|_, waiting| waiting.is_taken || keep(waiting));
        self.codes.retain(|_, secret| self.waiting.contains_key(secret));
        if self.waiting.capacity() > 4 * self.waiting.len().max(64) {
            self.waiting.shrink_to_fit();
            self.codes.shrink_to_fit();
        }
    }
}

/// What the owner is told about a television before he connects it.
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub since: i64,
    /// Behind the same address as the person who typed the code.
    pub is_near: bool,
}

pub struct Codes {
    /// Of this run only: the hash of a code says nothing without it.
    seed: [u8; 32],
    networks: RandomState,
    table: Mutex<Table>,
}

impl Default for Codes {
    fn default() -> Self {
        Self { seed: random_bytes(), networks: RandomState::new(), table: Mutex::default() }
    }
}

fn random_code() -> String {
    let mut code = String::new();
    while code.len() < CODE_LENGTH {
        // 242 is the last multiple of 22: every letter has the same chance.
        for byte in random_bytes::<16>().into_iter().filter(|byte| *byte < 242) {
            if code.len() < CODE_LENGTH {
                code.push(char::from(LETTERS[usize::from(byte) % LETTERS.len()]));
            }
        }
    }
    code
}

/// What a person typed, as it was shown: capitals, no space nor hyphen, and the letters
/// that no code has taken for the one they look like. `None`: no code looks like this.
pub fn read_code(typed: &str) -> Option<String> {
    let mut code = String::new();
    for c in typed.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '.' | '_')) {
        let c = match c.to_ascii_uppercase() {
            'Z' => '2',
            'S' => '5',
            'G' => '6',
            'B' => '8',
            'U' => 'V',
            other => other,
        };
        if code.len() == CODE_LENGTH || !c.is_ascii() || !LETTERS.contains(&(c as u8)) {
            return None;
        }
        code.push(c);
    }
    (code.len() == CODE_LENGTH).then_some(code)
}

impl Codes {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn hash(&self, code: &str) -> Hash {
        Sha256::new().chain_update(self.seed).chain_update(code).finalize().into()
    }

    /// A code for a new television. `None` when too many wait there, or everywhere.
    pub fn open(&self, secret: Hash, (network, block): (&str, &str), now: i64) -> Option<String> {
        let (network, block) = (self.networks.hash_one(network), self.networks.hash_one(block));
        let mut table = self.table();
        // Once a second at most: a flood must not make each refusal cost a full reading.
        if now != table.swept {
            table.swept = now;
            table.keep(|waiting| now - waiting.since < CODE_SECONDS);
            if table.waiting.len() >= MOST {
                table.keep(|waiting| now - waiting.seen <= SILENCE);
            }
        }
        if table.waiting.len() >= MOST {
            return None;
        }
        let (mut behind_network, mut behind_block) = (0, 0);
        for waiting in table.waiting.values() {
            behind_network += usize::from(waiting.network == network);
            behind_block += usize::from(waiting.block == block);
        }
        if behind_network >= MOST_PER_NETWORK || behind_block >= MOST_PER_BLOCK {
            return None;
        }
        let (text, code) = loop {
            let text = random_code();
            let code = self.hash(&text);
            if !table.codes.contains_key(&code) {
                break (text, code);
            }
        };
        table.codes.insert(code, secret);
        let waiting = Waiting { code, network, block, since: now, seen: now, is_taken: false };
        table.waiting.insert(secret, waiting);
        Some(text)
    }

    /// Is this television still waiting, with a code that is good?
    pub fn is_waiting(&self, secret: &Hash, now: i64) -> bool {
        let mut table = self.table();
        let Some(waiting) = table.waiting.get_mut(secret) else { return false };
        waiting.seen = now;
        waiting.is_taken || now - waiting.since < CODE_SECONDS
    }

    /// Changes nothing: the owner has not confirmed yet.
    pub fn find(&self, code: &str, network: &str, now: i64) -> Option<Found> {
        let (code, network) = (self.hash(code), self.networks.hash_one(network));
        let table = self.table();
        let waiting = table.waiting.get(table.codes.get(&code)?)?;
        let is_good = !waiting.is_taken && now - waiting.since < CODE_SECONDS;
        is_good.then_some(Found { since: waiting.since, is_near: waiting.network == network })
    }

    /// Takes the code for one person: from here on nobody else finds it. It is over once
    /// `done`; dropped before that, it can be typed again.
    pub fn take(&self, code: &str, now: i64) -> Option<Taken<'_>> {
        let code = self.hash(code);
        let mut table = self.table();
        let secret = *table.codes.get(&code)?;
        let waiting = table.waiting.get_mut(&secret)?;
        if waiting.is_taken || now - waiting.since >= CODE_SECONDS {
            return None;
        }
        waiting.is_taken = true;
        Some(Taken { codes: self, secret })
    }

    /// Forgets the codes that ran out.
    pub fn sweep(&self, now: i64) {
        self.table().keep(|waiting| now - waiting.since < CODE_SECONDS);
    }

    pub fn count(&self) -> usize {
        self.table().waiting.len()
    }
}

pub struct Taken<'a> {
    codes: &'a Codes,
    /// Hash of the secret of the television.
    pub secret: Hash,
}

impl Taken<'_> {
    pub fn done(self) {
        let mut table = self.codes.table();
        if let Some(waiting) = table.waiting.remove(&self.secret) {
            table.codes.remove(&waiting.code);
        }
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        // After `done` there is nothing left to give back.
        if let Some(waiting) = self.codes.table().waiting.get_mut(&self.secret) {
            waiting.is_taken = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: (&str, &str) = ("192.0.2.1", "192.0.2.0");

    fn open(codes: &Codes, number: u32, place: (&str, &str), now: i64) -> Option<String> {
        codes.open(secret(number), place, now)
    }

    fn secret(number: u32) -> Hash {
        Sha256::digest(number.to_le_bytes()).into()
    }

    #[test]
    fn a_code_has_only_letters_that_are_not_confused() {
        let mut seen = [0u32; 256];
        for _ in 0..5_000 {
            let code = random_code();
            assert_eq!(read_code(&code).as_deref(), Some(code.as_str()));
            code.bytes().for_each(|b| seen[usize::from(b)] += 1);
        }
        for letter in LETTERS {
            // 1,818 expected for each: no letter is favoured.
            assert!((1_500..2_150).contains(&seen[usize::from(*letter)]), "{letter}");
        }
        assert_eq!(seen.iter().sum::<u32>(), 40_000);
        for confused in "0OQD1IL".chars() {
            assert!(read_code(&format!("2222222{confused}")).is_none());
        }
        assert_eq!(read_code(" c2zs-gbu8 ").as_deref(), Some("C22568V8"));
        for wrong in ["", "2222222", "222222222", "2222222é", "2222/222", "22222222\u{202e}"] {
            assert!(read_code(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn a_code_is_good_for_ten_minutes_and_once() {
        let codes = Codes::default();
        let code = open(&codes, 1, HOME, 0).unwrap();
        let found = codes.find(&code, HOME.0, 599).unwrap();
        assert_eq!(found, Found { since: 0, is_near: true });
        assert!(!codes.find(&code, "198.51.100.1", 5).unwrap().is_near);
        assert!(codes.is_waiting(&secret(1), 599) && !codes.is_waiting(&secret(1), 600));
        assert!(codes.find(&code, HOME.0, 600).is_none() && codes.take(&code, 600).is_none());

        let taken = codes.take(&code, 10).unwrap();
        assert_eq!(taken.secret, secret(1));
        assert!(codes.take(&code, 10).is_none() && codes.find(&code, HOME.0, 10).is_none());
        // It could not be connected: the same code can be typed again.
        drop(taken);
        codes.take(&code, 10).unwrap().done();
        assert!(codes.take(&code, 10).is_none() && !codes.is_waiting(&secret(1), 10));
        assert_eq!((codes.count(), codes.table().codes.len()), (0, 0));
    }

    #[test]
    fn many_who_take_one_code_get_it_once() {
        let codes = Codes::default();
        for round in 0..200 {
            let code = open(&codes, round, HOME, 0).unwrap();
            let won: usize = std::thread::scope(|scope| {
                let take = || codes.take(&code, 1).map(Taken::done).map_or(0, |()| 1);
                let all: Vec<_> = (0..4).map(|_| scope.spawn(take)).collect();
                all.into_iter().map(|one| one.join().unwrap()).sum()
            });
            assert_eq!(won, 1);
        }
    }

    #[test]
    fn a_flood_has_a_bound_and_leaves_room() {
        let codes = Codes::default();
        let accepted = |from: u32, place: &dyn Fn(u32) -> (String, String), now| {
            let ask = |i: &u32| {
                let (network, block) = place(*i);
                open(&codes, *i, (&network, &block), now).is_some()
            };
            (from..from + 12_000).filter(ask).count()
        };
        // One address, then the addresses of one block, then every block.
        assert_eq!(accepted(0, &|_| ("a".into(), "a".into()), 0), MOST_PER_NETWORK);
        assert_eq!(accepted(20_000, &|i| (i.to_string(), "b".into()), 0), MOST_PER_BLOCK);
        let left = MOST - MOST_PER_NETWORK - MOST_PER_BLOCK;
        assert_eq!(accepted(40_000, &|i| (i.to_string(), i.to_string()), 0), left);
        assert_eq!(codes.count(), MOST);
        // The shop that is really there keeps asking, and stays.
        assert!(codes.is_waiting(&secret(40_000), 20));
        assert!(open(&codes, 90_000, HOME, 25).is_none());
        assert!(open(&codes, 90_000, HOME, 45).is_some());
        assert_eq!(codes.count(), 2);
        assert!(codes.is_waiting(&secret(40_000), 45));
        codes.sweep(700);
        assert_eq!(codes.count(), 0);
        assert!(codes.table().waiting.capacity() < 1_000);
    }
}
