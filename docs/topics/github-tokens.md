# Per-agent GitHub tokens

REQ-GHTOKEN-001..004, since v1.6.37 (#189).

An agent trades its warte token for a GitHub token that lasts one hour and
reaches only the repositories the operator assigned to it. warte mints the
token from a GitHub App; the App's private key stays on the warte host. The
pattern is octo-sts', with warte as the identity provider.

## Operator setup

1. Create a GitHub App with repository permissions contents, pull requests
   and issues (write) and actions and metadata (read), and install it on the
   account. Note the App id and the installation id.
2. Put the App's private key on the warte host, readable by warte's user only
   (`chmod 600`). warte refuses to start the broker if group or others can read it.
3. Add to warte's config:

```toml
[github_app]
app_id = 123456
installation_id = 7890123
account = "your-org"            # repositories are under it, or a listed installation's account
key_path = "/var/lib/warte/github-app.pem"
# optional:
# permissions = { contents = "write", pull_requests = "write", issues = "write", actions = "read", metadata = "read" }
# per_agent_per_hour = 12
# global_per_hour = 300
```

   The App can be installed on more than one account (REQ-GHTOKEN-006). Keep
   the pair above and list the others; the same `app_id` and key serve all:

```toml
[[github_app.installation]]
account = "example-user"
installation_id = 7890456
```

   Each account and installation id may appear once. An agent's repositories
   must all be under one account, and its token is minted from that account's
   installation: a token never reaches two accounts. `warte agents repos set`
   refuses repositories under different accounts, or under none configured.

   `permissions` may only lower that set, with one addition: `checks = "read"`,
   so agents can read check runs on private repositories (REQ-GHTOKEN-010).
   It is in no default. GitHub refuses the whole token when an installation
   has not accepted a permission the token asks for, so first give the App
   checks read and accept the change on every installation, then list the
   full set, for example
   `permissions = { contents = "write", pull_requests = "write", issues = "write", actions = "read", metadata = "read", checks = "read" }`.
   `checks = "write"` is refused. `actions = "write"` is refused here: it is
   granted per agent. Any `workflows` is refused everywhere.
4. Give each agent that needs tokens the right, and assign its repositories, on the host:

```sh
warte token mint my-agent --right github:token
warte agents repos set my-agent your-org/repo-a your-org/repo-b
warte agents repos grant my-agent actions:write    # only if it must re-run jobs (through warte)
warte agents repos list
```

An agent that only reads (a nightly fetch, an org-wide scan) gets `read-only`:
its tokens carry `contents: read` and `metadata: read` and nothing else,
whatever `permissions` says. Only a read-only agent may reach every repository
of an account, with `--all`; its tokens name no repositories and reach the
whole installation: every repository the App's installation on that account
can reach, private repositories included. `--all` is an operator setting;
check which repositories the installation covers before using it. `read-only` excludes `actions:write`, and cannot be taken back while `--all` holds; setting a list
again ends `--all`.

```sh
warte agents repos set reader your-org/repo-a
warte agents repos grant reader read-only
warte agents repos set reader --all your-org     # every repository of your-org, read only
```

### Re-runs through warte (since v1.6.72)

No token warte hands out carries `actions: write` (REQ-GHTOKEN-009, owner
decision 2026-12-03): a token with it could also start, cancel or delete runs
for an hour. The `actions:write` grant instead lets the agent ask warte to
re-run a run:

```sh
warte agent rerun --repo your-org/repo-a --run 123456789 \
  --reason "E2E timed out on a slow runner"
```

warte re-runs the failed and cancelled jobs of the run (GitHub's
rerun-failed-jobs) when all of these hold, and refuses with the reason
otherwise, re-running nothing:

- the repository is assigned to the agent and inside its `actions:write`
  grant (403);
- a reason is given: one line, at most 200 characters (422; since v1.6.77);
- no agent re-ran the run before, whichever agent asked (429): a further
  re-run is the owner's (once since v1.6.77, twice before);
- the run completed with `failure`, `cancelled` or `timed_out` (409);
- the run was not started by hand or from outside: `workflow_dispatch` and
  `repository_dispatch` runs stay the owner's (409).

warte mints a token with `actions: write` for that one repository, reads the
run and its job list, asks for the re-run and revokes the token; the token never leaves
warte. Each re-run is a `rerun.v1` row on the agent with the reason and the names
of the failed, cancelled and timed-out jobs it restarted, a `rerun` line in
the audit log naming both, and a line under My actions for 7 days. Exit 0 when re-run, 1
when refused, 2 when warte cannot be reached. The App itself needs
`actions: write` for this. A re-run of a failed tag-push release run starts
its failed jobs again, publish jobs included; that is the known residual.

A grant can be limited to some of the agent's repositories with `--repo`
(repeatable); warte then re-runs only in those. Granting again replaces the
list.

```sh
warte agents repos grant my-agent actions:write --repo your-org/repo-a
```

No agent gets `workflows: write` (owner decision, 2026-12-02): workflow files
change through the owner's own push. `grant … workflows:write` is refused. A
grant stored by an earlier warte is listed as `workflows:write withdrawn, not
minted` and never minted; `warte agents repos revoke <name> workflows:write`
clears it from the listing.

Agents can never set or widen their own repositories: there is no HTTP route
for it, and `register` does not touch it. Each agent's warte token file must be
unreadable to other agents: a stolen warte token with `github:token` is an hour
of write access to that agent's repositories at a time.

## On the agent

```sh
export WARTE_URL=https://host/warte WARTE_TOKEN_FILE=~/.config/warte/token
GH_TOKEN=$(warte agent github-token) gh pr list
git config --global credential.https://github.com.helper '!warte agent git-credential'
```

An agent behind a sandbox network proxy reaches warte through that proxy. Some
proxies cannot resolve mDNS names (`*.local`): the CONNECT hangs while the same
host's address works. Give `WARTE_URL` a name the proxy can resolve, or add the
host to `/etc/hosts` on the machine the proxy runs on.

`warte agent github-token --repo your-org/repo-a` narrows to fewer
repositories; `--json` prints the expiry and permissions too. The git helper
answers only for https on github.com. Nothing is written to a file; a repeated
request within the hour gets the same live token back, once GitHub confirms it
still accepts it (`GET /rate_limit`, which does not count against the rate
limit). Any other answer, or none within 5 seconds, mints a new one (since
v1.6.81). The old token is never handed out again, and the next sweep
revokes it.

## What warte keeps

- Issued tokens in memory only, never in the database, a file or a log.
- `github-tokens.jsonl` next to the database: time, agent, outcome (issued,
  reused, refused, revoked), repositories, permissions, expiry, reason. Never
  the token or a hash of it. Each record is one line, written in one piece
  (since v1.6.66). Earlier versions could interleave records written at the
  same moment; a reader skips a line that does not parse.

Every minute warte revokes the live tokens of an agent whose row was removed
(`warte agents rm`), whose repositories were narrowed or cleared, or whose
actions grant was taken back. A restart forgets live tokens; they expire
within the hour.

`warte agents repos drop <name>` drops an agent's live tokens at once: none
is handed out again, the next sweep revokes them on GitHub, and the agent's
next request gets a new one (since v1.6.81).

## API

`POST /api/agents/{name}/github-token`, bearer: the agent's warte token with
`github:token`, whose agent name must equal `{name}` (`agents:any` does not
lift this). Optional body, which may only narrow:

```json
{"repositories": ["your-org/repo-a"], "permissions": {"contents": "read"}}
```

200: `{"token", "expires_at", "repositories", "permissions"}` with
`Cache-Control: no-store`. 403: not this agent, no right, no agents row, no
repositories assigned, or more than assigned asked for. 429: the hourly limit.
502: GitHub refused, could not be reached, or granted more than asked (that
token is revoked at once). 404 without `[github_app]`.
