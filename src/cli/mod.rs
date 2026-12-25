//! CLI commands for warte.

use clap::{Parser, Subcommand};

/// `warte agent action post` once took the item's link as `--url`, which is
/// also warte's base URL (#286). The link is `--link` now; a post that gives
/// `--url` twice gets this message instead of clap's, so the caller learns
/// the new name. None for every other command line.
pub fn url_twice_hint(args: &[String]) -> Option<String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let is_post = words.windows(3).any(|w| w == ["agent", "action", "post"]);
    let urls = words
        .iter()
        .filter(|a| **a == "--url" || a.starts_with("--url="))
        .count();
    (is_post && urls > 1).then(|| {
        "warte agent action post: --url is warte's base URL and is given once; the item's link is --link".to_string()
    })
}

/// Warte — the PulseEngine control tower.
#[derive(Parser)]
#[command(name = "warte")]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(
    about = "The PulseEngine control tower — CI dashboard, agent orchestration, access control"
)]
#[command(long_about = None)]
pub struct Cli {
    /// Config file path; it must exist when named [default: warte.toml in
    /// the working directory, if there is one]
    #[arg(long, env = "WARTE_CONFIG")]
    pub config: Option<std::path::PathBuf>,

    /// Output format
    #[arg(long, value_enum, default_value = "text")]
    pub format: OutputFormat,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Start the dashboard server
    Serve {
        /// Bind address (overrides config)
        #[arg(long)]
        bind: Option<String>,
    },

    /// Show factory health status
    Status,

    /// List registered agents, or remove one (`warte agents rm`)
    Agents {
        /// Filter by state: healthy (heartbeat within 15 minutes), unhealthy
        /// (older) or unknown (never); degraded is not used
        #[arg(long, value_parser = ["healthy", "degraded", "unhealthy", "unknown"], ignore_case = true)]
        health: Option<String>,
        #[command(subcommand)]
        action: Option<AgentsCommands>,
    },

    /// This agent's client commands: GitHub tokens (REQ-GHTOKEN-004)
    Agent {
        #[command(subcommand)]
        action: AgentClientCommands,
    },

    /// Push approved workflow changes (REQ-WFPUSH-001): the separate helper,
    /// run under its own user with a token holding only push:claim. Claims
    /// one approved change, checks it, pushes exactly that commit to a new
    /// agent-wf/ branch, revokes the token and reports. Exit 0 pushed, 3
    /// nothing to do, 1 refused, 2 warte unreachable (with --once)
    PushHelper {
        /// ssh allowed_signers the commit must verify against
        #[arg(long)]
        allowed_signers: std::path::PathBuf,
        /// The helper's own scratch directory
        #[arg(long)]
        scratch: std::path::PathBuf,
        /// The helper's own hash-chained log (JSON lines)
        #[arg(long)]
        log: std::path::PathBuf,
        #[arg(long, default_value = "https://github.com")]
        git_base: String,
        #[arg(long, default_value = "https://api.github.com")]
        api_base: String,
        /// One pass, then exit
        #[arg(long)]
        once: bool,
        /// Seconds between passes (at least 30)
        #[arg(long, default_value_t = 60)]
        every: u64,
        #[command(flatten)]
        conn: AgentConn,
    },

    /// Show the weekly cron schedule
    Schedule,

    /// Block until a PR's or branch's CI changes, then print JSON and exit
    ///
    /// Exits 0 on a change, 3 when --timeout passes with none, 1 on error.
    /// Pass the printed cursor back as --since so nothing is missed between
    /// two calls. Meant to run as an agent's background command.
    #[command(group(clap::ArgGroup::new("target").required(true).args(["pr", "branch"])))]
    Watch {
        /// Watch CI runs (the only condition so far)
        #[arg(long, required = true)]
        ci: bool,
        /// Repository name without the org, e.g. spar
        #[arg(long)]
        repo: String,
        #[arg(long)]
        pr: Option<u32>,
        #[arg(long)]
        branch: Option<String>,
        /// Cursor from a previous answer
        #[arg(long)]
        since: Option<String>,
        /// Give up after this many seconds (exit 3)
        #[arg(long, default_value_t = 3600)]
        timeout: u64,
        /// warte's base URL, e.g. https://host/warte (default: the configured bind)
        #[arg(long, env = "WARTE_URL")]
        url: Option<String>,
        /// PEM CA certificate to trust for --url, e.g. a reverse proxy's
        /// local CA, in addition to the built-in roots
        #[arg(long, env = "WARTE_CA_CERT")]
        ca_cert: Option<std::path::PathBuf>,
    },

    /// Ask for admission before opening a pull request: prints the verdict
    /// and exits 0 open, 10 batch, 11 hold, 1 on any error (REQ-QUEUE-005)
    Admit {
        /// Repository name without the org, e.g. spar
        #[arg(long)]
        repo: String,
        /// What the pull request is: docs, fix, feature, security, red-main or
        /// release (held only by an open adversarial finding)
        #[arg(long)]
        kind: String,
        /// warte's base URL, e.g. https://host/warte (default: the configured bind)
        #[arg(long, env = "WARTE_URL")]
        url: Option<String>,
        /// PEM CA certificate to trust for --url
        #[arg(long, env = "WARTE_CA_CERT")]
        ca_cert: Option<std::path::PathBuf>,
        /// Also check this branch locally for a requirement trace: a code
        /// change must cite REQ-/FEAT-/SWREQ- or change a rivet artifact,
        /// else "trace missing" (REQ-QUEUE-006)
        #[arg(long)]
        trace: bool,
        /// The repository to check with --trace (default: the current directory)
        #[arg(long, default_value = ".")]
        dir: std::path::PathBuf,
        /// The agent's warte token: warte answers fully about that agent's
        /// repository and counts a trace answer only from an agent (else
        /// PULSEENGINE_WARTE_TOKEN)
        #[arg(long, env = "WARTE_TOKEN", hide_env_values = true)]
        token: Option<String>,
        /// A file whose first line is the agent's warte token (else
        /// PULSEENGINE_WARTE_TOKEN_FILE)
        #[arg(long, env = "WARTE_TOKEN_FILE")]
        token_file: Option<std::path::PathBuf>,
    },

    /// Operator tools for bearer tokens (run on the ground station host)
    Token {
        #[command(subcommand)]
        action: TokenCommands,
    },

    /// Manage access rights
    Access {
        #[command(subcommand)]
        action: AccessCommands,
    },

    /// Let an older warte start on this database again (REQ-STORE-005): stop
    /// warte, run this with the newer binary, then start the older one. Nothing
    /// stored is removed; refused where only the backup helps
    SchemaBack {
        /// The newest migration the older version knows (it logs the number at
        /// start)
        #[arg(long)]
        to: i64,
    },

    /// Migrate data from an existing system
    Migrate {
        /// Source system (temper; the original hub data is read in place by `warte hub`)
        source: String,

        /// Path to the source data
        #[arg(long)]
        path: String,
    },

    /// The fleet model: read a spar instance of the Warte_Fleet types
    Fleet {
        #[command(subcommand)]
        action: FleetCommands,
    },

    /// What this machine is and runs: hardware, disks, agent CLIs, sessions
    Probe {
        #[command(subcommand)]
        action: ProbeCommands,
    },

    /// News from the tools' public feeds, newest first (contract news v1)
    News {
        /// Items published on or after this day (YYYY-MM-DD) or time (RFC 3339)
        #[arg(long)]
        since: Option<String>,
        /// Only this source id
        #[arg(long)]
        source: Option<String>,
        /// Only items whose title or excerpt contains this (case-insensitive)
        #[arg(long)]
        grep: Option<String>,
        /// Only items in this state: found, decided, landed, dismissed
        #[arg(long)]
        state: Option<String>,
        /// warte's base URL, e.g. https://host/warte (default: the configured bind)
        #[arg(long, env = "WARTE_URL")]
        url: Option<String>,
        /// PEM CA certificate to trust for --url, in addition to the built-in roots
        #[arg(long, env = "WARTE_CA_CERT")]
        ca_cert: Option<std::path::PathBuf>,
        /// Bearer token with news:write, needed when warte has [auth]
        #[arg(long, env = "WARTE_TOKEN", hide_env_values = true)]
        token: Option<String>,
    },

    /// The home link and app switcher file (contract nav v1 or v2)
    Nav {
        #[command(subcommand)]
        action: NavCommands,
    },

    /// The agent session list (contract sessions v1)
    Sessions {
        #[command(subcommand)]
        action: SessionsCommands,
    },

    /// Run the ground station: CCSDS telemetry from the fleet agent in, hub API out
    ///
    /// Same flags and data-dir layout as the original hub, so it replaces it in place.
    Hub {
        /// HTTP listen address. Loopback by default: publish it through Caddy.
        #[arg(long, default_value = "127.0.0.1:8091")]
        http: String,
        /// UDP telemetry listen address. Required, so the exposure is a deliberate
        /// choice: bind the WireGuard interface address where possible.
        #[arg(long)]
        udp: String,
        /// Source address allowed to send telemetry (repeatable), e.g. the CI host's tunnel IP
        #[arg(long, required = true)]
        allow: Vec<std::net::IpAddr>,
        /// Hub state directory (hub-state.json + ledger/)
        #[arg(long, default_value = "/var/lib/warte-hub")]
        data_dir: String,
        /// GitHub org the agent scans (qualifies repo names in /api/eta)
        #[arg(long, default_value = "pulseengine")]
        org: String,
        /// Name on the hub's page and status report
        #[arg(long, default_value = crate::hub::DEFAULT_BRAND)]
        brand: String,
    },

    /// The fleet agent on a self-hosted CI host: snapshot, telemetry to the
    /// hub, architecture.v1 from an inventory (see `warte docs ci-agent`)
    CiAgent {
        #[command(subcommand)]
        action: crate::ciagent::Cmd,
    },

    /// The architecture view's contract, architecture.v1 (REQ-ARCHVIEW-001)
    Arch {
        #[command(subcommand)]
        action: ArchCommands,
    },

    /// Show embedded documentation
    Docs {
        /// Topic name (omit to list all topics)
        topic: Option<String>,

        /// Assert every subcommand is documented
        #[arg(long)]
        check: bool,
    },
}

#[derive(Subcommand)]
pub enum FleetCommands {
    /// Print the machines and boards a spar instance models; exit 1 when the
    /// model has problems (a board on no machine, a contradicting location)
    Show {
        /// `spar instance --format json` output
        instance: std::path::PathBuf,
    },
}

#[derive(Subcommand)]
pub enum NavCommands {
    /// Check a nav v1 or v2 file; exit 1 naming the file and the field when a rule
    /// fails
    Check {
        /// The nav JSON file
        file: std::path::PathBuf,
        /// The app's own id, which must be in the file (as `[nav] self`)
        #[arg(long = "self", value_name = "ID")]
        self_id: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum SessionsCommands {
    /// Check a sessions v1 file; exit 1 naming the file and the field when a
    /// rule fails
    Check {
        /// The sessions v1 JSON file
        file: std::path::PathBuf,
    },
    /// Each session's state: running, missing, paused or disabled (contract lifecycle v1)
    Status {
        #[command(flatten)]
        at: LifecycleArgs,
    },
    /// Start the missing sessions, or the one --id names, each in a detached
    /// zellij session; never stops or restarts a running one
    Start {
        #[command(flatten)]
        at: LifecycleArgs,
        /// Only this session id
        #[arg(long)]
        id: Option<String>,
        /// Why, kept in the event log (e.g. "login", "crashed at 09:10")
        #[arg(long)]
        reason: String,
        /// Print each start's argv and working directory as JSON lines; start nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Keep a session from being started until it is resumed
    Pause {
        #[command(flatten)]
        at: LifecycleArgs,
        id: String,
        #[arg(long)]
        reason: String,
    },
    /// Let a paused session be started again
    Resume {
        #[command(flatten)]
        at: LifecycleArgs,
        id: String,
        #[arg(long)]
        reason: String,
    },
    /// Forget warte's state for a session; refused while it runs; never
    /// touches its transcripts
    Rm {
        #[command(flatten)]
        at: LifecycleArgs,
        id: String,
        #[arg(long)]
        reason: String,
    },
}

/// Where the lifecycle commands read and keep things.
#[derive(clap::Args, Debug, Clone)]
pub struct LifecycleArgs {
    /// The sessions v1 file; checked before anything else
    #[arg(long)]
    pub config: std::path::PathBuf,
    /// warte's lifecycle state on this machine [default: ~/.local/state/warte/sessions]
    #[arg(long)]
    pub state: Option<std::path::PathBuf>,
    /// Claude Code's directory, for the last session id [default: ~/.claude]
    #[arg(long)]
    pub claude_dir: Option<std::path::PathBuf>,
}

#[derive(Subcommand)]
pub enum AgentsCommands {
    /// Remove one agent from this host's database (run on the ground station
    /// host; never over HTTP). Refused while it holds access policies, or
    /// data rows unless --with-data. Logged with the reason next to the
    /// database in agents-removed.jsonl.
    Rm {
        /// The agent id (the UUID `warte agents` lists)
        id: String,
        /// Why, 1 to 200 characters, kept in the log
        #[arg(long)]
        reason: String,
        /// Remove its data rows too
        #[arg(long)]
        with_data: bool,
    },
    /// Fold a duplicate agent row into another row of the same name (run on
    /// the ground station host; never over HTTP). Its data rows move to the
    /// other row and the duplicate agent row is removed; no data row is
    /// deleted. Refused while it holds access policies. Logged with the
    /// reason next to the database in agents-removed.jsonl. REQ-API-008.
    Merge {
        /// The duplicate agent id, removed after its data moves
        from: String,
        /// The agent id that keeps the name and receives the data
        #[arg(long)]
        into: String,
        /// Why, 1 to 200 characters, kept in the log
        #[arg(long)]
        reason: String,
    },
    /// Which repositories each agent's GitHub tokens reach (run on the
    /// ground station host; agents can never set this). REQ-GHTOKEN-002.
    Repos {
        #[command(subcommand)]
        action: ReposCommands,
    },
}

#[derive(Subcommand)]
pub enum ReposCommands {
    /// Every agent with repositories assigned
    List,
    /// One agent's repositories and grants
    Show {
        /// The agent name its warte token names
        name: String,
    },
    /// Replace an agent's repositories (1 to 10, owner/name), or with --all
    /// every repository of one account (read-only agents only)
    Set {
        name: String,
        #[arg(required_unless_present = "all")]
        repos: Vec<String>,
        /// Every repository of this account's installation; the agent must
        /// have the read-only grant
        #[arg(long, value_name = "ACCOUNT", conflicts_with = "repos")]
        all: Option<String>,
    },
    /// Remove an agent's repositories; its live tokens are revoked within a minute
    Clear { name: String },
    /// Drop an agent's live tokens: none is handed out again, they are
    /// revoked within a minute, and the next request gets a new one
    Drop { name: String },
    /// Grant a per-agent permission: actions:write, or read-only
    /// (contents:read only; excludes actions:write). workflows:write is
    /// withdrawn and refused
    Grant {
        name: String,
        permission: String,
        /// Limit a write grant to these of the agent's repositories (owner/name;
        /// repeatable). Without it, the grant covers all of them.
        #[arg(long = "repo")]
        repos: Vec<String>,
    },
    /// Take a granted permission back
    Revoke { name: String, permission: String },
}

#[derive(Subcommand)]
pub enum WorkflowChangeCommands {
    /// Submit one signed commit on the default branch's head, as a bundle
    /// (`git bundle create F <base>..HEAD`). Exit 0 accepted, 1 refused, 2
    /// warte unreachable
    Submit {
        /// The repository (owner/name), public, assigned to this agent
        #[arg(long)]
        repo: String,
        /// The full SHA of the default branch's head the commit sits on
        #[arg(long)]
        base: String,
        /// The bundle file
        #[arg(long)]
        bundle: std::path::PathBuf,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// This agent's workflow changes and their state
    Status {
        #[command(flatten)]
        conn: AgentConn,
    },
}

#[derive(Subcommand)]
pub enum DayNoteCommands {
    /// Write today's lines (needs day_note:write). They wait for the owner
    /// unless the setting lets them out
    Write {
        /// One line, at most 200 characters; repeat for up to 5
        #[arg(long = "line", required = true)]
        lines: Vec<String>,
        /// Hours the note is valid after it went out, 1 to 96
        #[arg(long, default_value_t = crate::daynote::VALID_H)]
        valid_h: i64,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Propose a shared goal (needs day_note:write); only the owner confirms it
    Goal {
        text: String,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Ask every live agent the weekly questions (needs day_note:write, and
    /// the setting that lets things out without the owner)
    Ask {
        #[command(flatten)]
        conn: AgentConn,
    },
}

#[derive(Subcommand)]
pub enum AnswersCommands {
    /// Wait until the owner answers one of this agent's decisions, then
    /// exit: run `notice.py poll` next, which accepts or rejects the answer.
    /// Prints `answer <notice id>` per answer and `cursor <c>`. Exit 0 when
    /// an answer arrived, 3 at the timeout, 2 when warte cannot be reached,
    /// refuses the token or the arguments are invalid, 1 when warte refuses
    /// the wait (unknown agent, already 2 waits)
    Wait {
        /// Only answers to decisions of this flow
        #[arg(long)]
        flow: Option<String>,
        /// Seconds to wait, 1 to 600
        #[arg(long, default_value_t = 600, value_parser = clap::value_parser!(u64).range(1..=600))]
        timeout: u64,
        /// The cursor a previous wait printed: answers after it count, so
        /// none is missed between two waits. Without it, only answers given
        /// after the call
        #[arg(long)]
        since: Option<String>,
        /// text or json
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        #[command(flatten)]
        conn: AgentConn,
    },
}

#[derive(Subcommand)]
pub enum AgentClientCommands {
    /// Print a GitHub token for this agent on stdout (for GH_TOKEN=$(...))
    GithubToken {
        #[command(flatten)]
        conn: AgentConn,
        /// Only these of the agent's repositories (owner/name; repeatable)
        #[arg(long = "repo")]
        repos: Vec<String>,
        /// Print the whole answer as JSON (token, expiry, repositories, permissions)
        #[arg(long)]
        json: bool,
    },
    /// git credential helper (`get` answers for https://github.com; `store`
    /// and `erase` do nothing). Configure: git config credential.https://github.com.helper '!warte agent git-credential'
    GitCredential {
        /// get, store or erase (git passes it)
        operation: String,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// This agent's open red runs (ci-red v1): exit 0, 2 when warte cannot be reached
    Inbox {
        #[command(flatten)]
        conn: AgentConn,
        /// Kinds to list, comma-separated (default: every kind this warte knows)
        #[arg(long, value_delimiter = ',')]
        kinds: Vec<String>,
        /// text or json
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Owner actions (REQ-OWNERACT-001): ask the owner for something only the
    /// owner can do, and see what became of it
    Action {
        // boxed: the v3 post's arguments make it the largest variant
        #[command(subcommand)]
        action: Box<OwnerActionCommands>,
    },
    /// Submit or list workflow changes (REQ-WFPUSH-001): a signed commit
    /// that changes workflow files goes to the owner for approval in warte
    WorkflowChange {
        #[command(subcommand)]
        action: WorkflowChangeCommands,
    },
    /// Ask warte to re-run the failed and cancelled jobs of a run
    /// (REQ-GHTOKEN-009): a failed, cancelled or timed-out run of a
    /// repository the agent has actions:write on, not started by hand, at
    /// most once per run, with a one-line reason (REQ-GHTOKEN-011). Exit 0
    /// when re-run, 1 when refused, 2 when warte cannot be reached
    Rerun {
        /// The repository (owner/name)
        #[arg(long)]
        repo: String,
        /// The run id
        #[arg(long)]
        run: u64,
        /// Why the run should go again: one line, at most 200 characters,
        /// shown to the owner
        #[arg(long)]
        reason: String,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Decisions the owner answered outside warte (REQ-DECIDE-005)
    Decision {
        #[command(subcommand)]
        action: DecisionCommands,
    },
    /// The briefing (REQ-DAYNOTE-001): without a command, print the shared
    /// goal and today's lines; at most 3 s, else the last local copy. Exit 0
    /// from warte, 2 when warte cannot be reached, 1 when it refuses; there
    /// is always something to read on stdout
    // an option before the subcommand would be dropped: refuse it
    #[command(args_conflicts_with_subcommands = true)]
    DayNote {
        #[command(subcommand)]
        action: Option<DayNoteCommands>,
        /// text or json
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Report this agent's next release (REQ-DAYNOTE-004), from inside its
    /// repository: the numbers come from `rivet release list`. Exit 1 when
    /// rivet does not know the release
    NextRelease {
        /// As rivet names it, for example v1.2.0
        release: String,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Answer the weekly questions (REQ-DAYNOTE-003), each at most 600
    /// characters; say "nothing" if so. Again: a new version
    WeekAnswer {
        /// What brought us closer to the goal?
        #[arg(long)]
        closer: String,
        /// What comes next, and why?
        #[arg(long)]
        next: String,
        /// What should we stop?
        #[arg(long)]
        stop: String,
        /// Where are the owner or the coordinator wrong?
        #[arg(long)]
        wrong: String,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Answers to this agent's decisions (REQ-DECIDE-011)
    Answers {
        #[command(subcommand)]
        action: AnswersCommands,
    },
    /// Adversarial findings of this agent's repositories (REQ-LANE-004):
    /// list them (confidential ones included), accept one, or mark one fixed
    /// with the evidence warte checks on GitHub. Needs lanes:findings
    Findings {
        #[command(subcommand)]
        action: FindingsCommands,
    },
    /// Answer an inbox item: claimed, fix-pr <n>, not-ours <reason>; a flake report: filed <issue>
    Ack {
        /// The item id the inbox printed (ci-red-<run id>)
        id: String,
        /// claimed, fix-pr, not-ours (red runs) or filed (flake reports)
        #[arg(value_parser = ["claimed", "fix-pr", "not-ours", "filed"])]
        action: String,
        /// The PR number (fix-pr), the issue number (filed) or reason code (not-ours: infra, upstream, other-repo, flaky, config)
        arg: Option<String>,
        #[command(flatten)]
        conn: AgentConn,
    },
}

/// `warte agent decision`.
#[derive(Subcommand)]
pub enum DecisionCommands {
    /// Record an answer the owner gave in chat and confirmed in a readback,
    /// so it shows under Answered marked as such. It answers no decision in
    /// warte. Needs decisions:record. Exit 0 recorded or already recorded,
    /// 1 refused, 2 warte unreachable
    Record {
        /// Your own id for this record; the same id again is stored once
        #[arg(long)]
        id: String,
        /// The question the owner answered
        #[arg(long)]
        question: String,
        /// An option the owner was offered (repeatable)
        #[arg(long = "option", value_name = "OPTION")]
        options: Vec<String>,
        /// The owner's answer, in the owner's words
        #[arg(long)]
        answer: String,
        /// When the owner answered (RFC 3339), at most 14 days ago
        #[arg(long)]
        decided_at: String,
        /// The session that read the answer back to the owner
        #[arg(long)]
        readback_session: String,
        #[command(flatten)]
        conn: AgentConn,
    },
}

/// `warte agent findings`.
#[derive(Subcommand)]
pub enum FindingsCommands {
    /// The findings of this agent's repositories: exit 0, 2 when warte
    /// cannot be reached
    List {
        /// text or json
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Accept a finding: it is real
    Accept {
        /// The finding id
        id: i64,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Mark an accepted finding fixed; warte checks the evidence first
    Fixed {
        /// The finding id
        id: i64,
        /// The fix, full SHA, on the default branch
        #[arg(long)]
        commit: String,
        /// The reproducing test
        #[arg(long)]
        test: String,
        /// A failed run whose head commit adds the test without the fix
        #[arg(long)]
        red_run: u64,
        /// A successful run on the same branch, after it, with the fix
        #[arg(long)]
        green_run: u64,
        #[command(flatten)]
        conn: AgentConn,
    },
}

/// `warte agent action`.
#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // parsed once per process
pub enum OwnerActionCommands {
    /// Queue an action for the owner: exit 0 with its id, 1 when warte refuses
    /// it (the reason on stderr), 2 when warte cannot be reached or the
    /// arguments are invalid
    Post {
        /// push, merge, rerun, review, setting or confirm; label or tag-go (v3)
        #[arg(long, value_parser = ["push", "merge", "rerun", "review", "setting", "confirm", "label", "tag-go"])]
        action: String,
        /// The repository, owner/name
        #[arg(long)]
        repo: String,
        /// The machine it runs on: a lowercase role label, or `any`
        #[arg(long)]
        machine: String,
        /// The one-line command the owner runs (shown, never run by warte)
        #[arg(long)]
        command: String,
        /// The item's link: https on github.com or the GHE host, or a warte
        /// path (--url is warte's base URL, #286)
        #[arg(long = "link", value_name = "URL")]
        link: Option<String>,
        /// Why it is needed, one line
        #[arg(long)]
        why: String,
        /// pr-merged:<owner/name>#<n>, run-success:<owner/name>:<run-id>,
        /// branch-at:<owner/name>:<branch>:<sha> or manual; with v3 also any
        /// condition --after takes
        #[arg(long)]
        done_when: String,
        /// What happens when it is done, and what stays stuck if not (one
        /// line, at most 160 characters). With it the post is v2 and is
        /// ranked fully (REQ-OWNERACT-005); without, v1
        #[arg(long)]
        unblocks: Option<String>,
        /// yes or no: whether the step can be undone (default from the
        /// action: rerun, review, push yes; merge, setting, confirm no); v2
        #[arg(long, value_parser = ["yes", "no"])]
        reversible: Option<String>,
        /// The id of another open owner action this one needs first
        /// (repeatable); v2
        #[arg(long = "waits-on", value_name = "ID")]
        waits_on: Vec<String>,
        /// A condition that must hold before the item is shown to the owner
        /// (repeatable, at most 10): pr-merged, run-success, branch-at,
        /// workflow-green:<owner/name>:<file>:<sha|branch>,
        /// tag:<owner/name>:<tag>, rule:<owner/name>:<branch>:merge_queue,
        /// rule:<owner/name>:<branch>:context=<name> or item:<id>. With it
        /// the post is v3 (REQ-OWNERACT-006) and needs --unblocks
        #[arg(long = "after", value_name = "COND")]
        after: Vec<String>,
        /// Push only: the branch head (40 hex) the push was prepared against;
        /// the item is stale once the branch is elsewhere. v3, with
        /// --done-when branch-at
        #[arg(long = "expect-sha", value_name = "SHA")]
        expect_sha: Option<String>,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// This agent's owner actions, open and resolved: exit 0, 2 when warte
    /// cannot be reached
    List {
        /// text or json
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
        #[command(flatten)]
        conn: AgentConn,
    },
    /// Take back one of this agent's own items that no longer applies: it
    /// leaves the owner's page at once. Exit 0 (also when it was resolved
    /// already; its state is printed), 1 when warte refuses, 2 when warte
    /// cannot be reached
    Withdraw {
        /// The item's id, from `post` or `list`
        id: String,
        /// Why it no longer applies, one line, at most 200 characters
        #[arg(long)]
        reason: String,
        #[command(flatten)]
        conn: AgentConn,
    },
}

/// The agent's token for a question to the warte at `base` (REQ-NAMES-001: it
/// answers fully about that agent's repository), or None when none is set.
/// A token leaves this machine over TLS only, and no message holds it.
pub fn token_for(
    base: &str,
    token: Option<String>,
    token_file: Option<std::path::PathBuf>,
    env: impl Fn(&str) -> Option<String>,
) -> Option<Result<String, String>> {
    let mut c = AgentConn {
        url: None,
        ca_cert: None,
        // an empty WARTE_TOKEN is none set
        token: token.filter(|t| !t.is_empty()),
        token_file,
    };
    c.fill(env);
    if c.token.is_none() && c.token_file.is_none() {
        return None;
    }
    let local = reqwest::Url::parse(base).is_ok_and(|u| {
        let host = u.host_str().unwrap_or_default();
        let ip = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>();
        host == "localhost" || ip.is_ok_and(|a| a.is_loopback())
    });
    if !local && !base.starts_with("https://") {
        return Some(Err("the token is sent over https only".into()));
    }
    Some(crate::ghtoken::read_warte_token(
        c.token,
        c.token_file.as_deref(),
    ))
}

/// How the client reaches warte and proves which agent it is.
#[derive(clap::Args)]
pub struct AgentConn {
    /// warte's base URL, e.g. https://host/warte (else PULSEENGINE_WARTE_URL)
    #[arg(long, env = "WARTE_URL")]
    pub url: Option<String>,
    /// PEM CA certificate to trust for --url, in addition to the built-in
    /// roots (else PULSEENGINE_WARTE_CACERT)
    #[arg(long, env = "WARTE_CA_CERT")]
    pub ca_cert: Option<std::path::PathBuf>,
    /// The agent's warte token (else PULSEENGINE_WARTE_TOKEN)
    #[arg(long, env = "WARTE_TOKEN", hide_env_values = true)]
    pub token: Option<String>,
    /// A file whose first line is the agent's warte token (else
    /// PULSEENGINE_WARTE_TOKEN_FILE)
    #[arg(long, env = "WARTE_TOKEN_FILE")]
    pub token_file: Option<std::path::PathBuf>,
}

impl AgentConn {
    /// Fill what neither a flag nor a WARTE_* name set from the
    /// PULSEENGINE_WARTE_* names the sessions already carry for their notices
    /// (REQ-OWNERACT-001). A token from either WARTE_* name wins over both
    /// fallbacks.
    pub fn fill(&mut self, env: impl Fn(&str) -> Option<String>) {
        let get = |k: &str| env(k).filter(|v| !v.is_empty());
        if self.url.is_none() {
            self.url = get("PULSEENGINE_WARTE_URL");
        }
        if self.ca_cert.is_none() {
            self.ca_cert = get("PULSEENGINE_WARTE_CACERT").map(Into::into);
        }
        if self.token.is_none() && self.token_file.is_none() {
            self.token = get("PULSEENGINE_WARTE_TOKEN");
            if self.token.is_none() {
                self.token_file = get("PULSEENGINE_WARTE_TOKEN_FILE").map(Into::into);
            }
        }
    }

    /// The base URL, or why there is none.
    pub fn base(&self) -> Result<&str, String> {
        let u = self
            .url
            .as_deref()
            .filter(|u| !u.is_empty())
            .ok_or_else(|| "give --url (or WARTE_URL / PULSEENGINE_WARTE_URL)".to_string())?;
        if looks_like_an_item_link(u) {
            return Err(
                "--url is warte's base URL, not the item's link; give the link as --link".into(),
            );
        }
        Ok(u)
    }
}

/// A GitHub page rather than a warte base URL: github.com itself, or a run,
/// pull request, issue or commit path on any host (a GHE host included).
pub fn looks_like_an_item_link(u: &str) -> bool {
    let rest = u.split_once("://").map_or(u, |(_, r)| r);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit('@').next().unwrap_or(host).to_ascii_lowercase();
    let host = host.split(':').next().unwrap_or("");
    if host == "github.com" || host == "www.github.com" {
        return true;
    }
    let path = format!("/{path}");
    ["/actions/runs/", "/pull/", "/issues/", "/commit/"]
        .iter()
        .any(|p| path.contains(p))
}

#[derive(Subcommand)]
pub enum TokenCommands {
    /// Mint a bearer token for an agent; prints only the token on stdout.
    /// Reads (or creates, 0600) the signing seed the server uses.
    Mint {
        /// The agent id the token names
        agent_id: String,
        /// How long the token is valid, in hours (1..=8760)
        #[arg(long, default_value_t = 24)]
        valid_hours: i64,
        /// Let the token write as any agent, not only its own id (adds
        /// `agents:any`)
        #[arg(long)]
        any_agent: bool,
        /// Add a right beyond the default agent rights, e.g. costs:write
        /// (repeatable; an unknown right is an error)
        #[arg(long = "right", value_name = "RIGHT")]
        rights: Vec<String>,
        /// Give the token exactly the --right rights, without the default
        /// agent rights (agents:register, agents:data, agents:heartbeat);
        /// needs at least one --right
        #[arg(long)]
        only: bool,
        /// The person the agent works for, by their login subject (shown in the
        /// app under My hours); the token then reads that person's attention
        /// schedule
        #[arg(long)]
        owner: Option<String>,
    },
    /// Withdraw every token of one agent issued until now; other agents and
    /// tokens minted afterwards are not affected. Takes effect at once,
    /// without a restart (REQ-TOKREVOKE-001)
    Revoke {
        /// The agent id the tokens name
        agent_id: String,
        /// Who withdraws them, for the record [default: the logged-in user]
        #[arg(long)]
        by: Option<String>,
    },
}

/// `warte arch`.
#[derive(Subcommand)]
pub enum ArchCommands {
    /// Check an architecture.v1 file: exit 0 valid, 1 invalid, 2 unreadable
    Check {
        /// The architecture.v1 JSON file
        file: std::path::PathBuf,
    },
}

#[derive(Subcommand)]
pub enum ProbeCommands {
    /// Collect once and print (read-only; nothing is sent)
    Report,
    /// macOS: derive the attention schedule's `available` from the night
    /// Focus's schedule; print it, or write it with --write. Writes nothing and
    /// exits 1 if anything is in doubt (REQ-FOCUS-001)
    Focus {
        /// The night Focus: its identifier or its (localized) name
        #[arg(long, default_value = crate::probe::focus::DEFAULT_MODE)]
        mode: String,
        /// The Focus modes file (default ~/Library/DoNotDisturb/DB/ModeConfigurations.json)
        #[arg(long)]
        from: Option<std::path::PathBuf>,
        /// The attention schedule to update; only `available` changes
        #[arg(long)]
        write: Option<std::path::PathBuf>,
    },
    /// On this machine, no network I/O: each volume's free space and verdict,
    /// and what agents hold (scratchpads, target/, worktrees) with paths and
    /// sessions, as the probe last sized it (REQ-PRESSURE-002). Reads only;
    /// deletes nothing
    Pressure {
        /// `text` or `json`
        #[arg(long, default_value = "text")]
        format: String,
        /// Size the holders now instead of reading what the probe stored
        /// (slow when much is held)
        #[arg(long)]
        measure: bool,
        /// The probe's state directory (default: the platform's)
        #[arg(long, env = "WARTE_PROBE_STATE_DIR")]
        state_dir: Option<std::path::PathBuf>,
    },
    /// On an enrolled machine: collect once, sign with the enrolled key and
    /// send to the ground station (run it from launchd/systemd every minute)
    Send {
        /// The ground station's base URL, e.g. https://<host>/warte
        #[arg(long, env = "WARTE_URL")]
        ground: String,
        #[arg(long, default_value = "/var/lib/warte-probe")]
        state_dir: std::path::PathBuf,
        /// PEM CA to trust for --ground (a reverse proxy's local CA)
        #[arg(long, env = "WARTE_CA_CERT")]
        ca_cert: Option<std::path::PathBuf>,
        /// Also send a file another service here writes, signed, as
        /// `<name>=<path>` (e.g. `temper=/var/lib/temper/report.json`);
        /// repeatable (REQ-TEMPER-002)
        #[arg(long = "feed", value_parser = parse_feed)]
        feeds: Vec<(String, std::path::PathBuf)>,
    },
    /// As root, from a oneshot timer (hourly): read what only root can (SMART)
    /// and write it as JSON for the unprivileged probe. No network I/O
    /// (REQ-PROBE-012; see `warte docs probe-privileged`)
    Privileged {
        /// Where the probe reads it (the probe's `WARTE_PRIVILEGED_DIR`)
        #[arg(
            long,
            env = "WARTE_PRIVILEGED_DIR",
            default_value = "/var/lib/warte-privileged"
        )]
        out: std::path::PathBuf,
    },
    /// Offer the activity hook to each agent on this machine (Claude Code,
    /// Copilot CLI, Mistral Vibe): shows the exact change and writes it only
    /// after you confirm, backing each file up first (DD-PROBE-003)
    InstallHooks {
        /// Write without asking
        #[arg(long)]
        yes: bool,
    },
    /// Called by an agent's hooks (Claude Code, Copilot CLI, Mistral Vibe):
    /// reads the event on stdin and records only a verb ("editing",
    /// "waiting for you") for this agent. Never fails, prints nothing
    /// (REQ-PROBE-009)
    Hook {
        /// The event, when the hook's config names it rather than the payload
        /// (e.g. `agentStop`, `post_agent`)
        #[arg(long)]
        event: Option<String>,
    },
    /// On the ground station: refuse every certificate the host holds now,
    /// for reports and renewal; it needs a new token to enroll again
    Revoke {
        #[arg(long)]
        host: String,
    },
    /// On the ground station: mint a one-time enrollment token for a host
    /// (valid 15 minutes, used once; only its hash is stored)
    Token {
        /// The host name the machine's probe reports
        #[arg(long)]
        host: String,
    },
    /// On the machine: make a key here, enroll with the ground station, and
    /// keep key, certificate and CA in --state-dir
    Enroll {
        /// The token from `warte probe token`
        token: String,
        /// The ground station's base URL, e.g. https://<host>/warte
        #[arg(long, env = "WARTE_URL")]
        ground: String,
        /// Host name to enroll as (default: this machine's)
        #[arg(long)]
        host: Option<String>,
        #[arg(long, default_value = "/var/lib/warte-probe")]
        state_dir: std::path::PathBuf,
        /// PEM CA to trust for --ground (a reverse proxy's local CA)
        #[arg(long, env = "WARTE_CA_CERT")]
        ca_cert: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum AccessCommands {
    /// Grant access rights to an agent
    Grant {
        agent_id: String,
        /// Rights as resource:action pairs (comma-separated)
        rights: String,
    },
    /// Revoke access rights from an agent
    Revoke {
        agent_id: String,
        /// Rights as resource:action pairs (comma-separated)
        rights: String,
    },
    /// List access rights for an agent
    List { agent_id: String },
}

/// `<name>=<path>` for `probe send --feed`.
fn parse_feed(s: &str) -> Result<(String, std::path::PathBuf), String> {
    let (name, path) = s
        .split_once('=')
        .ok_or("expected <name>=<path>, e.g. temper=/var/lib/temper/report.json")?;
    if crate::probe::send::feed_apid(name).is_none() {
        return Err(format!("unknown feed {name:?} (known: temper)"));
    }
    if path.is_empty() {
        return Err("empty path".into());
    }
    Ok((name.to_string(), path.into()))
}

#[cfg(test)]
mod base_url_tests {
    use super::looks_like_an_item_link as item;

    // rivet: verifies REQ-OWNERACT-025
    #[test]
    fn an_item_link_is_not_taken_for_warte_s_base_url() {
        for u in [
            "https://github.com/example-org/repo/actions/runs/1",
            "https://GitHub.com/example-org/repo",
            "https://ghe.example/example-org/repo/pull/7",
            "https://ghe.example/example-org/repo/issues/7",
            "https://ghe.example/example-org/repo/commit/abc",
        ] {
            assert!(item(u), "{u}");
        }
        for u in [
            "https://hub.example/warte",
            "http://127.0.0.1:18480",
            "https://192.0.2.10:8443/warte/",
        ] {
            assert!(!item(u), "{u}");
        }
    }
}
