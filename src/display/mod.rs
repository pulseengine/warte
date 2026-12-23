//! The wall display's own sign-in (REQ-DISPLAY-001). The display shows a
//! code, the owner enters it in a signed-in warte, sees which device asked,
//! and confirms. The display then holds a cookie that opens the airport's
//! data and nothing else, ends by itself and can be withdrawn on its own.

pub mod routes;

use sha2::Digest;
use std::sync::Mutex;

/// The only reads a display's cookie opens.
pub const READS: &[&str] = &["/api/airport"];
/// Writes that need no login: a display asks, then collects its cookie with
/// the key only it holds. Both handlers check the origin.
pub const OPEN_WRITES: [&str; 2] = ["/api/display/ask", "/api/display/claim"];

pub(crate) const COOKIE: &str = "warte_display";
pub(crate) const ASK_COOKIE: &str = "warte_display_ask";
/// A code is good for this long and for one display.
pub const CODE_S: i64 = 300;
/// A display has this much longer to collect its cookie after the yes.
pub const COLLECT_S: i64 = 60;
/// Displays asking at once, and from one address.
pub const ASKING_MAX: usize = 20;
pub const PER_ADDRESS: usize = 4;
/// Wrong codes within [`CODE_S`] before none is looked at for that long.
pub const WRONG_MAX: usize = 5;
/// How long a display stays signed in.
pub const DAYS: i64 = 90;
/// The owner is told this long before a display's sign-in ends.
pub const NOTE_S: i64 = 7 * 86_400;
/// `last_seen` is written at most this often.
const SEEN_S: i64 = 3600;
/// No vowels and nothing that reads as something else on a wall.
const LETTERS: &[u8] = b"BCDFGHJKMNPQRTVWXY346789";

/// Set on a request that a signed-in display made.
#[derive(Debug, Clone, Copy)]
pub struct Shown;

struct Asking {
    /// Names this request in the owner's yes, and later the display.
    id: String,
    code: String,
    key_hash: String,
    /// The address limits count by, and the one the owner sees.
    client: String,
    from: String,
    at: i64,
    /// The owner entered this code: nobody else's ask pushes it out.
    looked: bool,
    /// The display's name and who confirmed it.
    confirmed: Option<(String, String)>,
}

/// What the owner sees before confirming.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Look {
    /// What the yes names, so it means the device the owner saw.
    pub id: String,
    pub from: String,
    pub asked_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum No {
    /// Wrong, used or too old: one answer for all three.
    Code,
    /// Too many wrong codes, or too many displays asking.
    Many,
    Store,
}

#[derive(Debug, PartialEq)]
pub enum Claim {
    /// Not yet; the code to show, also after the page was loaded again.
    Waiting(String),
    Gone,
    Store,
    SignedIn(String),
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Display {
    pub id: String,
    pub name: String,
    pub address: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_seen: Option<i64>,
}

pub struct Displays {
    pool: sqlx::SqlitePool,
    asking: Mutex<Vec<Asking>>,
    wrong: Mutex<Wrong>,
}

#[derive(Default)]
struct Wrong {
    at: Vec<i64>,
    locked_until: i64,
}

fn hash(key: &str) -> String {
    hex::encode(sha2::Sha256::digest(key.as_bytes()))
}

fn random_key() -> String {
    use rand::RngCore;
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

fn random_code() -> String {
    use rand::Rng;
    let mut r = rand::rngs::OsRng;
    (0..8)
        .map(|_| LETTERS[r.gen_range(0..LETTERS.len())] as char)
        .collect()
}

/// A code as typed: case, spaces and dashes do not matter.
fn typed(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

impl Displays {
    pub fn new(pool: sqlx::SqlitePool) -> Self {
        Displays {
            pool,
            asking: Default::default(),
            wrong: Default::default(),
        }
    }

    /// A display asks: the code to show and the key only it holds. `own` is
    /// the key it held before; its earlier request ends. When all places are
    /// taken, the longest waiting one of the address with the most goes.
    pub fn ask(
        &self,
        client: &str,
        from: &str,
        own: Option<&str>,
        now: i64,
    ) -> Result<(String, String), No> {
        let own = own.map(hash);
        let mut a = self.asking.lock().unwrap_or_else(|e| e.into_inner());
        a.retain(|x| fresh(x, now) && Some(&x.key_hash) != own.as_ref());
        let of = |a: &[Asking], c: &str| a.iter().filter(|x| x.client == c).count();
        if of(&a, client) >= PER_ADDRESS {
            return Err(No::Many);
        }
        if a.len() >= ASKING_MAX {
            let Some(i) = (0..a.len())
                .filter(|i| !a[*i].looked)
                .max_by_key(|i| (of(&a, &a[*i].client), now - a[*i].at))
            else {
                return Err(No::Many);
            };
            a.remove(i);
        }
        let (code, key) = (random_code(), random_key());
        a.push(Asking {
            id: random_key(),
            code: code.clone(),
            key_hash: hash(&key),
            client: client.into(),
            from: from.into(),
            at: now,
            looked: false,
            confirmed: None,
        });
        Ok((code, key))
    }

    /// Which display shows this code.
    pub fn look(&self, code: &str, now: i64) -> Result<Look, No> {
        let mut wrong = self.wrong.lock().unwrap_or_else(|e| e.into_inner());
        if now < wrong.locked_until {
            return Err(No::Many);
        }
        wrong.at.retain(|t| now - t < CODE_S);
        let code = typed(code);
        let mut a = self.asking.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(x) = a
            .iter_mut()
            .find(|x| fresh(x, now) && x.confirmed.is_none() && x.code == code)
        {
            x.looked = true;
            return Ok(x.look());
        }
        wrong.at.push(now);
        if wrong.at.len() >= WRONG_MAX {
            wrong.at.clear();
            wrong.locked_until = now + CODE_S;
        }
        Err(No::Code)
    }

    /// The owner says yes to the display they looked at. A second yes to the
    /// same one changes nothing.
    pub fn confirm(&self, id: &str, name: &str, by: &str, now: i64) -> Result<Look, No> {
        let mut a = self.asking.lock().unwrap_or_else(|e| e.into_inner());
        let x = a
            .iter_mut()
            .find(|x| fresh(x, now) && x.looked && x.id == id)
            .ok_or(No::Code)?;
        if x.confirmed.is_none() {
            x.confirmed = Some((name.into(), by.into()));
        }
        Ok(x.look())
    }

    /// The display collects its cookie, once, after the owner's yes.
    pub async fn claim(&self, key: &str, now: i64) -> Claim {
        let h = hash(key);
        let x = {
            let mut a = self.asking.lock().unwrap_or_else(|e| e.into_inner());
            a.retain(|x| fresh(x, now));
            let Some(i) = a.iter().position(|x| x.key_hash == h) else {
                return Claim::Gone;
            };
            if a[i].confirmed.is_none() {
                return Claim::Waiting(a[i].code.clone());
            }
            a.swap_remove(i)
        };
        let Some((name, by)) = x.confirmed else {
            return Claim::Gone;
        };
        let cookie = random_key();
        let r = sqlx::query(
            "INSERT INTO displays (id, key_hash, name, address, signed_in_by, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&x.id)
        .bind(hash(&cookie))
        .bind(&name)
        .bind(&x.from)
        .bind(&by)
        .bind(now)
        .bind(now + DAYS * 86_400)
        .execute(&self.pool)
        .await;
        match r {
            Ok(_) => Claim::SignedIn(cookie),
            Err(e) => {
                tracing::warn!("display sign-in not stored: {e}");
                Claim::Store
            }
        }
    }

    /// Is this the cookie of a display that is signed in now?
    pub async fn signed_in(&self, cookie: &str, now: i64) -> Result<bool, String> {
        let row: Option<(String, Option<i64>)> = sqlx::query_as(
            "SELECT id, last_seen FROM displays WHERE key_hash = ? AND withdrawn_at IS NULL AND expires_at > ?",
        )
        .bind(hash(cookie))
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        let Some((id, seen)) = row else {
            return Ok(false);
        };
        if seen.is_none_or(|t| now - t >= SEEN_S) {
            let _ = sqlx::query("UPDATE displays SET last_seen = ? WHERE id = ?")
                .bind(now)
                .bind(&id)
                .execute(&self.pool)
                .await;
        }
        Ok(true)
    }

    /// The displays signed in now, the next to end first.
    pub async fn list(&self, now: i64) -> Result<Vec<Display>, String> {
        sqlx::query_as(
            "SELECT id, name, address, created_at, expires_at, last_seen FROM displays WHERE withdrawn_at IS NULL AND expires_at > ? ORDER BY expires_at",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())
    }

    /// Names and ends of the sign-ins that end within a week or ended in the
    /// last one, without those signed in again under the same name.
    pub async fn ending(&self, now: i64) -> Result<Vec<(String, i64)>, String> {
        sqlx::query_as(
            "SELECT name, expires_at FROM displays d WHERE withdrawn_at IS NULL AND expires_at BETWEEN ? AND ? \
             AND NOT EXISTS (SELECT 1 FROM displays n WHERE n.name = d.name AND n.withdrawn_at IS NULL AND n.expires_at > ?) \
             ORDER BY expires_at",
        )
        .bind(now - NOTE_S)
        .bind(now + NOTE_S)
        .bind(now + NOTE_S)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())
    }

    /// End one display's sign-in, collected or not; `false` when it had none.
    pub async fn withdraw(&self, id: &str, now: i64) -> Result<bool, String> {
        {
            let mut a = self.asking.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = a.iter().position(|x| x.id == id) {
                a.remove(i);
                return Ok(true);
            }
        }
        sqlx::query("UPDATE displays SET withdrawn_at = ? WHERE id = ? AND withdrawn_at IS NULL")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map(|r| r.rows_affected() > 0)
            .map_err(|e| e.to_string())
    }
}

impl Asking {
    fn look(&self) -> Look {
        Look {
            id: self.id.clone(),
            from: self.from.clone(),
            asked_at: self.at,
        }
    }
}

fn fresh(x: &Asking, now: i64) -> bool {
    // a yes in the last second still reaches the display, which asks every 3 s
    let good = match x.confirmed {
        Some(_) => CODE_S + COLLECT_S,
        None => CODE_S,
    };
    (0..good).contains(&(now - x.at))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn book() -> (tempfile::TempDir, Displays) {
        let d = tempfile::tempdir().unwrap();
        let db = crate::db::Database::connect(&d.path().join("t.db"))
            .await
            .unwrap();
        (d, Displays::new(db.pool().clone()))
    }

    async fn on(b: &Displays, cookie: &str, now: i64) -> bool {
        b.signed_in(cookie, now).await.unwrap()
    }

    fn ask(b: &Displays, from: &str, now: i64) -> Result<(String, String), No> {
        b.ask(from, from, None, now)
    }

    // rivet: verifies REQ-DISPLAY-001
    #[tokio::test]
    async fn a_code_is_good_for_one_display_once_and_five_minutes() {
        let (_d, b) = book().await;
        let (code, key) = ask(&b, "192.0.2.7", 1000).unwrap();
        let waiting = Claim::Waiting(code.clone());
        assert_eq!(b.claim(&key, 1001).await, waiting);
        assert_eq!(b.look(&code, 1000 + CODE_S), Err(No::Code), "too old");
        let shown = format!("{}-{}", &code[..4], code[4..].to_lowercase());
        let l = b.look(&shown, 1002).unwrap();
        assert_eq!((l.from.as_str(), l.asked_at), ("192.0.2.7", 1000));
        assert_eq!(b.claim(&key, 1002).await, waiting, "looking is no yes");
        assert_eq!(
            b.confirm(&l.id, "Hall", "owner", 1000 + CODE_S),
            Err(No::Code),
            "too late"
        );
        b.confirm(&l.id, "Hall", "owner", 1003).unwrap();
        b.confirm(&l.id, "Other", "owner", 1003).unwrap();
        assert_eq!(b.look(&code, 1004), Err(No::Code), "used");
        assert_eq!(b.claim("another key", 1004).await, Claim::Gone);
        let Claim::SignedIn(cookie) = b.claim(&key, 1004).await else {
            panic!("no cookie after the yes")
        };
        assert_eq!(b.claim(&key, 1005).await, Claim::Gone, "collected once");
        let l = b.list(1005).await.unwrap();
        assert_eq!((l.len(), l[0].name.as_str()), (1, "Hall"), "the first yes");
        assert!(on(&b, &cookie, 1005).await);
        assert!(!on(&b, &key, 1005).await, "the asking key opens nothing");
        let stored: Vec<String> = sqlx::query_scalar("SELECT key_hash FROM displays")
            .fetch_all(&b.pool)
            .await
            .unwrap();
        assert_ne!(stored[0], cookie, "only the hash is stored");
        assert!(!on(&b, &stored[0], 1005).await);
        assert!(!on(&b, &cookie, 1004 + DAYS * 86_400).await, "it ends");
    }

    // rivet: verifies REQ-DISPLAY-001
    #[tokio::test]
    async fn the_yes_means_the_device_looked_at_and_no_other() {
        let (_d, b) = book().await;
        let (code, key) = ask(&b, "192.0.2.7", 10).unwrap();
        let (_, other) = ask(&b, "192.0.2.7", 11).unwrap();
        // a yes needs the look before it: the code is no answer to it
        assert_eq!(b.confirm(&code, "Hall", "owner", 12), Err(No::Code));
        let id = b.look(&code, 12).unwrap().id;
        b.confirm(&id, "Hall", "owner", 13).unwrap();
        assert!(matches!(b.claim(&other, 14).await, Claim::Waiting(_)));
        // a mistaken yes is taken back before the display collects it
        assert!(b.withdraw(&id, 14).await.unwrap());
        assert_eq!(b.claim(&key, 15).await, Claim::Gone);
        assert!(b.list(15).await.unwrap().is_empty());
    }

    // rivet: verifies REQ-DISPLAY-001
    #[tokio::test]
    async fn a_yes_in_the_last_second_still_reaches_the_display() {
        let (_d, b) = book().await;
        for (after, collected) in [(COLLECT_S - 1, true), (COLLECT_S, false)] {
            let (code, key) = ask(&b, "192.0.2.7", 10).unwrap();
            let id = b.look(&code, 11).unwrap().id;
            b.confirm(&id, "Hall", "owner", 9 + CODE_S).unwrap();
            let r = b.claim(&key, 10 + CODE_S + after).await;
            assert_eq!(matches!(r, Claim::SignedIn(_)), collected, "{after}");
        }
    }

    // rivet: verifies REQ-DISPLAY-001
    #[tokio::test]
    async fn one_display_is_withdrawn_and_the_other_stays() {
        let (_d, b) = book().await;
        let mut cookies = vec![];
        for from in ["192.0.2.7", "192.0.2.8"] {
            let (code, key) = ask(&b, from, 10).unwrap();
            let id = b.look(&code, 11).unwrap().id;
            b.confirm(&id, from, "owner", 11).unwrap();
            let Claim::SignedIn(c) = b.claim(&key, 12).await else {
                panic!("not signed in")
            };
            cookies.push(c);
        }
        // both end the same day: told a week before and a week after
        let end = 12 + DAYS * 86_400;
        for (now, n) in [
            (end - NOTE_S - 1, 0),
            (end - NOTE_S, 2),
            (end + NOTE_S, 2),
            (end + NOTE_S + 1, 0),
        ] {
            assert_eq!(b.ending(now).await.unwrap().len(), n, "{}", now - end);
        }
        let l = b.list(20).await.unwrap();
        let first = l.iter().find(|d| d.name == "192.0.2.7").unwrap();
        assert!(b.withdraw(&first.id, 21).await.unwrap());
        assert!(!b.withdraw(&first.id, 22).await.unwrap(), "only once");
        assert!(!on(&b, &cookies[0], 22).await);
        assert!(on(&b, &cookies[1], 22).await);
        assert_eq!(b.list(22).await.unwrap().len(), 1);
        assert_eq!(b.ending(end).await.unwrap().len(), 1, "withdrawn: no note");
        b.pool.close().await;
        assert!(b.signed_in(&cookies[1], 22).await.is_err(), "not a no");
    }

    // rivet: verifies REQ-DISPLAY-001
    #[tokio::test]
    async fn guessing_codes_is_limited() {
        let (_d, b) = book().await;
        let (code, _) = ask(&b, "192.0.2.7", 1000).unwrap();
        for i in 0..WRONG_MAX as i64 {
            assert_eq!(b.look("BBBB-BBBB", 1001 + i * 60), Err(No::Code));
        }
        let last = 1001 + (WRONG_MAX as i64 - 1) * 60;
        assert_eq!(b.look(&code, last), Err(No::Many), "even the right one");
        // the whole time from the last wrong one, not from the first
        let (code, _) = ask(&b, "192.0.2.7", last + 100).unwrap();
        assert_eq!(b.look(&code, last + CODE_S - 1), Err(No::Many));
        assert!(b.look(&code, last + CODE_S).is_ok(), "open again");
    }

    // rivet: verifies REQ-DISPLAY-001
    #[tokio::test]
    async fn displays_do_not_push_each_other_out() {
        let (_d, b) = book().await;
        let first = ask(&b, "192.0.2.7", 10).unwrap();
        for _ in 1..PER_ADDRESS {
            ask(&b, "192.0.2.7", 11).unwrap();
        }
        assert_eq!(ask(&b, "192.0.2.7", 12), Err(No::Many));
        assert!(matches!(b.claim(&first.1, 12).await, Claim::Waiting(_)));
        // a display that asks again gives up its own place, nobody else's
        let again = b.ask("192.0.2.7", "a", Some(&first.1), 13).unwrap();
        assert_eq!(b.claim(&first.1, 13).await, Claim::Gone);

        let seen = b.look(&again.0, 13).unwrap();

        // somebody fills the rest: they lose places, a lone display does not
        let lone = ask(&b, "203.0.113.1", 13).unwrap();
        for i in 0..ASKING_MAX {
            let _ = ask(&b, &format!("198.51.100.{}", i / PER_ADDRESS), 14);
        }
        assert!(matches!(b.claim(&lone.1, 15).await, Claim::Waiting(_)));
        assert!(b.asking.lock().unwrap().len() <= ASKING_MAX);
        // the one the owner looked at stays too, whoever asks
        for i in 0..3 * ASKING_MAX {
            let _ = ask(&b, &format!("198.51.100.{i}"), 16);
        }
        assert!(b.confirm(&seen.id, "Hall", "owner", 17).is_ok());
    }
}
