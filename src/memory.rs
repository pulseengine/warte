//! What warte holds in memory, for `/api/health` (REQ-MEM-001).
//!
//! The process's resident set comes from `/proc/self/status` on Linux and is
//! absent elsewhere. Each long-lived store reports how many entries it holds,
//! so a store that grows shows up as a rising count next to a rising RSS.

use serde::Serialize;
use std::collections::BTreeMap;

/// The process's memory as Linux reports it, in KiB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Process {
    /// Resident set now (VmRSS).
    pub rss_kib: u64,
    /// The highest resident set so far (VmHWM).
    pub hwm_kib: u64,
    /// Anonymous memory, mostly the heap (RssAnon).
    pub anon_kib: u64,
}

/// The memory section of `/api/health`.
#[derive(Debug, Clone, Serialize)]
pub struct Memory {
    /// None where `/proc/self/status` is not available (not Linux).
    pub process: Option<Process>,
    /// Entries each long-lived store holds, by name.
    pub stores: BTreeMap<&'static str, u64>,
}

/// Parse the KiB fields of a `/proc/<pid>/status` text.
pub fn parse_status(text: &str) -> Option<Process> {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
    };
    Some(Process {
        rss_kib: field("VmRSS:")?,
        hwm_kib: field("VmHWM:")?,
        anon_kib: field("RssAnon:")?,
    })
}

/// This process's memory, where the platform reports it.
pub fn process() -> Option<Process> {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .as_deref()
        .and_then(parse_status)
}

/// The memory section for the running server.
pub fn collect(state: &crate::server::AppState) -> Memory {
    let mut stores = BTreeMap::new();
    if let Some(h) = &state.hub {
        for (name, n) in h.held() {
            stores.insert(name, n);
        }
    }
    if let Some(m) = &state.machines {
        stores.insert("machines_reports", m.held() as u64);
    }
    if let Some(n) = &state.north_star {
        stores.insert("north_star_observations", n.store.len() as u64);
    }
    if let Some(t) = &state.triage {
        let (q, d, s) = t.held();
        stores.insert("triage_queue", q as u64);
        stores.insert("triage_done", d as u64);
        stores.insert("triage_seen_keys", s as u64);
    }
    if let Some(l) = &state.login {
        let (s, p) = l.held();
        stores.insert("login_sessions", s as u64);
        stores.insert("login_pending", p as u64);
    }
    stores.insert(
        "github_cache_bytes",
        crate::ghsource::ETAG_BYTES_ALL.load(std::sync::atomic::Ordering::Relaxed),
    );
    Memory {
        process: process(),
        stores,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_fields_are_read_in_kib() {
        let t = "Name:\twarte\nVmHWM:\t  679936 kB\nVmRSS:\t  567296 kB\nRssAnon:\t  545792 kB\nRssFile:\t   21504 kB\n";
        assert_eq!(
            parse_status(t),
            Some(Process {
                rss_kib: 567296,
                hwm_kib: 679936,
                anon_kib: 545792
            })
        );
        assert_eq!(parse_status("Name:\twarte\nVmRSS:\t1 kB\n"), None);
    }
}
