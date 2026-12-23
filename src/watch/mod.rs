//! `warte watch`: block until a PR's or branch's CI changes, then exit
//! (REQ-WATCH-001/002, DD-WATCH-001).
//!
//! What is watched is the set of the PR's workflow runs and whether each is
//! queued or running, as the ground station's latest snapshot shows it. The
//! cursor is that state: `<status>.<digest>`. The server keeps no event log,
//! so a caller that resumes with `--since` cannot miss a change however long
//! it was away; changes inside one snapshot interval (a minute) are not seen,
//! which is the resolution of the telemetry itself.

use crate::hub::model::Snapshot;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The server holds a request at most this long; the CLI chains requests.
pub const MAX_HOLD_S: u64 = 900;
pub const DEFAULT_HOLD_S: u64 = 300;
/// Held requests at once, in total and per client. A held request costs a
/// channel receiver and a timer, so the total is generous; the per-client cap
/// keeps one caller from taking all of it and locking everyone else out.
pub const MAX_WATCHERS: usize = 1024;
pub const MAX_WATCHERS_PER_CLIENT: usize = 8;
/// Exit code of `warte watch` when the timeout passes with no change.
pub const EXIT_TIMEOUT: i32 = 3;

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Queued,
    Running,
}

/// The CI state of one PR or branch.
#[derive(Debug, PartialEq)]
pub struct Picture {
    /// `running`, `queued`, `running+queued`, `not_queued` or `unknown`,
    /// with the same meaning as the ground station's `/api/eta`.
    pub status: &'static str,
    pub runs: BTreeMap<u64, RunState>,
    pub queued_complete: bool,
}

/// The PR's (or branch's) runs, matched exactly as `/api/eta` matches them.
/// A run with one job running and others queued counts as running.
pub fn picture(
    s: &Snapshot,
    org: &str,
    repo: &str,
    pr: Option<u32>,
    branch: Option<&str>,
) -> Picture {
    let full = format!("{org}/{repo}");
    let hit = |p: Option<u32>, b: &str| match (pr, branch) {
        (Some(n), _) => p == Some(n),
        (None, Some(br)) => b == br,
        (None, None) => false,
    };
    let mut runs = BTreeMap::new();
    let q = s.queue.as_ref();
    if let Some(q) = q {
        for e in q
            .queued
            .iter()
            .filter(|e| e.repo == repo && hit(e.pr, &e.branch))
        {
            runs.insert(e.run_id, RunState::Queued);
        }
        for j in q
            .hosted
            .iter()
            .filter(|j| j.status == "in_progress" && j.repo == full && hit(j.pr, &j.branch))
        {
            runs.insert(j.run_id, RunState::Running);
        }
    }
    for c in s
        .runners
        .iter()
        .filter(|r| r.local_busy)
        .filter_map(|r| r.ctx.as_ref())
        .filter(|c| c.repo == full && hit(c.pr, &c.branch))
    {
        runs.insert(c.run_id, RunState::Running);
    }
    let complete = q.map(|q| q.queued_complete).unwrap_or(false);
    let running = runs.values().any(|s| *s == RunState::Running);
    let queued = runs.values().any(|s| *s == RunState::Queued);
    let status = match (running, queued) {
        (true, true) => "running+queued",
        (true, false) => "running",
        (false, true) => "queued",
        (false, false) if complete => "not_queued",
        (false, false) => "unknown",
    };
    Picture {
        status,
        runs,
        queued_complete: complete,
    }
}

impl Picture {
    pub fn cursor(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.status);
        for (id, st) in &self.runs {
            h.update(format!(";{id}:{st:?}"));
        }
        // `+` would read as a space in a hand-written query string
        format!(
            "{}.{}",
            self.status.replace('+', "-"),
            &hex::encode(h.finalize())[..16]
        )
    }
}

/// A cursor from a caller: `<status>.<16 hex>`, URL-safe (`running-queued`). Anything else is rejected,
/// not compared, so a typo cannot read as "changed" forever.
pub fn valid_cursor(c: &str) -> bool {
    let Some((status, digest)) = c.split_once('.') else {
        return false;
    };
    [
        "running",
        "queued",
        "running-queued",
        "not_queued",
        "unknown",
    ]
    .contains(&status)
        && digest.len() == 16
        && digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(Serialize, Debug)]
pub struct Run {
    pub run_id: u64,
    pub state: RunState,
}

#[derive(Serialize, Debug)]
pub struct AsOf {
    pub taken_at: i64,
    pub age_s: i64,
}

#[derive(Serialize, Debug)]
pub struct Answer {
    /// False: the hold timed out with no change.
    pub changed: bool,
    /// The status the caller's cursor described.
    pub from: String,
    pub status: &'static str,
    /// Pass back as `since` to continue from here.
    pub cursor: String,
    pub runs: Vec<Run>,
    /// False: the queue scan was incomplete, so a run missing from `runs`
    /// may still be queued. A run that disappeared has finished or is unseen.
    pub queued_complete: bool,
    pub as_of: AsOf,
}

pub fn answer(p: &Picture, since: &str, received_at: i64, taken_at: i64, now: i64) -> Answer {
    let cursor = p.cursor();
    Answer {
        changed: cursor != since,
        from: since
            .split('.')
            .next()
            .unwrap_or_default()
            .replace('-', "+"),
        status: p.status,
        cursor,
        runs: p
            .runs
            .iter()
            .map(|(id, st)| Run {
                run_id: *id,
                state: *st,
            })
            .collect(),
        queued_complete: p.queued_complete,
        as_of: AsOf {
            taken_at,
            age_s: (now - received_at).max(0),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_are_validated_not_trusted() {
        let p = Picture {
            status: "queued",
            runs: [(7, RunState::Queued)].into(),
            queued_complete: true,
        };
        assert!(valid_cursor(&p.cursor()));
        let both = Picture {
            status: "running+queued",
            runs: [(7, RunState::Running), (8, RunState::Queued)].into(),
            queued_complete: true,
        };
        let c = both.cursor();
        assert!(valid_cursor(&c) && !c.contains('+'), "URL-safe: {c}");
        assert_eq!(answer(&both, &c, 0, 0, 0).from, "running+queued");
        for bad in [
            "",
            "queued",
            "queued.",
            "done.0123456789abcdef",
            "queued.0123456789ABCDEF",
            "queued.0123456789abcde",
            "queued.0123456789abcdefg",
        ] {
            assert!(!valid_cursor(bad), "{bad}");
        }
    }

    #[test]
    fn one_client_cannot_take_every_slot() {
        use std::net::IpAddr;
        let slots = Slots::default();
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        let held: Vec<_> = (0..MAX_WATCHERS_PER_CLIENT)
            .map(|_| slots.take(a).ok().unwrap())
            .collect();
        assert!(matches!(slots.take(a), Err(true)), "a is at its cap");
        assert!(slots.take(b).is_ok(), "b still gets in");
        drop(held);
        assert!(slots.take(a).is_ok(), "slots come back on drop");
    }

    #[test]
    fn the_client_behind_the_proxy_is_the_forwarded_one_only_from_loopback() {
        let lo = Some("127.0.0.1".parse().unwrap());
        let lan = Some("192.0.2.9".parse().unwrap());
        assert_eq!(client_of(lo, Some("192.0.2.7")).to_string(), "192.0.2.7");
        assert_eq!(
            client_of(lo, Some("198.51.100.1, 192.0.2.7")).to_string(),
            "192.0.2.7"
        );
        assert_eq!(client_of(lo, Some("junk")).to_string(), "127.0.0.1");
        // a direct client cannot pick its own key
        assert_eq!(client_of(lan, Some("192.0.2.7")).to_string(), "192.0.2.9");
        // one IPv6 host is one /64, however many addresses it uses
        // the owner of a wall display reads the whole address (REQ-DISPLAY-001)
        let whole = address_of(lo, Some("198.51.100.1, 2001:db8:1:2::5")).unwrap();
        assert_eq!(whole.to_string(), "2001:db8:1:2::5");
        let v6 = |a: &str| client_of(Some(a.parse().unwrap()), None);
        assert_eq!(v6("2001:db8:1:2::1"), v6("2001:db8:1:2:ffff::9"));
        assert_ne!(v6("2001:db8:1:2::1"), v6("2001:db8:1:3::1"));
        assert_eq!(v6("::ffff:192.0.2.9").to_string(), "192.0.2.9");
        assert_eq!(
            client_of(lo, Some("2001:db8:1:2::5")),
            v6("2001:db8:1:2::77")
        );
    }

    #[test]
    fn the_cursor_changes_with_the_runs_not_only_the_status() {
        let a = Picture {
            status: "running",
            runs: [(1, RunState::Running)].into(),
            queued_complete: true,
        };
        let b = Picture {
            status: "running",
            runs: [(2, RunState::Running)].into(),
            queued_complete: true,
        };
        assert_ne!(a.cursor(), b.cursor(), "run 1 finished, run 2 started");
        assert_eq!(a.cursor(), a.cursor());
    }
}

/// Who is asking: the TCP peer, or, when the peer is the local reverse proxy
/// (loopback), the address it forwarded. Caddy writes `X-Forwarded-For`
/// itself and does not pass a client's own value through untrusted, so the
/// last entry is the client it saw.
///
/// The key is normalized: an IPv6 client is its /64 (one host holds a whole
/// /64, so per-address keys would not cap it), and an IPv4-mapped address is
/// its IPv4 address.
pub fn client_of(peer: Option<std::net::IpAddr>, xff: Option<&str>) -> std::net::IpAddr {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let ip = address_of(peer, xff).unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1))),
        },
        v4 => v4,
    }
}

/// The whole address behind [`client_of`], for a person to read.
pub fn address_of(peer: Option<std::net::IpAddr>, xff: Option<&str>) -> Option<std::net::IpAddr> {
    let p = peer?;
    Some(
        match p.is_loopback() {
            true => xff
                .and_then(|v| v.rsplit(',').next())
                .and_then(|v| v.trim().parse::<std::net::IpAddr>().ok())
                .unwrap_or(p),
            false => p,
        }
        .to_canonical(),
    )
}

/// Counts held requests per client, per server; a [`Slot`] gives its place
/// back on drop.
#[derive(Default)]
pub struct Slots {
    held: std::sync::Mutex<std::collections::HashMap<std::net::IpAddr, usize>>,
}

pub struct Slot<'a> {
    slots: &'a Slots,
    client: std::net::IpAddr,
}

impl Slots {
    /// `Err(true)` when the client already holds [`MAX_WATCHERS_PER_CLIENT`],
    /// `Err(false)` when [`MAX_WATCHERS`] are held in total.
    pub fn take(&self, client: std::net::IpAddr) -> Result<Slot<'_>, bool> {
        let mut m = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if m.values().sum::<usize>() >= MAX_WATCHERS {
            return Err(false);
        }
        let n = m.entry(client).or_default();
        if *n >= MAX_WATCHERS_PER_CLIENT {
            return Err(true);
        }
        *n += 1;
        Ok(Slot {
            slots: self,
            client,
        })
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut m = self.slots.held.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = m.get_mut(&self.client) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.client);
            }
        }
    }
}

/// The CLI side: chain long-polls until a change or the overall timeout.
pub mod client {
    use std::time::{Duration, Instant};

    /// Prints the final answer as JSON and returns the exit code: 0 on a
    /// change, [`super::EXIT_TIMEOUT`] when `timeout_s` passes without one.
    #[allow(clippy::too_many_arguments)] // the command's own arguments
    pub async fn run(
        base: &str,
        repo: &str,
        pr: Option<u32>,
        branch: Option<&str>,
        mut since: Option<String>,
        timeout_s: u64,
        ca_cert: Option<&std::path::Path>,
        bearer: Option<&str>,
    ) -> anyhow::Result<i32> {
        let mut http = crate::tls::http();
        if let Some(p) = ca_cert {
            let bad = |e: &dyn std::fmt::Display| anyhow::anyhow!("--ca-cert {}: {e}", p.display());
            let pem = std::fs::read(p).map_err(|e| bad(&e))?;
            let certs = reqwest::Certificate::from_pem_bundle(&pem).map_err(|e| bad(&e))?;
            if certs.is_empty() {
                return Err(bad(&"no PEM certificate in the file"));
            }
            for c in certs {
                http = http.add_root_certificate(c);
            }
        }
        let http = http.build()?;
        let deadline = Instant::now() + Duration::from_secs(timeout_s);
        let mut said = false;
        loop {
            let left = deadline.saturating_duration_since(Instant::now()).as_secs();
            let hold = left.min(super::MAX_HOLD_S);
            let mut query: Vec<(&str, String)> =
                vec![("repo", repo.into()), ("timeout", hold.to_string())];
            if let Some(n) = pr {
                query.push(("pr", n.to_string()));
            }
            if let Some(b) = branch {
                query.push(("branch", b.into()));
            }
            if let Some(c) = &since {
                query.push(("since", c.clone()));
            }
            let mut req = http
                .get(format!("{base}/api/watch"))
                .query(&query)
                .timeout(Duration::from_secs(hold + 30));
            if let Some(t) = bearer {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await?;
            let status = resp.status();
            let body = resp.text().await?;
            if !status.is_success() {
                anyhow::bail!("{base}/api/watch: {status}: {}", body.trim());
            }
            let v: serde_json::Value = serde_json::from_str(&body)?;
            if let Some(why) = crate::auth::not_accepted(bearer.is_some(), &v).filter(|_| !said) {
                said = true;
                eprintln!("warte watch: {why}");
            }
            let changed = v["changed"].as_bool().unwrap_or(false);
            if changed || hold == 0 || Instant::now() >= deadline {
                println!("{}", serde_json::to_string(&v)?);
                return Ok(if changed { 0 } else { super::EXIT_TIMEOUT });
            }
            // carry the baseline forward: a change between two holds is still seen
            since = v["cursor"].as_str().map(String::from);
        }
    }
}
