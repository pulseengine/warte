//! `warte probe`: what a machine is and runs, for the ground station
//! (REQ-PROBE-001, DD-PROBE-001..003).
//!
//! This part collects and reports locally (`warte probe report`). Sending
//! goes over QUIC with mutual TLS and relay-sec (DD-TRANSPORT-001) once the
//! probe is enrolled (DD-PROBE-002); agent state comes from hooks the user
//! installs (DD-PROBE-003). Both build on this report.
//!
//! The probe is read-only. From agent processes it reports the agent, pid,
//! start time and working-directory name, never command lines: those can
//! carry prompts and tokens.

pub mod activity;
pub mod bench;
pub mod enroll;
pub mod focus;
pub mod hardware;
pub mod health;
pub mod hooks;
pub mod inventory;
pub mod io;
pub mod pressure;
pub mod send;
pub mod version;

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Agent CLIs and tools whose presence and version the probe reports.
pub const TOOLS: [&str; 6] = ["claude", "copilot", "codex", "vibe", "gh", "varve"];
/// A `--version` that takes longer than this is reported as an error.
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
/// Mounts smaller than this are pseudo or recovery volumes.
const MIN_DISK_BYTES: u64 = 1 << 30;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Report {
    pub probe_version: String,
    pub host: String,
    /// When the report is signed for sending (REQ-PROBE-021).
    pub taken_at: i64,
    /// When collection began; the data is at most `taken_at - collected_at`
    /// older than `taken_at`. Absent from probes before v1.6.83.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collected_at: Option<i64>,
    pub os: Os,
    pub uptime_s: u64,
    pub cpu: Cpu,
    pub memory: Memory,
    pub disks: Vec<Disk>,
    pub tools: Vec<Tool>,
    pub sessions: Vec<Session>,
    /// Disk IO and IO pressure, Linux only (REQ-PROBE-008).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io: Option<io::Io>,
    /// Agent and toolchain inventory (REQ-PROBE-010).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory: Option<inventory::Inventory>,
    /// Pressure, network, temperatures, battery, top processes and system
    /// health (REQ-PROBE-011).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<health::Health>,
    /// Disk health, USB devices and debug probes, GPUs (REQ-PROBE-012).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<hardware::Hardware>,
    /// GB held by agents per volume, while a volume is low; totals only
    /// (REQ-PRESSURE-001).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure: Option<pressure::Held>,
    /// Registered bench devices present or missing (REQ-PROBE-019).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bench: Option<bench::Bench>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Os {
    /// e.g. "macOS 26.0" or "Linux (Debian GNU/Linux 12)".
    pub name: String,
    pub kernel: String,
    pub arch: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Cpu {
    pub ncpu: usize,
    pub load: [f64; 3],
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Memory {
    pub total_mb: u64,
    pub avail_mb: u64,
    pub swap_total_mb: u64,
    pub swap_used_mb: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Disk {
    pub mount: String,
    pub fs: String,
    pub size_gb: f64,
    pub used_gb: f64,
    pub used_pct: f64,
    pub removable: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    /// `None`: not on PATH.
    pub path: Option<String>,
    pub version: Option<String>,
    /// Why there is no version although the tool was found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Session {
    pub agent: String,
    pub pid: u32,
    pub started_at: u64,
    /// The working directory's last component, e.g. the repo.
    pub dir: Option<String>,
    /// What the agent is doing, as a verb from its hook (REQ-PROBE-009).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// Since when (unix seconds) `activity` holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_at: Option<i64>,
}

/// The first `x.y` or `x.y.z` token, without a leading `v`:
/// "2.1.4 (Claude Code)" → "2.1.4", "gh version 2.81.0 (2025-..)" → "2.81.0".
pub fn parse_version(out: &str) -> Option<String> {
    out.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
        .map(|t| t.trim_start_matches('v'))
        .find(|t| {
            let parts: Vec<&str> = t.split('.').collect();
            parts.len() >= 2
                && parts[0].chars().all(|c| c.is_ascii_digit())
                && !parts[0].is_empty()
                && parts[1].chars().next().is_some_and(|c| c.is_ascii_digit())
        })
        .map(String::from)
}

/// Which agent a process is, from its name and command line. Agents that run
/// on node (Copilot CLI, older Claude Code) show as `node`; their script path
/// names them. Only used for matching: the command line is never reported.
pub fn agent_of(name: &str, cmd: &[String]) -> Option<&'static str> {
    let base = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
    let named = |a: &str| base(name) == a;
    for agent in ["claude", "copilot", "codex"] {
        if named(agent) {
            return Some(agent);
        }
    }
    // Mistral Vibe: the native `vibe-rs` TUI and its `vibe-app-server`
    // (Python, renamed with setproctitle), or the `vibe` console script
    const VIBE: [&str; 4] = ["vibe", "vibe-rs", "vibe-app-server", "vibe-acp"];
    let arg0 = cmd.first().map(|s| base(s)).unwrap_or_default();
    if VIBE.contains(&base(name).as_str()) || VIBE.contains(&arg0.as_str()) {
        return Some("vibe");
    }
    if base(name).starts_with("python") {
        let script = cmd.get(1).map(|s| base(s)).unwrap_or_default();
        if VIBE.contains(&script.as_str()) {
            return Some("vibe");
        }
    }
    if base(name).starts_with("node") {
        let script = cmd.get(1).map(String::as_str).unwrap_or_default();
        if script.contains("@anthropic-ai/claude-code") || base(script) == "claude" {
            return Some("claude");
        }
        if script.contains("@github/copilot") || base(script) == "copilot" {
            return Some("copilot");
        }
        if script.contains("@openai/codex") || base(script) == "codex" {
            return Some("codex");
        }
    }
    None
}

pub(crate) fn which(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

async fn tool(name: &str) -> Tool {
    let Some(path) = which(name) else {
        return Tool {
            name: name.into(),
            path: None,
            version: None,
            error: None,
        };
    };
    let run = tokio::process::Command::new(&path)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let (version, error) = match tokio::time::timeout(VERSION_TIMEOUT, run).await {
        Err(_) => (None, Some("--version timed out".into())),
        Ok(Err(e)) => (None, Some(format!("--version: {e}"))),
        Ok(Ok(o)) => {
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            match parse_version(&text) {
                Some(v) => (Some(v), None),
                // e.g. a varve shim outside a pinned project: say so, briefly
                None => (
                    None,
                    Some(format!(
                        "--version exited {}: {}",
                        o.status.code().unwrap_or(-1),
                        text.trim()
                            .lines()
                            .next()
                            .unwrap_or_default()
                            .chars()
                            .take(120)
                            .collect::<String>()
                    )),
                ),
            }
        }
    };
    Tool {
        name: name.into(),
        path: Some(path.display().to_string()),
        version,
        error,
    }
}

/// Collect a report of this machine. `io_prev`: where the previous IO
/// sample is kept, for rates since the last report (REQ-PROBE-008); `None`
/// reports devices and pressure without rates.
pub async fn collect(io_prev: Option<&std::path::Path>) -> Report {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let collected_at = chrono::Utc::now().timestamp();
    // sysinfo blocks: listing processes, and on macOS listing disks has taken
    // 30 s. Off the async threads, so it never stalls the server (or the one
    // thread a test runs on).
    let (sys, la, disks) = tokio::task::spawn_blocking(|| {
        let mut sys = System::new();
        sys.refresh_memory();
        sys.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cmd(UpdateKind::Always)
                .with_cwd(UpdateKind::Always),
        );
        let la = System::load_average();
        (sys, la, disks())
    })
    .await
    .unwrap_or_else(|_| (System::new(), System::load_average(), Vec::new()));
    let mb = |b: u64| b / (1024 * 1024);

    let mut sessions: Vec<Session> = innermost(
        sys.processes()
            .values()
            .filter_map(|p| {
                let cmd: Vec<String> = p
                    .cmd()
                    .iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect();
                agent_of(&p.name().to_string_lossy(), &cmd)
                    .map(|agent| Session {
                        agent: agent.into(),
                        pid: p.pid().as_u32(),
                        started_at: p.start_time(),
                        dir: p
                            .cwd()
                            .and_then(|c| c.file_name())
                            .map(|n| n.to_string_lossy().into_owned()),
                        activity: None,
                        activity_at: None,
                    })
                    .map(|s| (s, p.parent().map(|q| q.as_u32())))
            })
            .collect(),
    );
    sessions.sort_by_key(|s| s.pid);
    if let Some(dir) = activity::dir() {
        let now = chrono::Utc::now().timestamp();
        for s in &mut sessions {
            if let Some((verb, at)) = activity::current(&dir, s.pid, now) {
                s.activity = Some(verb);
                s.activity_at = Some(at);
            }
        }
        let live: Vec<u32> = sessions.iter().map(|s| s.pid).collect();
        activity::sweep(&dir, &live);
    }

    let mut tools = Vec::new();
    for name in TOOLS {
        tools.push(tool(name).await);
    }
    let mounts: Vec<String> = disks.iter().map(|d| d.mount.clone()).collect();
    let io = io::collect_at(
        std::path::Path::new("/"),
        &mounts,
        io_prev,
        chrono::Utc::now().timestamp_millis(),
    );

    Report {
        probe_version: env!("CARGO_PKG_VERSION").into(),
        host: System::host_name().unwrap_or_default(),
        taken_at: chrono::Utc::now().timestamp(),
        collected_at: Some(collected_at),
        os: Os {
            name: System::long_os_version().unwrap_or_default(),
            kernel: System::kernel_version().unwrap_or_default(),
            arch: System::cpu_arch(),
        },
        uptime_s: System::uptime(),
        cpu: Cpu {
            ncpu: sys.cpus().len(),
            load: [la.one, la.five, la.fifteen],
        },
        memory: Memory {
            total_mb: mb(sys.total_memory()),
            avail_mb: mb(sys.available_memory()),
            swap_total_mb: mb(sys.total_swap()),
            swap_used_mb: mb(sys.used_swap()),
        },
        disks,
        tools,
        sessions,
        io,
        inventory: Some(inventory::collect(chrono::Utc::now().timestamp()).await),
        health: Some(
            health::collect(
                io_prev
                    .map(|p| p.with_file_name("health-prev.json"))
                    .as_deref(),
                chrono::Utc::now().timestamp(),
            )
            .await,
        ),
        hardware: Some(
            hardware::collect(
                io_prev
                    .map(|p| p.with_file_name("hardware-prev.json"))
                    .as_deref(),
                std::env::var_os("WARTE_PRIVILEGED_DIR")
                    .map(std::path::PathBuf::from)
                    .as_deref(),
                chrono::Utc::now().timestamp(),
            )
            .await,
        ),
        // attached by `probe send`, which has the state directory
        pressure: None,
        bench: bench::collect(
            bench::registry_path().as_deref(),
            io_prev
                .map(|p| p.with_file_name("bench-prev.json"))
                .as_deref(),
            chrono::Utc::now().timestamp(),
        ),
    }
}

/// Filesystem types that are packaged images, never data volumes.
const IMAGE_FS: [&str; 6] = ["squashfs", "iso9660", "udf", "erofs", "cramfs", "romfs"];

/// Whether the probe reports a mount. A sandboxed probe (systemd
/// `ProtectSystem=strict`) sees the host's data volumes read-only, so on
/// Linux read-only alone does not hide one; image filesystems do. On macOS
/// the read-only volume is the sealed system snapshot, which stays hidden.
pub fn shown(fs: &str, read_only: bool, macos: bool) -> bool {
    !IMAGE_FS.contains(&fs) && !(read_only && macos)
}

/// Data volumes of at least [`MIN_DISK_BYTES`], one per mount point.
pub fn disks() -> Vec<Disk> {
    use sysinfo::Disks;
    let gb = |b: u64| (b as f64 / 1e9 * 10.0).round() / 10.0;
    let mut disks: Vec<Disk> = Disks::new_with_refreshed_list()
        .list()
        .iter()
        .filter(|d| {
            d.total_space() >= MIN_DISK_BYTES
                && shown(
                    &d.file_system().to_string_lossy(),
                    d.is_read_only(),
                    cfg!(target_os = "macos"),
                )
        })
        .map(|d| {
            let used = d.total_space().saturating_sub(d.available_space());
            Disk {
                mount: d.mount_point().display().to_string(),
                fs: d.file_system().to_string_lossy().into(),
                size_gb: gb(d.total_space()),
                used_gb: gb(used),
                used_pct: (used as f64 * 1000.0 / d.total_space() as f64).round() / 10.0,
                removable: d.is_removable(),
            }
        })
        .collect();
    disks.sort_by(|a, b| a.mount.cmp(&b.mount));
    disks.dedup_by(|a, b| a.mount == b.mount);
    disks
}

/// The report for a terminal.
pub fn text(r: &Report) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let _ = writeln!(
        o,
        "{}  {} · {} · {}",
        r.host, r.os.name, r.os.kernel, r.os.arch
    );
    let _ = writeln!(
        o,
        "cpu   {} cores, load {:.1} {:.1} {:.1}",
        r.cpu.ncpu, r.cpu.load[0], r.cpu.load[1], r.cpu.load[2]
    );
    let _ = writeln!(
        o,
        "mem   {} MB free of {} MB, swap {} of {} MB",
        r.memory.avail_mb, r.memory.total_mb, r.memory.swap_used_mb, r.memory.swap_total_mb
    );
    for d in &r.disks {
        let _ = writeln!(
            o,
            "disk  {} {:.0}% of {} GB ({})",
            d.mount, d.used_pct, d.size_gb, d.fs
        );
    }
    if let Some(io) = &r.io {
        for d in &io.devices {
            let _ = writeln!(
                o,
                "io    {} ({}){}: {}",
                d.name,
                d.mounts.join(", "),
                if d.rotational == Some(true) {
                    " spinning"
                } else {
                    ""
                },
                match (d.busy_pct, d.await_ms) {
                    (Some(b), Some(w)) => format!("{b:.0}% busy, {w:.0} ms per request"),
                    (Some(b), None) => format!("{b:.0}% busy"),
                    _ => "rates from the next report".into(),
                }
            );
        }
        if let Some(p) = io.psi_some_avg60 {
            let _ = writeln!(o, "io    pressure {p:.1}% (some, 60 s)");
        }
    }
    for t in &r.tools {
        let v = match (&t.path, &t.version, &t.error) {
            (None, _, _) => "not installed".to_string(),
            (_, Some(v), _) => v.clone(),
            (_, None, Some(e)) => e.clone(),
            (_, None, None) => "?".into(),
        };
        let _ = writeln!(o, "tool  {:<8} {v}", t.name);
    }
    for s in &r.sessions {
        let _ = writeln!(
            o,
            "agent {:<8} pid {} in {}",
            s.agent,
            s.pid,
            s.dir.as_deref().unwrap_or("?")
        );
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_the_tools_own_words() {
        for (out, want) in [
            ("2.1.4 (Claude Code)", Some("2.1.4")),
            (
                "gh version 2.81.0 (2025-10-01)\nhttps://github.com/cli/cli",
                Some("2.81.0"),
            ),
            ("codex-cli 0.48.0", Some("0.48.0")),
            ("varve v0.14.0", Some("0.14.0")),
            (
                "GitHub Copilot CLI 0.0.354.\nRun 'copilot --help'",
                Some("0.0.354."),
            ),
            ("error: no varve.toml here", None),
            ("", None),
        ] {
            assert_eq!(parse_version(out).as_deref(), want, "{out}");
        }
    }

    #[test]
    fn agents_are_recognised_by_binary_or_node_script() {
        let cmd = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(agent_of("claude", &cmd(&["claude"])), Some("claude"));
        assert_eq!(
            agent_of(
                "node",
                &cmd(&["node", "/usr/lib/node_modules/@github/copilot/index.js"])
            ),
            Some("copilot")
        );
        assert_eq!(
            agent_of("node", &cmd(&["node", "/opt/bin/codex"])),
            Some("codex")
        );
        // Copilot's npm loader and its native child
        assert_eq!(
            agent_of(
                "node",
                &cmd(&[
                    "node",
                    "/usr/lib/node_modules/@github/copilot/npm-loader.js"
                ])
            ),
            Some("copilot")
        );
        // Mistral Vibe: the native TUI, its renamed Python app server, the script
        let vibe =
            "/u/.local/share/uv/tools/mistral-vibe/lib/python3.12/site-packages/vibe/_bin/vibe-rs";
        assert_eq!(
            agent_of("vibe-rs", &cmd(&[vibe, "--continue"])),
            Some("vibe")
        );
        assert_eq!(
            agent_of("python3.12", &cmd(&["vibe-app-server"])),
            Some("vibe")
        );
        assert_eq!(
            agent_of("vibe-app-server", &cmd(&["vibe-app-server"])),
            Some("vibe")
        );
        assert_eq!(
            agent_of("python3.12", &cmd(&["python3.12", "/u/.local/bin/vibe"])),
            Some("vibe")
        );
        assert_eq!(
            agent_of("python3", &cmd(&["python3", "vibecheck.py"])),
            None
        );
        // a file or repo merely named after an agent is not the agent
        assert_eq!(agent_of("vim", &cmd(&["vim", "claude.md"])), None);
        assert_eq!(
            agent_of("node", &cmd(&["node", "server.js", "claude"])),
            None
        );
        assert_eq!(agent_of("claude-helper", &cmd(&[])), None);
    }

    // rivet: verifies REQ-PROBE-014
    #[test]
    fn one_session_is_counted_once_and_by_its_innermost_process() {
        let s = |agent: &str, pid: u32| Session {
            agent: agent.into(),
            pid,
            started_at: 0,
            dir: None,
            activity: None,
            activity_at: None,
        };
        let got = innermost(vec![
            (s("copilot", 10), Some(1)),  // npm loader
            (s("copilot", 11), Some(10)), // its native child
            (s("vibe", 20), Some(1)),     // vibe-rs
            (s("vibe", 21), Some(20)),    // its app server
            (s("claude", 30), Some(1)),
            (s("claude", 31), Some(1)),  // a second, separate session
            (s("claude", 40), Some(11)), // claude started from copilot's shell: its own session
        ]);
        let pids: Vec<u32> = got.iter().map(|s| s.pid).collect();
        assert_eq!(pids, vec![11, 21, 30, 31, 40]);
    }
}

/// One agent session can be two processes: Copilot's npm loader (`node`)
/// and its native child, Vibe's TUI and its app server. Keep the innermost:
/// it is the one the agent's hooks run under.
pub fn innermost(found: Vec<(Session, Option<u32>)>) -> Vec<Session> {
    let parents: std::collections::HashSet<(u32, String)> = found
        .iter()
        .filter_map(|(s, parent)| parent.map(|p| (p, s.agent.clone())))
        .collect();
    found
        .into_iter()
        .map(|(s, _)| s)
        .filter(|s| !parents.contains(&(s.pid, s.agent.clone())))
        .collect()
}

/// A machine as the ground station last heard from it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Seen {
    pub report: Report,
    pub received_at: i64,
    /// How it arrived: `local` (the ground station probing itself) or
    /// `probe` (an enrolled probe, DD-PROBE-002).
    pub via: String,
    /// When the probe's certificate ends, from its last accepted report
    /// (REQ-PROBE-013); none for the ground station itself.
    #[serde(default)]
    pub cert_until: Option<i64>,
}

/// A machine silent this long is shown as stale (probes report every minute).
pub const MACHINE_STALE_S: i64 = 3 * 60;

/// The latest report per machine, persisted next to the hub state.
pub struct Machines {
    seen: std::sync::Mutex<std::collections::BTreeMap<String, Seen>>,
    path: std::path::PathBuf,
    /// Where accepted reports' numbers go over time (REQ-MHIST-001).
    history: std::sync::OnceLock<crate::history::History>,
    /// Disk alert levels by mount (REQ-ALERT-004); defaults until set.
    disk: std::sync::OnceLock<crate::config::DiskLevels>,
}

impl Machines {
    /// Machines whose latest report is held (REQ-MEM-001).
    pub fn held(&self) -> usize {
        self.seen.lock().map(|s| s.len()).unwrap_or(0)
    }

    pub fn open(data_dir: &str) -> Self {
        let path = std::path::Path::new(data_dir).join("machines.json");
        let seen = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Machines {
            seen: std::sync::Mutex::new(seen),
            path,
            history: std::sync::OnceLock::new(),
            disk: std::sync::OnceLock::new(),
        }
    }

    /// Use these disk alert levels for [`Machines::findings`].
    pub fn set_disk_levels(&self, l: crate::config::DiskLevels) {
        let _ = self.disk.set(l);
    }

    /// [`findings`] over every machine, with this store's disk levels.
    pub fn findings(&self, now: i64) -> Vec<Finding> {
        findings_with(
            &self.list(),
            now,
            self.disk.get().unwrap_or(&Default::default()),
        )
    }

    /// Send every recorded report's numbers to `h` from now on.
    pub fn attach_history(&self, h: crate::history::History) {
        let _ = self.history.set(h);
    }

    /// The attached history store, if any.
    pub fn history(&self) -> Option<&crate::history::History> {
        self.history.get()
    }

    pub fn record(&self, report: Report, via: &str, received_at: i64) {
        self.record_cert(report, via, received_at, None)
    }

    /// [`Machines::record`], keeping when the probe's certificate ends.
    pub fn record_cert(
        &self,
        report: Report,
        via: &str,
        received_at: i64,
        cert_until: Option<i64>,
    ) {
        if let Some(h) = self.history.get() {
            h.record(
                &report.host,
                crate::history::project::minute(report.taken_at, received_at),
                &crate::history::project::from_report(&report),
            );
        }
        let mut g = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        g.insert(
            report.host.clone(),
            Seen {
                report,
                received_at,
                via: via.into(),
                cert_until,
            },
        );
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(b) = serde_json::to_vec(&*g) {
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    /// The same machines for a reader who may see `names` only
    /// (REQ-NAMES-001): a copy to read from, never to record into.
    pub fn for_reader(&self, names: &crate::names::Names) -> Machines {
        let seen = self.list().into_iter().map(|s| names.seen(s));
        Machines {
            seen: std::sync::Mutex::new(seen.map(|s| (s.report.host.clone(), s)).collect()),
            path: Default::default(),
            history: self.history.clone(),
            disk: self.disk.clone(),
        }
    }

    pub fn list(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }
}

/// Probe this machine every `every` and record it as `local`.
pub fn spawn_self(machines: std::sync::Arc<Machines>, every: Duration) {
    let io_prev = machines.path.with_file_name("io-prev.json");
    tokio::spawn(async move {
        loop {
            let r = collect(Some(&io_prev)).await;
            machines.record(r, "local", chrono::Utc::now().timestamp());
            tokio::time::sleep(every).await;
        }
    });
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Finding {
    pub host: String,
    /// `red` or `amber`.
    pub severity: &'static str,
    pub text: String,
}

/// The kernel's flavour, its last `-` part: `amd64` in
/// "6.12.115+deb13.1-amd64", `v8` in "6.18.60+rpt-rpi-v8", empty for a bare
/// version. Only kernels of one flavour are compared.
pub fn kernel_flavour(k: &str) -> &str {
    k.rsplit_once('-').map(|(_, f)| f).unwrap_or("")
}

/// Numeric parts of a version, for ordering ("2.1.4" < "2.1.12").
pub(crate) fn vkey(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect()
}

/// What is wrong or drifting across the machines, worst first.
pub fn findings(seen: &[Seen], now: i64) -> Vec<Finding> {
    findings_with(seen, now, &Default::default())
}

/// [`findings`] with per-mount disk levels (REQ-ALERT-004).
pub fn findings_with(seen: &[Seen], now: i64, disk: &crate::config::DiskLevels) -> Vec<Finding> {
    let mut out = Vec::new();
    let f = |host: &str, severity, text: String| Finding {
        host: host.into(),
        severity,
        text,
    };
    for s in seen {
        let r = &s.report;
        let age = now - s.received_at;
        if age > MACHINE_STALE_S {
            out.push(f(
                &r.host,
                "red",
                format!("no report for {}", crate::dashboard::fleet::dur_pub(age)),
            ));
        }
        for d in &r.disks {
            let l = disk.of(&d.mount);
            if d.used_pct >= l.amber {
                let sev = if d.used_pct >= l.red { "red" } else { "amber" };
                out.push(f(
                    &r.host,
                    sev,
                    format!("disk {} is {:.0}% full", d.mount, d.used_pct),
                ));
            }
        }
        if r.memory.total_mb > 0 && r.memory.avail_mb * 10 < r.memory.total_mb {
            out.push(f(
                &r.host,
                "amber",
                format!(
                    "only {} MB of {} MB memory free",
                    r.memory.avail_mb, r.memory.total_mb
                ),
            ));
        }
        if let Some(io) = &r.io {
            for (sev, text) in io::findings(io) {
                out.push(f(&r.host, sev, text));
            }
        }
        if let Some(h) = &r.health {
            for (sev, text) in health::findings(h, now) {
                out.push(f(&r.host, sev, text));
            }
        }
        if let Some(h) = &r.hardware {
            for (sev, text) in hardware::findings(h) {
                out.push(f(&r.host, sev, text));
            }
        }
        if let Some(b) = &r.bench {
            for (sev, text) in bench::findings(b, r.taken_at) {
                out.push(f(&r.host, sev, text));
            }
        }
        if let Some(until) = s.cert_until {
            if let Some((sev, text)) = version::cert_finding(&r.probe_version, until, now) {
                out.push(f(&r.host, sev, text));
            }
        }
        if r.cpu.ncpu > 0 && r.cpu.load[1] > r.cpu.ncpu as f64 {
            out.push(f(
                &r.host,
                "amber",
                format!(
                    "load {:.1} over 5 min on {} cores",
                    r.cpu.load[1], r.cpu.ncpu
                ),
            ));
        }
    }
    for s in seen {
        let Some(inv) = &s.report.inventory else {
            continue;
        };
        let host = s.report.host.as_str();
        if let Some(sh) = &inv.shadowing {
            let named = |t: &inventory::Shadowed| {
                format!(
                    "{}{} from {}",
                    t.tool,
                    t.version
                        .as_deref()
                        .map(|v| format!(" {v}"))
                        .unwrap_or_default(),
                    inventory::origin(&t.path)
                )
            };
            if sh.pinned == Some(false) {
                // unpinned sessions must have no shims: they refuse to run
                // without a pin
                if sh.shims_on_path {
                    out.push(f(
                        host,
                        "amber",
                        "varve's shims are on the PATH of an unpinned agent session".into(),
                    ));
                }
            } else if !sh.shims_on_path {
                // one finding: the cause is the PATH, not each tool
                let list: Vec<String> = sh.tools.iter().map(named).collect();
                let head = if sh.pinned == Some(true) {
                    "varve's shims are not on a pinned agent session's PATH"
                } else {
                    "varve's shims are not on agents' PATH"
                };
                out.push(f(
                    host,
                    "amber",
                    if list.is_empty() {
                        head.into()
                    } else {
                        format!(
                            "{head}: {} tool(s) run unpinned ({})",
                            list.len(),
                            list.join(", ")
                        )
                    },
                ));
            } else {
                for t in &sh.tools {
                    out.push(f(
                        host,
                        "amber",
                        format!("{} shadows varve's pinned shim on agents' PATH", named(t)),
                    ));
                }
            }
        }
        for j in inv.scheduled.iter().filter(|j| j.at_fault()) {
            let how = match j.last_exit {
                Some(x) if x < 0 => format!("killed by signal {}", -x),
                Some(x) => format!("exited {x}"),
                None => "failed".into(),
            };
            out.push(f(
                host,
                "amber",
                format!("scheduled job {} last run {how}", j.name),
            ));
        }
    }
    // a plugin behind the newest version installed anywhere, including an
    // older project-scoped install on the same machine
    let mut plugins: std::collections::BTreeMap<&str, Vec<(&str, &str)>> = Default::default();
    for s in seen {
        for p in s.report.inventory.iter().flat_map(|i| &i.plugins) {
            plugins
                .entry(p.name.as_str())
                .or_default()
                .push((s.report.host.as_str(), p.version.as_str()));
        }
    }
    // only dotted versions compare; a git hash says nothing about order
    for have in plugins.values_mut() {
        have.retain(|h| h.1.contains('.') && h.1.starts_with(|c: char| c.is_ascii_digit()));
    }
    for (name, have) in plugins {
        if let Some(newest) = have.iter().map(|h| h.1).max_by_key(|v| vkey(v)) {
            let mut behind: Vec<(&str, &str)> = have
                .iter()
                .filter(|h| vkey(h.1) < vkey(newest))
                .cloned()
                .collect();
            behind.dedup();
            for (host, v) in behind {
                out.push(f(
                    host,
                    "amber",
                    format!("plugin {name} {v} behind {newest}"),
                ));
            }
        }
    }
    // kernel drift between machines on the same OS, architecture and kernel
    // flavour: a Debian amd64 kernel is not "behind" a Raspberry Pi one
    let mut by_os: std::collections::BTreeMap<(&str, &str, &str), Vec<&Report>> =
        Default::default();
    for s in seen {
        by_os
            .entry((
                s.report.os.name.as_str(),
                s.report.os.arch.as_str(),
                kernel_flavour(&s.report.os.kernel),
            ))
            .or_default()
            .push(&s.report);
    }
    for ((os, _, _), rs) in by_os {
        let newest = rs
            .iter()
            .map(|r| r.os.kernel.as_str())
            .max_by_key(|k| vkey(k));
        if let Some(newest) = newest {
            for r in rs.iter().filter(|r| vkey(&r.os.kernel) < vkey(newest)) {
                out.push(f(
                    &r.host,
                    "amber",
                    format!(
                        "kernel {} behind {newest} on other {os} machines",
                        r.os.kernel
                    ),
                ));
            }
        }
    }
    // an agent CLI behind the newest version in use anywhere
    for tool in TOOLS {
        let have: Vec<(&str, &str)> = seen
            .iter()
            .filter_map(|s| {
                s.report
                    .tools
                    .iter()
                    .find(|t| t.name == tool)
                    .and_then(|t| t.version.as_deref())
                    .map(|v| (s.report.host.as_str(), v))
            })
            .collect();
        if let Some(newest) = have.iter().map(|h| h.1).max_by_key(|v| vkey(v)) {
            for (host, v) in have.iter().filter(|h| vkey(h.1) < vkey(newest)) {
                out.push(f(host, "amber", format!("{tool} {v} behind {newest}")));
            }
        }
    }
    out.sort_by_key(|x| (x.severity != "red", x.host.clone()));
    out
}
