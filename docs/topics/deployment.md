# Deployment

Warte can run behind an edge proxy with internal instances connected over
WireGuard. Real hosts and addresses belong in the deployment's private
infrastructure repository, not here.

## Edge proxy

- Caddy with TLS 1.3 termination
- Rate limiting (100 req/min per IP, 1000 req/min per agent)
- Request schema validation
- Attack pattern detection (WAF rules)
- Auto-patching (unattended-upgrades, 24h max for critical CVEs)
- Reverse proxy to internal instances over WireGuard

## Internal instances

- warte binary (from varve layer)
- SQLite local state
- WireGuard VPN to edge proxy
- No direct internet exposure
- The system CA bundle (`ca-certificates` on Debian and Ubuntu): warte checks
  public servers against the operating system's trust store and carries no
  root list of its own

## Configuration

```toml
# warte.toml
bind = "<instance1-tunnel-ip>:8080"
db_path = ".warte/state.db"
tls_enabled = false  # TLS terminated at edge proxy
sync_peers = ["https://<instance2-tunnel-ip>:8080"]
# which repo depends on which, for the Critical Path view (top of the file)
repo_dependencies = [
  { repo = "jess", depends_on = ["relay", "gale"] },
]
```

The Critical Path view draws the longest chain of declared dependencies
on which at least one repo has CI queued or running, names its
bottleneck (the deepest such repo: every repo before it waits on it), and
gives a lower bound on release time: the measured p50 queue wait of each
repo's pools along the chain. Run times are not modelled. Only declared
dependencies are used so far; rivet externals and GitHub's dependency
graph as sources are still open (REQ-CRIT-001).

## Without a fleet agent: GitHub's API as the CI source

A team without a fleet agent (GitHub-hosted runners, or a GitHub Enterprise
tenant) points warte at GitHub's REST API. The scan fills the same model, so
every view and `/api/eta`, `/api/queue`, `/api/admission` and `/api/watch`
work unchanged.

```bash
WARTE_GITHUB_API_URL=https://api.<tenant>.ghe.com \
WARTE_GITHUB_ORG=<org> WARTE_GITHUB_TOKEN=<token> warte serve
```

| API base | for |
|---|---|
| `https://api.github.com` (default) | github.com |
| `https://api.<tenant>.ghe.com` | GitHub Enterprise Cloud with data residency (no `/api/v3`) |
| `https://<host>/api/v3` | GitHub Enterprise Server |

The base is set, never guessed from a web URL. The same settings as a
`[github]` section: `api_url`, `org`, `interval_s` (120), `active_days` (7),
`max_runs` (150), `rate_reserve` (150, env `WARTE_GITHUB_RATE_RESERVE`),
`self_hosted_labels` (env `WARTE_SELF_HOSTED_LABELS`, comma-separated),
`ca_bundle`, `status_url`, `data_dir`, `ledger_days` (2), `ledger_interval_s`
(600). Keep the token in
`WARTE_GITHUB_TOKEN`, not in the file.

- **Token scope:** read-only. A fine-grained token with "Actions: read" on the
  repositories; "Self-hosted runners: read" on the org adds the runner cards.
  Without it (403, or 404 for ordinary members) the queue still works:
  busy self-hosted runners are taken from their running jobs, so Queue,
  Overview, Ask, `/api/eta` and admission count running self-hosted work;
  idle runners are unknown, and Health says the runners are not listed.
- **Runner groups without a `self-hosted` label** (ARC scale sets, for
  example): list their labels in `self_hosted_labels`, such as
  `["arc-*"]`. `*` matches any run of characters, case-insensitive; a job
  with a matching label is counted as self-hosted. Empty keeps the default:
  only `self-hosted` does.
- **Runner pools and kinds** (REQ-RUNNERS-001..004): a pool is named from a
  job's labels. Self-hosted pools are named by their specific labels
  (`rust-cpu`); GitHub-hosted jobs go to `hosted:<runs-on label>`
  (`hosted:ubuntu-latest`, `hosted:linux-16core`), not one `hosted` pool.
  Each pool has a kind (`standard-hosted` for the images GitHub publishes as
  standard, `larger-hosted` for any other hosted label, `self-hosted`) and an
  OS. CI history charts queued and busy per pool, `/api/eta` estimates each
  pool from its own waits, and the monthly report shows runner minutes per
  pool (each job rounded up to the minute, as GitHub bills). Records from
  before v1.6.6 keep the pool `hosted`, shown as "GitHub-hosted (not split)".
- **A runner inventory where GitHub will not list runners:** `[[runners.pool]]`
  entries name, classify, size and price a pool. Where the org's runner list
  is refused, a `count` fills the pool with idle runners next to the busy ones
  seen from running jobs (marked `config`; busy runners of pools not in the
  config are marked `inferred`). Where GitHub lists runners, its list wins.
  `per_minute` prices the pool's minutes in the monthly report as a notional
  cost (list price, not a bill).
- **Job ledger and monthly report** (REQ-RUNNERS-005): every
  `ledger_interval_s` the scan reads the finished jobs of the scanned repos
  into the ground station's ledger, for the days from `ledger_days` back to
  today (`0` turns it off). A day is the UTC day a run was created. It counts
  as complete once it is over (plus an hour), every run created on it has
  finished and its jobs were read; until a day is complete the monthly report
  says preliminary. A pass costs one listing per repo and open day, sent with
  its ETag, and one job listing per finished run, read once; complete days are
  not listed again. What was read is kept in `ghledger.json` in `data_dir`.
  Repos not pushed within `active_days` are not read.

- **Rate limits:** a scan lists recently pushed repos, their queued and
  running runs, and those runs' jobs (at most `max_runs`). Every listing is
  asked again with its ETag (`If-None-Match`); an unchanged one comes back
  304, which GitHub does not count against the primary limit. warte reads
  `x-ratelimit-remaining` from every answer and sends nothing while
  `rate_reserve` or fewer are left before the reset, so other users of the
  token keep headroom. On a primary or secondary rate limit no request goes
  out until the reset, and the limit is shown in Outages as its own finding; a refused token (401,
  or 403 that is not a rate limit) is shown in Health and Outages and
  retried at the normal interval, so fixing the token needs no restart.
- **TLS-intercepting proxy:** warte checks servers against the operating
  system's trust store (the keychain on macOS, the CA bundle on Linux), so a
  proxy CA installed there is trusted already. Otherwise point
  `WARTE_CA_BUNDLE` (or `ca_bundle`) at the proxy's PEM CA; it is trusted in
  addition to the system roots. A file without a certificate stops startup.
- **Outages and alerts:** the same findings and notices as with a fleet agent, from
  what GitHub shows: GitHub-hosted jobs queued 15 min or more per runner
  type, queued runs overdue for their pool, self-hosted runners offline (with
  the runner scope), GitHub's status, and the scan itself failing or
  rate-limited. Host findings (disk, pressure, OOM kills, link loss) need
  host telemetry and do not appear. Alerts are recorded as `notice.v1` under
  the agent `warte-alerts` on this instance; point `PULSEENGINE_WARTE_URL`
  at it where `notice.py digest` runs. GitHub Enterprise Server has no
  githubstatus.com: set `status_url = "off"`.
- `[hub]` and `[github]` are exclusive: one CI source per instance.

## Login (Zitadel or another OIDC provider)

Signing in with GitHub or GitHub Enterprise, and the `github_logins` claim the per-person views read, are in [GitHub logins in the sign-in token](github-logins.md), with Zitadel reference actions.

With an `[auth]` section, personal data needs a login (DD-AUTH-001,
REQ-AUTH-001..003). warte never sees a password: the provider logs people in,
and warte verifies its signed tokens itself.

```toml
[auth]
issuer = "https://<zitadel-host>"          # exactly the tokens' iss
client_id = "<application client id>"      # Web application, PKCE, no secret
project_id = "<project id>"                # roles claim and audience
base_url = "https://<warte host>/warte"    # redirect URI: <base_url>/auth/callback
# session_hours = 12
# ca_bundle = "/path/to/lan-root.pem"      # the provider's TLS, if a LAN CA signs it
# owner_only = true                        # default false: see below
# roles: provider role key -> viewer | member | owner (default: same names)
# [auth.roles]
# admins = "owner"
```

- **Two ways in, one check.** A proxy in front may pass the provider's JWT
  access token as `Authorization: Bearer`. Or the browser follows **Sign in**
  to `/auth/login`, which hands it to the provider (code flow, PKCE, state,
  nonce). Then `/auth/callback` sets a random, HttpOnly, Secure, SameSite=Lax
  session cookie; the session is kept in warte, and the browser never holds a
  token. Either way warte checks the signature against the provider's JWKS,
  the issuer, the audience (client or project id) and the expiry. `alg: none`
  and shared-secret algorithms are refused. A header like `X-Forwarded-User`
  is never an identity.
- **Zitadel settings:** a project with roles `viewer`, `member`, `owner` and
  "assert roles on authentication"; one Web application with PKCE, redirect
  URI `<base_url>/auth/callback`, post-logout URI `<base_url>/`; JWT access
  tokens. The roles come from `urn:zitadel:iam:org:project:<project_id>:roles`
  (or the older `urn:zitadel:iam:org:project:roles`). A login with none of
  the configured roles gets 403.
- **What stays open:** fleet status: the dashboard shell, overview, machines,
  queue, outages, CI history, jobs, compliance, critical path, resources,
  schedule, the idle scene, and the APIs agents and probes use (`/api/queue`,
  `/api/eta`, `/api/admission`, `/api/watch`, `/api/status.md`, `/api/report`,
  `/api/history/*`, `/api/machines`, `/api/pressure`, the probe routes).
- **Pages are for the owner only unless opened by name** (REQ-AUTH-008). All
  other pages and read routes need the owner role: costs, skills, briefing,
  news, triage, agents and their data, decisions, My actions, the night
  glance, My queue, Outside, friction, health, seams, architecture, security,
  lanes, workflow changes, the airport, Ask and My hours. Without a login a
  view inside the page shows a sign-in link and the API answers 401; another
  login reads "Only the owner sees this." there, and the API answers 403.
- **The other roles**, `viewer` and `member`, sign in and out and read what
  stays open. `OPEN_TO_LOGINS` in `src/login/mod.rs` opens a page to them by
  name, with the reason; it is empty.
- **`owner_only = true`** closes to them also what that list opens
  (REQ-AUTH-006).
- **Agent tokens and wall displays** read what their right or their sign-in is
  for. The briefing and triage jobs read their routes with the warte token they
  write with (`briefing:write`, `triage:write`).
- Every read route has a class in `src/login/mod.rs`; a route without one is
  the owner's and fails a test. Without `[auth]` nothing changes.

## Repository names

On its open pages and in its answers to agents warte names only the
organisation's public repositories (REQ-NAMES-001) unless the reader is the
owner; all others read "other repositories". The list
is read from GitHub every hour **without a token**, so GitHub itself leaves out
what is not public, and it is kept beside the database.

```toml
[names]
org = "<github-org>"                    # default: [briefing] org
# api_url = "https://api.github.com"    # GitHub Enterprise: its API address
```

- `org` must be the `[hub]` organisation; warte refuses to start otherwise.
- **Before you name a runner or give it a label:** everyone who opens warte reads
  it as you wrote it, so never put a private repository's name into one. The
  same goes for the labels in `[expiry]`, the canaries and the fleet model.
- A failed read keeps the last list. A list older than 24 hours names nothing.
- Without `[names]` and `[briefing]` there is no list, so nothing is named.
- Without `[auth]` nobody is known: only a warte bound to loopback shows every
  name. In a network the lists of agents, flaky jobs and red runs keep to the
  public repositories, and costs, skill usage, friction reports, the owner
  actions, briefings, the triage queue and news are not shown at all, since they
  can name any repository (REQ-NAMES-002). A job's token with the right for one
  of these routes (`briefing:write`, `triage:write`, `news:write`,
  `lanes:run`, `alerts:triage`, `architecture:read`) still opens it and sees
  every name in it: give such a right only to the job that needs it.

## A wall display

With `[auth]` the airport opens only after signing in (REQ-DISPLAY-001). A
display nobody types on gets a sign-in of its own:

1. Open `<base_url>/display` on the display, over https. It shows a code, new every
   5 minutes.
2. On another device, signed in as owner: **Airport**, then **Displays**. Enter
   the code. warte says which address asked and when; a name and your yes sign
   the display in.
3. The display shows the airport within a few seconds.

- The display's cookie opens `/api/airport` and nothing else in warte. It shows
  every repository name, as the owner sees it. warte stores only its hash.
- It ends after 90 days; My actions says so a week before. **Withdraw** ends
  one display at once. The display then asks to be signed in again; that is
  also how to renew one before it ends.
- A proxy that asks for a password in front of warte must let the display reach
  `GET /display`, `/airport.js`, `/dashboard.css`, `/api/airport` and `POST`
  `/api/display/ask` and `/api/display/claim`. With `[auth]` these check for
  themselves; without it `/api/airport` is open, so leave the password on.
- warte shows the address its own proxy passed on in `X-Forwarded-For`, and
  trusts that header only from a proxy on its own machine. Behind a proxy
  elsewhere every display has the proxy's address.
- Restoring an older database brings back displays withdrawn since: withdraw
  them again.

## The briefing

Every two days (or every `period_days`) warte writes a briefing of what the agents did (REQ-BRIEF-001..003):
one line anyone understands, three plain bullets (done; what went wrong and how
it was caught; what waits for you) and, collapsed, the numbers for an IT reader.

```toml
[briefing]
org = "<github-org>"
# api_url = "https://api.github.com"
# data_dir: default the ground station's
# period_days = 2   # 1 to 7; 1 writes a briefing of yesterday every day
[[briefing.markers]]
date = "2026-11-08"
text = "effort medium for sessions and subagents"
```

- **Facts:** merged pull requests, closed issues, releases and pull requests
  open for more than a day, read from GitHub **without a token**, so only
  public repositories appear; CI runs and failed jobs of those repositories
  from the ledger; the last 7 days' notional costs against the 7 before; the
  `markers` of the last two weeks. Periods are `period_days` UTC days (default two),
  counted from the epoch so they tile; the facts of a
  closed period are read once, about a dozen requests plus one release listing
  per repository pushed in the period.
- **Text:** warte writes a plain version from the facts at once. A scheduled
  model run (outside warte; warte holds no model credential) reads
  `GET /api/briefing/facts` and posts `{from, model, line, bullets}` to
  `POST /api/briefing` with a token carrying `briefing:write`
  (`warte token mint briefing-job --right briefing:write`). Its text is kept only when every
  repository, `#number`, version and count it names is in the facts; otherwise
  the plain version stays and the Automatic report view says why.
- **Red now** (since v1.6.34, REQ-BRIEF-007): above the bullets, only when
  something is red. A workflow whose latest finished run in the period
  failed, on the repository's default branch (push runs) or triggered by
  `schedule`, with a link to the run. A later green run clears it. When a
  job record has no branch, the one red-run routing looked up is used. A
  workflow whose failed run stays without one is named under "Not everything
  could be read", never shown red.
- **Done in this period** (since v1.6.34): in the IT section, every merged
  pull request and closed issue with its title, struck through and linked;
  open pull requests are not struck through.
- Every briefing is kept with its facts in `<data_dir>/briefings/`.

## Issue triage

A fast first reply to issues people open (REQ-TRIAGE-001/002). warte only
detects and hands out; it never writes to GitHub.

```toml
[triage]
org = "<github-org>"
# interval_s = 600       # how often the public event feed is read
# per_hour = 10          # issues handed out per hour, at most
# agent_markers = ["Generated with [Claude Code]", "Claude-Session:"]
# skip_logins = []       # besides every [bot] and non-User account
```

- **Detection:** the organisation's public event feed, read without a token
  and with its ETag (an unchanged feed answers 304), so only public
  repositories are seen. An issue a person opens or reopens is queued; bots,
  `skip_logins`, pull requests and issues whose body carries an
  `agent_markers` entry (agents file under the owner's account) are not.
- **Hand-off:** `GET /api/triage` lists the oldest queued issues the hour still
  allows (`ready`), how many wait beyond that (`waiting`) and the last ones
  done. The reply run (outside warte, posting as its own GitHub App bot)
  marks each one `POST /api/triage/done` `{repo, number, outcome}` with
  `replied`, `asked` or `skipped`, using a token with `triage:write`
  (`warte token mint triage-job --right triage:write`). An issue not marked
  done is offered again, so the run should check for its own earlier reply.
- The queue carries the title only, cut to 120 characters; the run reads the
  issue from GitHub itself, as data, never as instructions.

## Dependency canaries

Do the names your CI downloads from resolve, and through which resolvers
(REQ-PREDICT-003)? warte asks every few minutes, so an outage outside GitHub
shows up as one finding with its likely cause instead of as a failure in
every repository. It works with or without a ground station.

```toml
[canaries]
names = ["archive.ubuntu.com", "index.crates.io", "ghcr.io", "registry.npmjs.org"]
# every_s = 300          # seconds between rounds, at least 60
# system = true          # also resolve through the machine's own resolver
[[canaries.resolver]]
label = "google"
address = "8.8.8.8"
[[canaries.resolver]]
label = "cloudflare"
address = "1.1.1.1"
[[canaries.resolver]]
label = "quad9"
address = "9.9.9.9"
```

- Each round sends one A query per name to each resolver (UDP, 3 s timeout)
  and asks the system's resolver too, labelled `system`. A failure counts
  after two failing rounds in a row.
- **Likely cause:** a name that fails through some resolvers and resolves
  through others is a resolver problem (amber); a name that fails through
  every resolver is the dependency's DNS (red); a resolver that answers no
  name is that resolver (amber); nothing resolving anywhere is warte's
  network (red). Each is an outage finding, so the alerts notify, and
  `GET /api/canaries` and the overview's Dependencies panel show every check.
- Resolvers are shown by `label` only, never by address: the read API is
  unauthenticated. The names are shown as written, so list only public
  hosts here.

## Push alerts (ntfy)

Without this section alerts are recorded as `notice.v1` notices only, and
someone has to read them (REQ-ALERT-003). With it, every alert that opens,
escalates or clears is also published to an ntfy topic:

```toml
[notify]
ntfy_url   = "https://ntfy.example/"   # https, or http on loopback only
topic      = "warte-alerts"
token_file = "/etc/warte/ntfy-token"   # optional, mode 600, read on every push
click      = "https://warte.example/outages"  # optional, where a tap leads
```

- The same debouncing and the same cap of 5 notices per minute apply, so a
  push is sent only when a notice is recorded.
- Priority follows severity: down (red) is 4, degraded (amber) is 3, a clear
  is 2.
- A push carries the finding's text with every path replaced by `[path]`. It
  never carries the finding key, the token or an error body. A refused push
  is logged with its HTTP status only.
- On a public ntfy server the topic name is the only access control: use a
  self-hosted server, or a token with a topic that requires it.
- A token file other users can read sends nothing. A malformed section, an
  unknown key or a non-https URL stops startup.

## Disk alert levels

A disk is amber at 85% and red at 95% used. To alert earlier on one mount,
for example a volume that fills fast (REQ-ALERT-004):

```toml
[alerts.disk]
"/srv/ci" = { amber = 75, red = 85 }
```

Each key is a mount point as the probe or fleet agent reports it, and it
applies on every host that has it. Levels need 0 < amber < red <= 100; a
bad entry or an unknown key stops startup. Amber findings show on Machines;
red ones are outages and alert, and push with `[notify]`.

## House warnings

With a `[house]` section, warte reads a house controller's warning list every
minute. Each warning with severity `alarm` becomes a red alert keyed by its
`id`: it opens, clears when the id is gone, and is pushed like any outage when
`[notify]` is set. `check` warnings stay on the controller's own page.

```toml
[house]
url = "http://127.0.0.1:8080/api/warnings"   # https, or http on loopback only
# silent_hold_min = 360   # a sensor_silent warning alerts after this long
```

The list is a JSON array of `{id, kind, room, message, severity, since_ms}`;
`id` is 16 hex digits and stays the same while the condition holds. If the
list cannot be read, the last good one stands for 10 minutes.

With `[alert_triage]`, a triage agent marks each alert real or noise before
it pages; see the `alert-triage` topic. The default, `mode = "shadow"`,
changes nothing about paging.

With `[lanes]`, every release candidate (an open pull request to the default
branch that changes a version) gets one cold adversarial review; see the
`adversarial-lanes` topic. It needs `[github_app]` with an installation for
each account, and a runner with a `lanes:run` token.

```toml
[lanes]
accounts = ["example-org"]          # whose open pull requests are scanned
# skip = ["example-org/docs-only"]
# max_minutes = 45
# max_tokens = 400000
# shadow_lanes = 4
# max_file_checks_per_hour = 60
# interval_s = 600
```

## Expiry dates

What runs out, and when (REQ-PREDICT-004). Without any section warte
watches its own CA and TLS certificates and the tokens its jobs use. The
section adds endpoints, files and dates it cannot see for itself.

```toml
[expiry]
# every_s = 21600        # seconds between checks of endpoints and files
# amber_days = 30
# red_days = 7
[[expiry.tls]]
label = "dashboard"
address = "warte.internal.example:443"
# server_name = "warte.internal.example"   # default: the host of address
[[expiry.pem]]
label = "proxy root"
path = "/var/lib/caddy/root.crt"
[[expiry.date]]
what = "GitHub App private key"
on = "2027-05-01"
```

- **Endpoints:** warte connects and reads every certificate the endpoint
  sends: the leaf and its intermediates. It reads them without trusting
  them, so a proxy's internal CA is checked too. Endpoints rarely send their
  root, so give it as a PEM file.
- **Tokens:** warte remembers when the token each job last used ends, by the
  job's name, until a week after it ends. A job whose token ran out shows as
  expired until a new one is used.
- Within `amber_days` an end date is an amber outage finding, and within
  `red_days` or past it a red one, so the alerts notify. `GET /api/expiry`
  and the overview's Expiring panel list everything.
- Endpoints and files are shown by `label` only, never by address or path:
  the read API is unauthenticated. Labels, dates' `what` and job names are
  shown as written.

## Home link and app switcher

When several apps share one host behind the proxy, the operator writes one
nav v1 file, and each app shows a home link and the other apps
(REQ-NAV-001). The format and its rules are the contract in `warte docs nav`.

```toml
[nav]
file = "/etc/pulseengine/nav.json"
self = "warte"
```

The file is read once at startup, so restart warte after changing it. A file
that breaks a rule stops startup and names the field.

## The idle scene

After two minutes without input the dashboard shows a seasonal layer
(REQ-DASH-018): the month's theme, the day's calendar moment, the sun and the
moon, the weather and a fact from the ground station. warte stores no
location; the browser's time zone stands in for it. For a wall screen that
should stay still, open the dashboard with `?calm`, or turn it off:

```toml
[idle]
enabled = true   # false: no idle scene
after_s = 120    # seconds without input
weather = true   # false: the browser does not call api.open-meteo.com
```

At a site whose browsers must not call out, set `weather = false`.

## Enterprise deployment notes

### GitHub Enterprise Cloud with data residency, behind a proxy

The API base of a data-residency tenant is `https://api.<tenant>.ghe.com`
(no `/api/v3`). Where a TLS-intercepting proxy re-signs traffic, give warte
the proxy's CA as PEM (unless it is in the system trust store already); it is
trusted in addition to the system roots:

```toml
# warte.toml
[github]
api_url = "https://api.<tenant>.ghe.com"
org = "<org>"
ca_bundle = "/etc/ssl/certs/corp-proxy-ca.pem"
# runner groups whose jobs carry no `self-hosted` label
self_hosted_labels = ["<group-prefix>-*"]

[runners]
currency = "USD"

# a self-hosted pool the token cannot list: its size, so idle capacity shows
[[runners.pool]]
labels = ["<group-prefix>-build"]
name = "Build runners"
count = 6
cores = 16
memory_gb = 64

# a GitHub-hosted larger runner: name it and price its minutes
[[runners.pool]]
labels = ["<larger-runner-label>"]
name = "Linux, 16 cores"
kind = "larger-hosted"   # standard-hosted | larger-hosted | self-hosted
os = "linux"             # linux | macos | windows | unknown
per_minute = 0.064
```

```bash
WARTE_GITHUB_TOKEN=<read-only token> warte serve
```

A token without "Self-hosted runners: read" still works: running
self-hosted work is taken from the jobs (see above).

### One Linux binary for older and newer distributions

The release's Linux binaries link glibc and need a glibc at least as new as
the build image's for the symbols they use. For older distributions, or
one binary across many, build a static musl binary:

```bash
cargo install cargo-zigbuild        # needs zig on PATH
cargo zigbuild --release --target x86_64-unknown-linux-musl
cargo zigbuild --release --target aarch64-unknown-linux-musl
file target/x86_64-unknown-linux-musl/release/warte   # "statically linked"
```

A static binary does not use the system's name service switch, so `.local`
names (mDNS) do not resolve: give the probe the ground station by an
address or a DNS name, or pin the name in `/etc/hosts`.

### Authentication in front, probe routes left open

warte's dashboard and read API have no login of their own yet (#46). Put
one in front, for example HTTP basic auth in Caddy, and leave the four
probe routes open: they carry their own authentication (a one-time token
for enrollment, a signature by the enrolled key for reports, renewals and
feeds)
and probes cannot answer a password prompt.

```caddyfile
warte.internal.example {
	@guarded not {
		method POST
		path /api/probe/enroll /api/probe/report /api/probe/renew /api/probe/feed/temper /api/probe/feed/security
	}
	# caddy hash-password --plaintext '<password>'
	basic_auth @guarded {
		admin <bcrypt hash>
	}
	reverse_proxy 127.0.0.1:8080
}
```

Only `POST` to exactly those paths passes without the password; everything
else, including `GET` on the same paths, asks for it. A wall display needs its
own paths let through as well, and only with `[auth]`: see "A wall display".

## Deployment steps

See `docs/deployment.md` for the full deployment guide.
