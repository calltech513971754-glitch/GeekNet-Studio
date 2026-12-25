//! Who may come in, and what they may do. Signing in takes a password and a code from an authenticator app,
//! the same way as in GeekNet Studio.

use crate::disk::{hex, now, random, random_bytes, read_json, write_json};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

type Answer<T> = Result<T, &'static str>;

/// Each one may do everything the one before it may.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Preview,
    Musician,
    Engineer,
    Admin,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    salt: String,
    hash: String,
    role: Role,
    #[serde(default)]
    totp: Option<String>,
    #[serde(default)]
    last_step: u64,
    /// How many steps the phone was ahead of this computer the last time.
    #[serde(default)]
    ahead: i64,
    #[serde(default)]
    recovery: Vec<String>,
}

const MAX_USERS: usize = 50;
const RECOVERY_CODES: usize = 8;
const MAX_FAILURES: u32 = 5;
const LOCK: Duration = Duration::from_secs(60);
const TICKET: Duration = Duration::from_secs(600);
const SESSION: Duration = Duration::from_secs(12 * 3600);

fn hash(password: &str, salt: &str) -> String {
    let params = scrypt::Params::new(15, 8, 1, 32).expect("fixed numbers");
    let mut out = [0; 32];
    scrypt::scrypt(password.as_bytes(), salt.as_bytes(), &params, &mut out).expect("fixed length");
    hex(&out)
}

/// Takes the same time wherever the first difference is.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |sum, (a, b)| sum | (a ^ b)) == 0
}

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn to_base32(data: &[u8]) -> String {
    let bits: Vec<u8> = data.iter().flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1)).collect();
    bits.chunks(5).map(|part| ALPHABET[part.iter().fold(0, |sum, bit| sum << 1 | *bit as usize) << (5 - part.len())] as char).collect()
}

fn from_base32(text: &str) -> Vec<u8> {
    let bits: Vec<u8> = text.bytes().filter_map(|byte| ALPHABET.iter().position(|letter| *letter == byte)).flat_map(|value| (0..5).rev().map(move |bit| (value >> bit & 1) as u8)).collect();
    bits.chunks_exact(8).map(|part| part.iter().fold(0, |sum, bit| sum << 1 | bit)).collect()
}

pub fn code_at(secret: &str, step: u64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(&from_base32(secret)).expect("any length is fine");
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let at = (digest[19] & 15) as usize;
    let number = u32::from_be_bytes([digest[at] & 127, digest[at + 1], digest[at + 2], digest[at + 3]]);
    format!("{:06}", number % 1_000_000)
}

/// The step that a code belongs to, and how many steps that is ahead of this computer's clock. The phone's may be half a
/// minute off. This computer's can be hours off: without the internet nobody sets it, and one that had Windows before keeps
/// the local time in it. So a code also counts when it fits the difference that is known.
fn matching_step(secret: &str, code: &str, known: i64) -> Option<(u64, i64)> {
    let code: String = code.chars().filter(|letter| !letter.is_whitespace()).collect();
    let here = now() / 30;
    [0, known].into_iter().flat_map(|ahead| [ahead, ahead - 1, ahead + 1]).map(|ahead| (here.saturating_add_signed(ahead), ahead)).find(|(step, _)| same(&code_at(secret, *step), &code))
}

#[derive(Clone)]
struct Session {
    name: String,
    version: String, // the password's hash: a new password ends the session
    end: Instant,
}

#[derive(Default)]
struct Open {
    tokens: HashMap<String, Session>,
    tickets: HashMap<String, (String, Option<String>, Instant)>,
    failures: HashMap<String, (u32, Instant)>,
}

type Entries = BTreeMap<String, Entry>;
type Seen = Option<(SystemTime, u64)>;

pub struct Users {
    path: PathBuf,
    /// With the time and size of the file they were read from: the command line changes it too.
    entries: Mutex<(Entries, Seen)>,
    hashing: Mutex<()>,
    open: Mutex<Open>,
}

#[derive(Serialize)]
#[serde(tag = "step", rename_all = "lowercase")]
pub enum Next {
    Code { ticket: String },
    Enroll { ticket: String, secret: String, address: String },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct User {
    pub name: String,
    pub role: Role,
}

impl Users {
    pub fn load(folder: &Path) -> std::io::Result<Self> {
        let path = folder.join("users.json");
        let entries = read_json(&path)?.unwrap_or_default();
        let seen = Self::seen(&path);
        Ok(Users { path, entries: Mutex::new((entries, seen)), hashing: Mutex::new(()), open: Default::default() })
    }

    fn seen(path: &Path) -> Seen {
        path.metadata().ok().and_then(|about| Some((about.modified().ok()?, about.len())))
    }

    fn entries(&self) -> MutexGuard<'_, (Entries, Seen)> {
        let mut entries = self.entries.lock().unwrap_or_else(|broken| broken.into_inner());
        let seen = Self::seen(&self.path);
        if seen != entries.1 && let Ok(Some(read)) = read_json(&self.path) {
            *entries = (read, seen);
        }
        entries
    }

    pub fn none(&self) -> bool {
        self.entries().0.is_empty()
    }

    fn change<T>(&self, change: impl FnOnce(&mut Entries) -> Answer<T>) -> Answer<T> {
        let mut entries = self.entries();
        let mut changed = entries.0.clone();
        let result = change(&mut changed)?;
        if !changed.values().any(|entry| entry.role == Role::Admin) {
            return Err("last_admin");
        }
        write_json(&self.path, &changed).map_err(|_| "disk")?;
        *entries = (changed, Self::seen(&self.path));
        Ok(result)
    }

    fn hash(&self, password: &str, salt: &str) -> String {
        let _one = self.hashing.lock().unwrap(); // so that guesses cannot use up the memory
        hash(password, salt)
    }

    pub fn add(&self, name: &str, password: &str, role: Role) -> Answer<()> {
        if !(2..=32).contains(&name.len()) || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte)) {
            return Err("bad_user");
        }
        let (salt, hash) = self.fresh(password)?;
        self.change(|users| {
            if users.keys().any(|other| other.eq_ignore_ascii_case(name)) {
                return Err("user_exists");
            }
            if users.len() >= MAX_USERS {
                return Err("too_many");
            }
            users.insert(name.into(), Entry { salt, hash, role, totp: None, last_step: 0, ahead: 0, recovery: vec![] });
            Ok(())
        })
    }

    fn fresh(&self, password: &str) -> Answer<(String, String)> {
        if password.chars().count() < 10 || password.len() > 200 {
            return Err("short_password");
        }
        let salt = random(16);
        let hash = self.hash(password, &salt);
        Ok((salt, hash))
    }

    /// A new password; whoever forgot the phone too gets a new second step with it.
    pub fn reset(&self, name: &str, password: &str) -> Answer<()> {
        let (salt, hash) = self.fresh(password)?;
        self.change(|users| {
            let entry = users.get_mut(name).ok_or("not_found")?;
            *entry = Entry { salt, hash, role: entry.role, totp: None, last_step: 0, ahead: 0, recovery: vec![] };
            Ok(())
        })
    }

    pub fn set_role(&self, name: &str, role: Role) -> Answer<()> {
        self.change(|users| {
            users.get_mut(name).ok_or("not_found")?.role = role;
            Ok(())
        })
    }

    pub fn remove(&self, name: &str) -> Answer<()> {
        self.change(|users| users.remove(name).map(|_| ()).ok_or("not_found"))
    }

    pub fn list(&self) -> Vec<serde_json::Value> {
        self.entries().0.iter().map(|(name, entry)| serde_json::json!({"name": name, "role": entry.role, "enrolled": entry.totp.is_some()})).collect()
    }

    /// Counts an attempt before checking it, so that guesses at the same time cannot slip through.
    pub fn attempt(&self, keys: &[&str]) -> Answer<()> {
        let mut open = self.open.lock().unwrap();
        open.failures.retain(|_, (_, last)| last.elapsed() < LOCK);
        if keys.iter().any(|key| open.failures.get(*key).is_some_and(|(count, _)| *count >= MAX_FAILURES)) {
            return Err("wait");
        }
        for key in keys {
            let entry = open.failures.entry(key.to_string()).or_insert((0, Instant::now()));
            *entry = (entry.0 + 1, Instant::now());
        }
        Ok(())
    }

    pub fn succeeded(&self, keys: &[&str]) {
        let mut open = self.open.lock().unwrap();
        for key in keys {
            open.failures.remove(*key);
        }
    }

    fn right(&self, name: &str, password: &str) -> bool {
        let entry = self.entries().0.get(name).cloned();
        let (salt, expected) = entry.map_or((String::from("00"), String::new()), |entry| (entry.salt, entry.hash));
        password.len() <= 200 && same(&self.hash(password, &salt), &expected)
    }

    /// address: where it comes from. Wrong guesses from one address do not lock anybody else out.
    pub fn password_step(&self, address: &str, name: &str, password: &str) -> Answer<Next> {
        self.attempt(&[address])?;
        if !self.right(name, password) {
            return Err("bad_login");
        }
        self.succeeded(&[address]);
        let enrolled = self.entries().0.get(name).is_some_and(|entry| entry.totp.is_some());
        let (ticket, secret) = (random(32), (!enrolled).then(|| to_base32(&random_bytes::<20>())));
        let mut open = self.open.lock().unwrap();
        open.tickets.retain(|_, (_, _, end)| *end > Instant::now());
        open.tickets.insert(ticket.clone(), (name.into(), secret.clone(), Instant::now() + TICKET));
        Ok(match secret {
            None => Next::Code { ticket },
            Some(secret) => {
                let address = format!("otpauth://totp/GeekNet%20Recording:{name}?secret={secret}&issuer=GeekNet%20Recording");
                Next::Enroll { ticket, secret, address }
            }
        })
    }

    /// Gives back a session, and the first time also the recovery codes.
    /// time: what the browser says, in seconds since 1970. It counts at the first setup and with a recovery code.
    pub fn code_step(&self, address: &str, ticket: &str, code: &str, time: Option<u64>) -> Answer<(String, String, Vec<String>)> {
        let found = self.open.lock().unwrap().tickets.get(ticket).cloned();
        let (name, secret, _) = found.filter(|(_, _, end)| *end > Instant::now()).ok_or("signed_out")?;
        let key = format!("code:{name}");
        self.attempt(&[address, &key])?;
        let ahead = time.map(|time| (time / 30) as i64 - (now() / 30) as i64);
        let recovery = match secret {
            Some(secret) => self.enroll(&name, &secret, code, ahead.unwrap_or(0))?,
            None => self.check_code(&name, code, ahead).map(|_| vec![])?,
        };
        self.succeeded(&[address, &key]);
        let version = self.entries().0.get(&name).map(|entry| entry.hash.clone()).ok_or("signed_out")?;
        let token = random(32);
        let mut open = self.open.lock().unwrap();
        open.tickets.remove(ticket);
        open.tokens.retain(|_, session| session.end > Instant::now());
        open.tokens.insert(token.clone(), Session { name: name.clone(), version, end: Instant::now() + SESSION });
        Ok((name, token, recovery))
    }

    /// Whoever is here has the secret on the screen, and could make a code for any time. So the browser is believed.
    fn enroll(&self, name: &str, secret: &str, code: &str, ahead: i64) -> Answer<Vec<String>> {
        let (step, ahead) = matching_step(secret, code, ahead).ok_or("bad_code")?;
        let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| format!("{}-{}", random(3), random(3))).collect();
        self.change(|users| {
            let entry = users.get_mut(name).filter(|entry| entry.totp.is_none()).ok_or("bad_code")?;
            (entry.totp, entry.last_step, entry.ahead) = (Some(secret.into()), step, ahead);
            entry.recovery = codes.iter().map(|code| hex(&Sha256::digest(code))).collect();
            Ok(())
        })?;
        Ok(codes)
    }

    /// Every code works once. Whoever comes in with a recovery code is believed what time it is, so the next code fits again.
    fn check_code(&self, name: &str, code: &str, ahead: Option<i64>) -> Answer<()> {
        self.change(|users| {
            let entry = users.get_mut(name).ok_or("bad_code")?;
            let secret = entry.totp.clone().ok_or("bad_code")?;
            if let Some((step, ahead)) = matching_step(&secret, code, entry.ahead) {
                if step <= entry.last_step {
                    return Err("bad_code");
                }
                (entry.last_step, entry.ahead) = (step, ahead);
                return Ok(());
            }
            let digest = hex(&Sha256::digest(code.trim().to_lowercase()));
            let at = entry.recovery.iter().position(|kept| same(kept, &digest)).ok_or("bad_code")?;
            entry.recovery.remove(at);
            entry.ahead = ahead.unwrap_or(entry.ahead);
            Ok(())
        })
    }

    pub fn user(&self, token: &str) -> Option<User> {
        let session = self.open.lock().unwrap().tokens.get(token).filter(|session| session.end > Instant::now()).cloned()?;
        let entries = self.entries();
        let entry = entries.0.get(&session.name).filter(|entry| entry.hash == session.version)?;
        Some(User { name: session.name, role: entry.role })
    }

    /// Someone at an unlocked screen must still know the old one. Other sessions end.
    pub fn change_password(&self, address: &str, token: &str, name: &str, current: &str, new: &str) -> Answer<()> {
        let key = format!("password:{name}");
        self.attempt(&[address, &key])?;
        if !self.right(name, current) {
            return Err("bad_current");
        }
        self.succeeded(&[address, &key]);
        let (salt, hash) = self.fresh(new)?;
        let version = hash.clone();
        self.change(|users| {
            let entry = users.get_mut(name).ok_or("not_found")?;
            (entry.salt, entry.hash) = (salt, hash);
            Ok(())
        })?;
        if let Some(session) = self.open.lock().unwrap().tokens.get_mut(token) {
            session.version = version;
        }
        Ok(())
    }

    pub fn sign_out(&self, token: &str) {
        self.open.lock().unwrap().tokens.remove(token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn users() -> (Users, PathBuf) {
        let folder = std::env::temp_dir().join(format!("geeknet-users-{}", random(6)));
        std::fs::create_dir_all(&folder).unwrap();
        (Users::load(&folder).unwrap(), folder)
    }

    #[test]
    fn codes_follow_the_standard() {
        let secret = to_base32(b"12345678901234567890"); // RFC 6238
        assert_eq!(secret, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!((code_at(&secret, 1), code_at(&secret, 37037036), code_at(&secret, 666666666)), ("287082".into(), "081804".into(), "353130".into()));
    }

    #[test]
    fn signing_in_takes_both_steps_and_a_code_works_once() {
        let (users, folder) = users();
        users.add("dana", "a long password", Role::Admin).unwrap();
        assert_eq!(users.password_step("here", "dana", "wrong password").err(), Some("bad_login"));
        let Next::Enroll { ticket, secret, .. } = users.password_step("here", "dana", "a long password").unwrap() else { panic!() };
        assert_eq!(users.code_step("here", &ticket, "000000", None).err(), Some("bad_code"));
        let code = code_at(&secret, now() / 30);
        let (_, token, recovery) = users.code_step("here", &ticket, &code, None).unwrap();
        assert_eq!(users.user(&token), Some(User { name: "dana".into(), role: Role::Admin }));
        assert_eq!(users.code_step("here", &ticket, &code, None).err(), Some("signed_out"));
        let Next::Code { ticket } = users.password_step("here", "dana", "a long password").unwrap() else { panic!() };
        assert_eq!(users.code_step("here", &ticket, &code, None).err(), Some("bad_code"));
        users.code_step("here", &ticket, &recovery[0], None).unwrap();
        let again = Users::load(&folder).unwrap(); // and after a restart
        let Next::Code { ticket } = again.password_step("here", "dana", "a long password").unwrap() else { panic!() };
        assert_eq!(again.code_step("here", &ticket, &recovery[0], None).err(), Some("bad_code"));
        users.change_password("here", &token, "dana", "a long password", "another password").unwrap();
        assert!(users.user(&token).is_some());
        std::thread::sleep(Duration::from_millis(20));
        again.reset("dana", "a third password").unwrap(); // from the command line, which is another process
        assert!(users.user(&token).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn guessing_is_stopped_and_an_administrator_stays() {
        let (users, folder) = users();
        users.add("dana", "a long password", Role::Admin).unwrap();
        users.add("omar", "a long password", Role::Musician).unwrap();
        assert_eq!(users.add("DANA", "a long password", Role::Admin).err(), Some("user_exists"));
        assert_eq!(users.add("../x", "a long password", Role::Admin).err(), Some("bad_user"));
        assert_eq!(users.remove("dana").err(), Some("last_admin"));
        assert_eq!(users.set_role("dana", Role::Engineer).err(), Some("last_admin"));
        for _ in 0..5 {
            assert_eq!(users.password_step("there", "omar", "x").err(), Some("bad_login"));
        }
        assert_eq!(users.password_step("there", "omar", "a long password").err(), Some("wait"));
        assert!(users.password_step("here", "dana", "a long password").is_ok()); // nobody else is locked out
        std::fs::remove_dir_all(folder).unwrap();
    }
}
