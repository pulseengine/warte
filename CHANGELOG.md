# Changelog

Newest first. Releases up to v1.3.0 were merged while the rivet CI gate was red (#34); their "Cuttable" claims were checked only by a local rivet.

## v1.6.89 — 2026-12-29

One database migration (030, only adds a table and an index). To go back to v1.6.88, stop warte and run `warte schema-back --to 29` with this version first; nothing stored is lost. The index stays and does no harm. Take a backup before the update all the same. Memory: `warte serve` release build on an empty loopback test instance over plain HTTP, 8 runs each, after 4000 admission requests and 400 reads (without CI data, admission and queue answer 503): 30392 KB (v1.6.88) and 32112 KB (v1.6.89) median resident set when loaded, 29288 and 31808 KB idle; single runs of both versions lie between 28320 and 32624 KB when loaded. With 8670 invented stored rows and 180 page loads, 3 runs each: 70144 and 63120 KB.

- **The way and Releases are in the code, not open** (REQ-WAY-006). Both pages stay out of the menu and are planned for v1.6.90; with `[way]` in the config warte only reads the projects and writes to its log what it read.
- **Owner steps are stored only through their own route and stay as posted** (REQ-OWNERACT-036). `POST /api/agents/{id}/data` answers 403 for `owner-action.v1`; `warte agent action post` and `withdraw` work as before. For another command, withdraw the step and post a new one. Memory: none kept.
- **Decisions and My actions load faster when many notices are stored** (REQ-STORE-006). An index on kind and time replaces a sort on every load. Memory: none kept; on disk one index entry per stored row.
- **The list no longer misses an open decision when many newer notices are stored** (REQ-DECIDE-015). The pages for decisions, My actions and the night glance read every decision, answer and owner step. Before, they read the newest 5000 notices of every kind. Memory: only rows of decisions are read, for the time of one request.
- **My actions counts the outdated steps it leaves out** (REQ-OWNERACT-031), each by name without its command. "No decision waits for you." now reads "No decision card is open.": a briefing can still wait for an OK. Limits: a stored decision that no longer parses is left out without a word.
- **A decision can carry a diagram and a background page** (REQ-DECIDE-014). An agent posts `notice-attachment.v1` beside its decision: 2 to 6 steps, drawn as boxes with arrows, and a Markdown page that stays folded until you open it. The list says that there is background and how long it takes to read. The page is shown as text with simple formatting; HTML and images are not run or loaded. No migration. Memory: nothing is kept in memory.
- **Decisions show by project or by time** (REQ-DECIDE-013). Projects gives each project its own column, urgent ones first, then the ones you starred; Timeline sorts them into Urgent, Today, This week and Older. Finished decisions open read-only with your answer. Stars are kept per login on the server. There is a place for the shared goal and each project's next step, empty until warte has them. Migration 030 adds one table for the stars. Memory: nothing is kept in memory.
- **Decisions and chores are a short list, and open one at a time** (REQ-DECIDE-012). Each item is one line with its title, who asked, its age, the minutes a decision takes to read, and Open. An opened item fills the page in large type with Previous, Next and Back; "Go through them one by one" starts at the first. A decision's answer buttons work after the tick "I've read this"; a chore shows its steps in words. A reload stays on the item, and buttons that can't be used are dimmed. Only the opened item counts towards the reading time an agent gets with the answer.

## v1.6.88 — 2026-12-26

One database migration (029, only adds tables). To go back to v1.6.87, stop warte and run `warte schema-back --to 28` with this version first; nothing stored is lost. Take a backup before the update all the same. Memory: `warte serve` release build on an empty loopback test instance over plain HTTP, 8 runs each, after 4000 admission requests and 400 reads (without CI data, admission and queue answer 503): 30888 KB (v1.6.87) and 31576 KB (v1.6.88) median resident set when loaded, 30824 and 31296 KB idle.

- **Pages are for the owner only unless opened by name** (REQ-AUTH-006 to 008). With `[auth]`, every page and read route needs the owner role unless `src/login/mod.rs` names it as open, with a reason. Other logins sign in and out and read what is open to everybody. What agent tokens and wall displays read stays as it is.
- **The briefing goes both ways** (REQ-DAYNOTE-001 to 004). An agent with the new right `day_note:write` writes up to five lines for the day; they reach the other agents when the owner sends them, or at once with `[day_note] without_ok = true`. The shared goal has its own versions and only the owner changes it. When asked, at most once every 6 days, the agents answer four questions on one page. A table there shows for each agent which goal version it last read, its next release as rivet counts it (`warte agent next-release <release>`), the project's own goal for that release, also from rivet (the artifact tagged `release-goal`), and whether its answer is missing; an old or unread goal is marked. The owner can take back a note that went out without an OK. One agent may write 20 notes and propose 20 goals a day. `warte agent day-note` prints the current briefing, or the last copy when warte can't be reached. The automatic report that was called Briefing is now "Automatic report". Migration 029 adds seven tables; to go back to v1.6.87, stop warte and run `warte schema-back --to 28` with this version first (REQ-STORE-005); nothing stored is lost. Memory: nothing is kept in memory.
- **What warte can't read, it says** (REQ-OWNERACT-032). When the database or the CI ledger can't be read, My actions, Decisions, the header, the night glance and the other pages say so in place of an empty list, and the APIs answer with an error (503, some 500). Until warte can read again it leaves stored states as they are and counts no red main as fixed. An answer, an approval or a push report that can't be checked or stored gets 503, and `warte push-helper` tries again. Not covered: the machine history (charts and forecasts), briefings, reports and job states, which warte keeps in files of their own, still read as missing when their file can't be read; a forecast alert can then close too early. A single stored row or ledger line that no longer parses is left out. Memory: none.
- **A Done that could not be stored stays visible** as "not saved" on My actions (REQ-OWNERACT-033). Memory: none.
- **An approved workflow change merges only behind required checks** (REQ-WFPUSH-007). warte counts those from rulesets and from classic branch protection together, and merges nothing when it can't read one of the two. Where `[github_app]` is set up for the account it reads with a `metadata`-read token of that App; without one GitHub allows 60 reads an hour.
- **A workflow change goes into the approved branch only** (REQ-WFPUSH-008). One that conflicts with its base branch, or whose base branch was changed, goes back to the agent, and warte reads the base again directly before and after the merge. It records a merge when GitHub shows it, whoever merged it; a change that GitHub's merge queue took is recorded as merged at once. A merge by the App that warte did not ask for is a critical finding.
- **A failed release counts although its record names no tag** (REQ-ROUTE-012). The night glance uses the tag that routing looked up, for the last 7 days and for public repositories, and judges each release workflow of a tag on its own.
- **Registering one name at the same time no longer makes several agents** (REQ-API-008). Registration looked for the name and then inserted a row as two statements, so registrations that arrived together (session-start hooks firing at once) each inserted one. The row is now created by one statement that checks for the name, and every concurrent caller gets the same row. Rows duplicated by older releases stay until the operator merges them: `warte agents merge <from-id> --into <into-id> --reason ...`, run on the ground station host, moves every data row of the duplicate to the other row and then removes the duplicate's agent row. No data row is deleted. It refuses rows of different names, and a duplicate that holds access policies, and logs to agents-removed.jsonl. The routing warning for a contested repository now names the agent row ids and is logged when the set changes, not on every routing pass and inbox read.
- **A countdown and Undo act only on their own press** (REQ-OWNERACT-027). With two tabs open, an Undo in the older one no longer takes back the later answer, and a countdown whose card has left the page sends nothing. For an earlier press warte answers 409.
- **The daily red-main test tries further runs and reports when it had none to test with** (REQ-ROUTE-011).

## v1.6.87 — 2026-12-23

v1.6.86 was not released. Two database migrations (027 displays, 028 token withdrawals): an older warte does not start on the database afterwards, so back it up before the update. Memory: `warte serve` release build on a loopback test instance over plain HTTP, 3 runs each, after 4000 traced admissions and 400 reads: 28891 KB (v1.6.85) and 31728 KB (v1.6.87) mean resident set when loaded, 28603 and 31483 KB idle.

- **Only public repositories are named** (REQ-NAMES-001, REQ-NAMES-002). On open pages and in answers to agents, everyone but the owner sees the names of the organisation's public repositories; all others read "other repositories". The list comes from GitHub every hour, without a token. `[names]` sets the organisation. An agent always sees its own repository. A shortened list says how many rows it leaves out, in agent, trace, flaky and red-run lists also as the header `X-Warte-Omitted`.
- **Without a login, a warte in a network closes some routes** (REQ-NAMES-002): costs, skill usage, friction reports, owner actions, briefings, the triage queue and news. A job's token with the right for one of these routes still opens it and sees every name in it, so give such a right only to the job that needs it. A warte bound to loopback shows everything as before.
- **Answers say as whom warte saw you** (REQ-NAMES-003): the header `X-Warte-Caller` and the field `caller` on the seven routes agents ask. `warte admit` and `warte watch` say when their token was not accepted; the exit code is unchanged. An agent can no longer be named `anonymous` or `signed-in`.
- **The airport opens after signing in, and a wall display gets a sign-in of its own** (REQ-DISPLAY-001). Open `/display` on the display, enter its code on another device as owner, and confirm. That sign-in opens the airport's data and nothing else, ends after 90 days, and can be withdrawn by itself. **After the update a display asks to be signed in once.** A proxy that asks for a password must let through `/display`, `/airport.js`, `/dashboard.css`, `/api/airport`, `/api/display/ask` and `/api/display/claim`.
- **`warte token revoke <agent>` withdraws the tokens of one agent** (REQ-TOKREVOKE-001), at once and without a restart; every other agent's token keeps working.
- **`[auth] owner_only`** (REQ-AUTH-006), off by default, keeps every signed-in view for the owner role. Set it if other people can sign in to your warte.
- **The overview and the agents page no longer fail on a short id**: an `instance_id`, or the id of an imported agent, with fewer than eight characters.
- **My queue and Outside are for the owner role** (REQ-PRREVIEW-006, #240). `GET /api/reviews` and `GET /api/outside` answer 403 to another signed-in person, and My actions leaves out the pull requests from the queue for them. A queue for each person is still to come.

- **The Agents page says when cards don't arrive** (REQ-AGENT-WATCH-001). A heartbeat may carry how many cards a session could not deliver, and since when. The owner sees them there from 30 minutes on, and also a project with new CI runs whose session is not heard from. "Last seen" now shows the date. Memory: one small entry per agent with waiting cards.

- **A silent agent no longer shows as healthy** (REQ-AGENT-WATCH-002). Until now one heartbeat was enough for good. The pages say "heard from" up to 15 minutes after the last heartbeat, then "not heard from", in grey.
- **The API document is complete** (REQ-API-DOC-001, #198). `/api/openapi.json` lists every read route, and which need a login or a token right.
- **All dashboard times are in your own time** (REQ-DASH-TIME-001, #276): Outside, alert triage, the charts and the Agents page showed UTC, partly without saying so.
- **How to contribute** (REQ-CONTRIB-001, #199): CONTRIBUTING.md, issue forms and a pull request template.
- **Docs: taking over an existing pull request** that changes workflow files (#274).

## v1.6.85 — 2026-12-19

No database migration. Memory: `warte serve` release build on a loopback test instance over plain HTTP, 3 runs each, after 4000 traced admissions and 400 reads: 28075 KB (v1.6.84) and 28597 KB (v1.6.85) mean resident set when loaded, 27771 and 28315 KB idle.

- **Text you act on shows in full** (REQ-SEC-007). warte refuses an owner action that contains a character that would not show on the page, and names the field and the character. Where such a character is in a decision or in an item stored earlier, the page shows its code, for example `[U+200B]`; a copied command carries the code too. Most text in other languages and emoji are unaffected; `docs/topics/owner-actions.md` lists the exceptions.
- **A Done survives a reload** (REQ-OWNERACT-027). Pressing Done or Didn't work sends it to warte at once, and warte holds it for 10 s before the agent can read it. The card changes colour immediately, a reload shows the countdown still running with Undo, and closing the page no longer loses the answer or the note. On decisions, Details now stands clear of the answer buttons.

- **My actions keeps its tabs after a refresh, and a refresh no longer takes over another view** (REQ-OWNERACT-026). When the list refreshed itself, all four tabs' lists showed at once and clicking a tab changed nothing until the view was opened again. And when another view was opened while a refresh was loading, My actions came back in its place.
- **A red main is noticed even when its run was recorded without a branch** (REQ-ROUTE-008 to -011). This needs `[routing]` in the config; without that section warte looks up no branches and sends no red-main notices. warte can call a failed push a red main only when it knows the run's branch, and it skipped a record without one, so a red main could stay unseen. warte now reads the missing branch from GitHub, one read for each run it needs, and remembers it. `warte ci-agent` sends the branch. If branches cannot be read for 10% or more of the workflows with a failed run, the coordinator is told. Once a day a planted red run goes through the whole path, and a missing notice is reported. A red main reaches the coordinator one hour after its agent was told (`escalate_main_after_h`), and the same error in several repositories within 15 minutes is one notice. Escalations now show in the coordinator's `warte agent inbox`; until now they were only stored.
- **A moved file is listed under its old and its new path** (REQ-WFPUSH-001, REQ-QUEUE-006). The workflow-change page and `warte admit --trace` list both, and the diff shows the moved lines.

- **A kept-alive job that runs again is no longer a failed job** (REQ-PROBE-022). launchd restarts a job with KeepAlive whenever it exits, so the exit it reports while the job runs is the previous run's. The drift findings flagged such jobs (an ssh tunnel restarted after exit 255) as failed. They now raise no finding, and the Machines view shows them as running with the last restart's exit. A kept-alive job that is not running still raises one, and so does any other job whose last run failed. A conditional KeepAlive (restart only after a failed exit) counts as kept alive. The probe samples every 60 s, so a job that crashes within seconds of each start can be seen running and pass; a restart-rate rule would need the probe to read launchd's run count. Reports from older probes carry the fields this needs, so the change takes effect when the hub updates.

- **Sign-in returns to the view you started from** (REQ-AUTH-005). Every Sign in link on the dashboard now sends the current view (for example `#my-actions` or a machine's page), and the sign-in callback returns there instead of the start page. A back that is not a local path still lands on the start page.
- **Reading recent CI days no longer parses whole months** (REQ-MEM-002). My actions (on every load and 30 s refresh), the alerts tick and the fleet view read every day file of the current month, and the previous one, to use a few days, holding the ledger lock meanwhile. They now read only the days in range, after the lock is released. On 120000 records in 30 days, one day takes 3.1 ms instead of 117 ms and parses 1.2 MB of records instead of 35.6 MB. A range over three months no longer skips the middle month.

## v1.6.84 — 2026-12-17

No database migration. Memory: `warte serve` release build on a loopback test instance over plain HTTP, 3 runs each, after 4000 traced admissions and 400 reads: 31045 KB (v1.6.83) and 31307 KB (v1.6.84) mean resident set when loaded, 30736 and 31008 KB idle. Each open answer wait adds about 83 KB (200 open waits: 16.6 to 17.2 MB over idle, 200 idle connections without a request: 0.2 MB), at most about 21 MB at the 256-wait cap. The approval grants (waiting on sigil v0.14.0) and the relay v1.1 handshake (REQ-SEC-006) move to v1.6.85.

- **An agent can wait on warte for its own answers** (REQ-DECIDE-011, #291). `warte agent answers wait [--flow f] [--timeout s] [--since cursor]` holds for up to 600 s and returns as soon as the owner answers one of the agent's decisions, on the page or through `notice.py answer`. It prints `answer <notice-id>` per answer and `cursor <c>`, and exits 0 on an answer, 3 on a timeout, 2 when warte is unreachable, refuses the token or the arguments are invalid, and 1 when warte refuses the wait. The route is `POST /api/agents/{name}/answers/wait`, bound to the token's agent; each agent holds at most 2 waits, and a restart ends open waits with 503.
- **An item link given as `--url` is refused before anything is sent** (REQ-OWNERACT-025). A rerun post that passed the run's link as `--url` sent the request to GitHub, which answered 422 with a web page, and the client printed that page as warte's answer. The agent clients now refuse a `--url` on github.com or naming a run, pull request, issue or commit, and say the link goes in `--link`; a web page in a refusal is named, never printed.

## v1.6.83 — 2026-12-16

**Scripts must change:** `warte agent action post` takes the item's link as `--link`. A script that passed the link as `--url` must change it to `--link`; `--url` is now only warte's own address. A post that gives `--url` twice exits 2 and names `--link`.

No database migration. Memory: `warte serve` on a loopback test instance over plain HTTP, 3 runs each, after 4000 traced admissions and 400 reads: 30053 KB (v1.6.82) and 30885 KB (v1.6.83) mean resident set when loaded, 29824 and 30469 KB idle. This is a loopback HTTP load on an empty instance, not the hub's production profile, and it does not exercise TLS; compare the two versions with each other, not with a production hub. Binary size grows by 1,661,664 bytes (+6.3%) on aarch64-apple-darwin and 1,507,456 bytes (+5.8%) on aarch64 Linux.

- **TLS key exchange is hybrid post-quantum first** (REQ-TLS-002). The HTTPS clients, the QUIC hub and the certificate-expiry prober use aws-lc-rs and offer X25519MLKEM768 first. A peer without it, such as an older probe or a server without post-quantum support, still connects on X25519 or the NIST curves. No TLS path uses ring any more. Certificates and signatures are unchanged.
- **A probe run no longer outlasts its report** (REQ-PROBE-021). While a volume was low, the disk-pressure sizing checked each worktree with `git status` for up to 20 s regardless of its 60 s budget. On a full volume with many worktrees one run took over 10 min, and the ground station refused the stale report. The git checks now share the budget, and a worktree not reached in time is shown as not checked, never idle. A git call past its limit is ended with everything it started. The report is stamped when it is sent and carries `collected_at`, when collection began, sends time out after 10 s to connect and 60 s overall, and a refused stale report is logged with its host and skew.
- **`warte agent action post` takes the item's link as `--link`** (#286). It was `--url`, which is also warte's base URL, so a single `--url` was ambiguous. `--url` is now only the base URL, with no alias. A post that gives `--url` twice exits 2 and names `--link`. Scripts that passed the link as `--url` must change it.

## v1.6.82 — 2026-12-15

No database migration. Memory: `warte serve` on a loopback test instance, 3 runs each, after 4000 traced admissions and 400 reads: 30171 KB (v1.6.81) and 30288 KB (v1.6.82) mean resident set, inside the 400 KB spread between runs.

- **A chore says how it went** (REQ-OWNERACT-021). Done opens a small form: "Done" or "Didn't work", with an optional note of up to 4000 characters (the form says not to paste secrets). The 10 s Undo stays. The posting agent reads the outcome and note in `warte agent action list`, and Recently closed shows them. A plain Done is stored exactly as before; a `warte` older than this release refuses to read a resolution that carries a note, so agents should update.
- **A finished chore keeps its place** (REQ-OWNERACT-022). A done card stays where it was, at its height, as a "✓ Done" or "✗ Didn't work" stub, and is never removed by a timer. While a stub or the result form is on the page, the live update only shows its "New or changed items" bar, and that bar now floats at the bottom of the window instead of pushing the list down.
- **A push chore's refspec is checked at intake** (REQ-OWNERACT-023). A push whose done_when is `branch-at:<repo>:<branch>:<sha>` must contain `<sha>:refs/heads/<branch>`, or `warte agent action post` gets 422 naming the expected refspec. Items already queued are not re-checked. A command with an empty `--force-with-lease=<ref>:` gets the red mark "expects the branch to be absent".
- **Answered decisions and closed chores show whether the agent picked them up** (REQ-OWNERACT-024): "picked up <time>" once the posting agent's own token has read the answer or the resolution, otherwise "not picked up yet · agent last seen <age>", amber after 24 h. Another agent's read, including one with `agents:any`, and the owner's browser mark nothing. The new `picked-up.v1` rows are refused on the generic data route.
- **A pending reboot is aged from the install, not from the kernel's build date** (REQ-PROBE-015). The probe dated a newer kernel by its image's modification time, which a package keeps from build time, so a kernel installed 2 days ago showed red at 9 days. It now uses the image's change time (when it was unpacked) and the reboot-required file's time, measured on every run; an age stored by an earlier version clears on the agent's next run after the update.
- **Decision answers say how long they were read** (REQ-DECIDE-006, pulseengine.eu#467): an answer from the page carries `reading` (time on screen, span, visits, expected time, `quick`); a revision tagged `reconfirm` shows a banner with the earlier answer's numbers.
- **Local times on the dashboard** (#276, REQ-DASH-TIME-001): absolute times show in the viewer's time zone with UTC on hover; the API, alerts and notices stay UTC.
- **`warte admit --trace`** (REQ-QUEUE-006): checks the branch locally and says "trace missing" when a code change cites no requirement and changes no rivet artifact. warte counts the answers sent with the agent's warte token (`WARTE_TOKEN` or `PULSEENGINE_WARTE_TOKEN`, or their token files) per repository for 30 days and shows the share on Health; a repository in `[admission] trace_blocking` holds an untraced branch.
- **`/api/health` reports memory** (REQ-MEM-001): the process's resident set, peak and anonymous memory on Linux, and the number of entries each long-lived store holds, as the baseline for every later feature's memory cost.
- **A frame sealed for the other transport channel is refused and counted as `wrong_channel`** (REQ-SEC-005). warte now builds against relay falcon-v1.143.1, whose verify checks the channel id; the wire format is unchanged. Health also lists the `busy` count added in v1.6.81.

## v1.6.81 — 2026-12-11

Database migration 024 adds `agent_github.tokens_dropped_at`.

- **My actions stays current while open** (REQ-OWNERACT-020). The page was left out of the dashboard's 30 s refresh, so a new item showed only after a reload. It now checks a revision of what it lists every 30 s while visible, and on coming back to the tab. When the owner is idle it updates in place, keeping the tab, the phone filter and the scroll position. During an Undo, a click in flight, an open fold or typed text it only shows a "New or changed items. Show" bar.
- **Each chore links to the GitHub page that does it** (REQ-OWNERACT-018): the pull request for a merge or label, its files for a review, the run for a re-run, a prefilled new release for a tag, the rules page for a ruleset setting. A push, or a step with no such page, is marked "computer needed", and a filter shows only what can be done on GitHub from a phone.
- **An agent withdraws its own owner action, with a reason** (REQ-OWNERACT-019, #277). `warte agent action withdraw <id> --reason …`: the item leaves My actions at once, shows as withdrawn with the reason in the agent's list and in Recently closed (without Reopen). An item waiting on it stays blocked and says why. Only the posting agent may withdraw (403 otherwise); a resolved item answers its resolution and changes nothing. The owner-action model gains the step (405 states) and a planted bug that counts a withdrawal as done.
- **Decisions answered in chat show under Answered** (REQ-DECIDE-005). The coordinator records them with `warte agent decision record`, which needs the new right `decisions:record` (never a default; mint it for the coordinator alone). A record carries the question, the options offered and the answer verbatim, is marked "answered in chat (coordinator), recorded by <agent>", and answers no decision in warte. It is refused when `decided_at` is in the future or older than 14 days. The generic `POST /api/agents/{id}/data` route refuses the `decision-recorded.v1` and `owner-action-done.v1` kinds; they have their own routes.
- **Jobs waiting for a runner too long are reported** (REQ-ROUTE-007, #282). Runs with jobs queued for `[routing] stuck_queue_h` (default 3 h) or longer appear as one P3 line in My actions, with repository, workflow, job count, runner labels and age. The repository's agent gets them as `queue-stuck.v1` items in `warte agent inbox`.
- **A token GitHub no longer accepts is not handed out again** (REQ-GHTOKEN-012, #281). Before reusing a cached agent token, warte checks it against GitHub, and mints a new one when GitHub refuses it or does not answer within 5 s; a token that fails its recheck is revoked at the next sweep. `warte agents repos drop <name>` drops an agent's cached tokens; they are revoked on the next sweep.
- **Revoking or re-enrolling a ground station closes connections already open** (REQ-SEC-004): one sweep rechecks every open connection every 30 s, and the hub holds at most 64 live connections, closing one more as busy.
- `.github/required-contexts.txt` now says the required checks come from a repository ruleset; the seven contexts are unchanged.

## v1.6.80 — 2026-12-11

- My actions no longer freezes: v1.6.79's tab counter rewrote its counts on every change it observed, and each rewrite was a change, so the first tab switch, Done or answer looped forever. It now writes only what differs. A browser test answers, marks Done with Undo and reopens on the rendered page and asserts the observer settles; its negative control puts v1.6.79's counter back and asserts the runaway (REQ-OWNERACT-017).
- A red scheduled run no longer sits at P1: red scheduled runs fold into one P3 line, "scheduled runs red on N repos", since each already goes to its repository's agent; a red run on the default branch stays P1 (REQ-OWNERACT-014).
- Decisions are answered in one place, the Decisions tab of My actions; the separate Decisions page is gone from the menu. Re-runs by agents moved from My actions to Health, signed-in only (REQ-OWNERACT-015).
- Done waits 10 s with an Undo, and a Recently closed tab lists the last 7 days, where the owner reopens an item they closed by mistake; the copy is a new item, since a done item stays done (REQ-OWNERACT-016).
- Release signing retries `cosign sign-blob` up to 3 times with backoff, then verifies the shipped bundle once (#279).
- The GitHub ETag cache holds at most 32 MiB of response bytes per client, dropping the oldest scans' answers first; `/api/health` reports `github_cache_bytes` and `github_cache_evictions` (REQ-GHSRC-006). The cache was already bounded by two scans; the cap also bounds it in bytes, so its share of memory no longer grows with the size of the org.

## v1.6.79 — 2026-12-11

Known defect, fixed in v1.6.80: the My actions tab counter loops on the first tab switch, Done or answer and freezes the page (REQ-OWNERACT-017).

- **My queue says how old its lists are** (REQ-PRREVIEW-005). It shows when the lists were last updated, in UTC and how long ago. After a failed scan it says when that scan ran and how old the lists shown are. A search GitHub answers with errors in an HTTP 200 response is named by the error type, such as RATE_LIMITED, instead of "refused the search (200 OK)"; the same wording applies to the outside-contributions and lanes scans.
- **My actions and Decisions fit the window** (REQ-OWNERACT-012). One long command made the page wider than the window and stretched every card, so lines had to be read by scrolling sideways. Cards now shrink to the window, and long words and commands wrap.
- **A decision that already closed leaves the list when answered** (REQ-DECIDE-004). A decision closed elsewhere, for example answered in the agent's own store, stayed on a page loaded earlier, and its buttons answered only "the decision is no longer open". warte now answers such a click with 410, and the card folds to "Already closed, nothing to answer" and leaves the list. A changed revision still asks for a reload (409).
- **My actions has tabs** (REQ-OWNERACT-013): Decisions, Chores, Blocked and Re-runs, each with its count and a red P1 mark when it holds a P1 item. One section shows at a time, the last tab is remembered, and with none a tab holding a P1 item opens first. Before, 38 decisions came first and the chores sat below them.

## v1.6.78 — 2026-12-11

- **Fix: an owner action could show ready on an answer its own pass had replaced** (REQ-OWNERACT-010, found by the model below). In v1.6.77 an item could show the owner its command for up to one pass (10 minutes) while the newest answer for one of its conditions was false or missing. It took all of these: two agents' items wait on the same condition; the first agent has used its 40 reads that hour; the stored answer is true; and the fresh read, made later in the pass for the second agent's item, says false or nothing. warte now makes all of a pass's reads first and then decides every item from the newest answers. The read budget is unchanged.
- **Model checks of the lanes and the owner-action states** (REQ-LANE-008, REQ-OWNERACT-011). Two Stateright models run as plain tests; stateright 0.31.0 is a dev-dependency only.
  - Lanes: 5 properties over 136,032 states. At most one lane runs, an ended lane stays ended, a release hold lifts only on the owner's close or reject or on fix evidence, a store error holds, and every started lane ends (assuming the pass sweeps every tick). Each property has a planted bug the checker catches, and a drift test fails when the code gains a lane or finding status the model does not reach.
  - Owner actions: 4 properties over 252 states, running the real `fold` and `evaluate` on every step. Its first run found the fix above.

## v1.6.77 — 2026-12-11

> **Falsified by v1.6.78's model check.** This release's falsification statement ("wrong if My actions shows a command for a blocked item") was hit: under the conditions listed in v1.6.78, an item could show ready for up to 10 minutes while the newest answer for one of its conditions was false or missing. Use v1.6.78.

- **Owner actions that wait for each other** (REQ-OWNERACT-006..009, `warte docs owner-actions`). A session can queue a whole chain ahead; the owner sees an item only when it can be done.
  - `owner-action.v3` (`"schema_version": 3`) adds `after`: up to 10 conditions that must all hold first (`--after COND`, repeatable). It also adds `expect_sha` for push items (`--expect-sha`) and the actions `label` and `tag-go`. v1 and v2 posts are unchanged.
  - Conditions v1 work in `after` and in a v3 `done_when`. The new kinds:
    - `workflow-green:<repo>:<file>:<sha|branch>`: the latest run of that workflow there succeeded;
    - `tag:<repo>:<tag>`: the tag exists;
    - `rule:<repo>:<branch>:merge_queue` and `rule:<repo>:<branch>:context=<name>`: from the branch's active rulesets. Classic branch protection is not read, so keep those items `manual`;
    - `item:<id>`: that owner action is resolved.
  - Each open item is **ready**, **blocked** (with the condition it waits on) or **stale**. A push is stale when a newer push for the same branch carries another `expect_sha`, or when the branch is neither at `expect_sha` nor after it.
  - warte computes the states at intake and every 10 minutes. It reads each distinct condition once per pass, and makes at most 120 reads an hour, at most 40 of them for one agent's items; past that the last answer stands.
  - My actions ranks only ready items. Below them, a folded "N blocked" lists one line per blocked item with what it waits on, and no command. Stale items show only to their poster, in `warte agent action list`.
  - `GET /api/owner-actions` gives `state` and `waiting_on` per item.
  - An agent may hold 100 open items for a v3 post; v1 and v2 posts keep the limit of 20.
  - With `[notify]` and the owner's attention schedule (`[owner_actions] owner`, else the only stored schedule), warte sends at most one "N owner actions ready" per decision window. The message carries the number only. Outside a window it sends nothing, unless an item of an always-open kind became ready.
  - The new right `owner_actions:write` posts and lists the token's own owner actions. `agents:data` is still accepted.
  - Migration 023 adds the item states, the answers per condition and the sent notice windows.
- **Decisions you can read and see answered** (REQ-DECIDE-003, owner feedback 2026-12-10). My actions and the Decisions page now draw decisions the same way.
  - Each card is compact: the title, the agent and repository, and an age badge ("asked 2 d ago", or "updated 3 h ago" after a revision), then the question and the options as buttons, the recommended one highlighted. The context, the rank, why the recommendation, the case against, each option's pros and cons and the note field are under Details.
  - A decision older than 7 days carries an amber "check it still applies" badge; it is never hidden. The asking agent's last heartbeat shows when warte has one.
  - A click disables the buttons and says "sending…". The card then folds to its title with "✓ Answered: …" in green and moves into the Answered list about 2 s later, without a reload. An error shows under the buttons, and they work again.
  - A count line says how many wait and how long ago the oldest was asked.
  - Folded below: what you answered in the last 14 days (with your note), and what closed without an answer: withdrawn or superseded by the agent, answered outside warte, or a revision replaced by a newer one.
- **Chores look like the decisions** (owner feedback 2026-12-10). Each chore is a card with its rank colour and "posted 3 h ago" instead of a raw timestamp. Done disables the buttons and says "sending…", then "✓ Done" in green, and the card leaves after 2 s; an error shows warte's message and enables the buttons again.
- **Re-runs: once per run, with a reason, and the jobs named** (REQ-GHTOKEN-011, owner decision 2026-12-10). Agents may re-run a run once (was twice). `warte agent rerun` needs `--reason`, one line of at most 200 characters; without one the API answers 422. warte reads the run's job list first and records the failed, cancelled and timed-out jobs it restarts. The `rerun.v1` row, the audit line and My actions show the reason and the jobs.
- **varve drift follows the session's pin** (REQ-PROBE-020). The toolchain record carries `pinned` (from `PE_VARVE_PINNED=1`). A pinned session without varve's shims on its PATH is flagged as before; an unpinned session is flagged only when the shims are on its PATH. Records without `pinned` keep the old rule.
- **The schema version in the startup log** (REQ-STORE-004). `warte serve` logs `database schema at migration 023` at startup.
- Docs: the adversarial-lanes routes answer 401 to a request without a valid token, with or without `[lanes]`; the 404 without `[lanes]` applies to valid lane tokens.

## v1.6.76 — 2026-12-10

- **Adversarial review lanes on release candidates** (REQ-LANE-001..007, owner decision 2026-12-09, `warte docs adversarial-lanes`). With `[lanes]`, warte finds open pull requests to the default branch that change a version (`Cargo.toml` package version, `package.json`, `pyproject.toml`, `MODULE.bazel` `module(…)`), with one GraphQL search per account per scan and at most 60 file listings an hour, never twice for one head. Dependabot, `security/` branches and `[lanes] skip` repositories get no lane. After 3 clean lanes a repository gets a lane on every second candidate, after 6 on every fourth; skipped candidates are recorded.
  - A runner with a `lanes:run` token polls `GET /api/lanes/pending` (one lane at a time, none for a repository whose admission is not open), starts it and reports once: no execution ends it `read-only`, over 45 minutes or 400,000 tokens `capped`, else `done`. warte caps a lane still running 50 minutes after it started, and a report arriving more than 45 minutes after the start ends it `capped` whatever minutes it claims.
  - Findings are accepted by the repository's session (`lanes:findings`, `warte agent findings list|accept|fixed`) or the owner; only the owner rejects or closes. Marking one fixed needs a commit on the default branch, a failed run whose head commit changes a test, and a later green run on the same branch at the fix or the squashed pull request's head and descending from the failed run's head; warte checks them on GitHub (at most 30 checks an hour, then 429) and refuses with the reason. A test path is matched by directory and file name. An `--all` grant confers no lane rights, and another repository's finding answers 404 like an unknown one. A fixed finding found again, or whose test the next lane does not see red then green, is accepted again and counted as reopened after fixed.
  - After each repository's first 4 lanes, an accepted high finding holds `GET /api/admission?kind=release` with the reason "open adversarial finding" and nothing more; `release` is a new admission kind and does not need the ground station; a database error holds. Confidential findings show only to the owner and the repository's session, and the runner's recheck list carries no confidential text.
  - My actions lists an open finding to accept or reject (P2) and an accepted finding that holds a release (P1, with red main), with Accept, Reject or Close for the owner. A confidential finding shows no text there, because My actions is open to anyone signed in (REQ-LANE-006).
  - The Costs view adds one row per repository: lanes run, accepted findings, tokens, tokens per accepted finding, the clean streak with its cadence, and reopened after fixed (REQ-LANE-006).
  - 4 weeks after the first lane ended, warte posts one owner decision per 4-week window when, over the last 4 weeks, accepted findings are fewer than 1 per 10 done or capped lanes, or rejected ones are more than 70% of the decided. It carries the numbers only (REQ-LANE-007).
  - Migration 021 adds the lanes, findings, their changes, the checked heads and the fix-check counter.
  - Migration 022 records which 4-week windows were posted.

- **`checks = "read"` may be configured on agents' GitHub tokens** (REQ-GHTOKEN-010, owner decision 2026-12-09), so agents can read check runs on private repositories, where they got 403 before. It is in no default: GitHub refuses a token that asks for a permission its installation has not accepted, so give the App checks read and accept it on every installation first, then list it in `[github_app] permissions`. `checks = "write"` is refused.

## v1.6.75 — 2026-12-05

- **Decisions say what to decide** (REQ-DECIDE-002, owner feedback 2026-12-05). Each card leads with the question and the agent's context, says when it was asked ("asked 3 h ago" with the UTC time), and lists every option's pros and cons with the recommended one marked. The red "no case against given" mark now shows only when no option lists a con either. Below the open cards, the decisions answered in the last 14 days stay listed with your answer, when and how.
- **My queue: sort, new tabs, refresh, Done** (REQ-PRREVIEW-004, owner feedback 2026-12-05).
  - Click any column heading to sort; every link opens in a new tab; the page says how long ago it was scanned.
  - **Refresh now** scans at once, at most once a minute.
  - **Done** hides a row until it changes: a new commit, comment or review request brings it back. Nothing is written to GitHub. Migration 020 adds `queue_done`.
  - Both buttons need the owner's session from this page (`POST /api/reviews/done`, `POST /api/reviews/refresh`).
- **The push helper sets up in one pass** (REQ-WFPUSH-006, from the operator's rehearsal of v1.6.74).
  - `[workflow_push]` starts with no approver, so the first credential can be enrolled at `/workflow-changes/enrol`; every approval is refused until one is listed.
  - `warte token mint --only --right push:claim` mints a token with exactly that right; without `--only` a token still carries the default agent rights. The docs said "only push:claim" before this existed.
  - `warte push-helper` reads the `PULSEENGINE_WARTE_*` names like every agent command.
- `warte agent rerun --help` shows its description again; it had been attached to `agent workflow-change`.
- Example host names in the operator templates, docs and tests use `*.internal.example` (RFC 2606) instead of `*.example.internal`.

## v1.6.74 — 2026-12-04

- **Workflow changes approved in warte** (REQ-WFPUSH-001..005, `warte docs workflow-changes`; owner decision 2026-12-03). No token warte hands to an agent can write workflow files. A change to them now reaches GitHub only as the exact commit the owner approved.
  - **The agent submits.** `warte agent workflow-change submit --repo owner/name --base <sha> --bundle F` takes one signed commit on the default branch's head of a public repository assigned to the agent.
  - **warte computes the trust delta itself, red flags first.** Privileged or removed triggers, changed filters, write permissions, self-hosted runners, unpinned actions, new secrets, event data, fetched scripts, and jobs whose condition, name or `continue-on-error` changed or that were removed.
  - **The owner approves at `/workflow-changes`.** My actions lists it at P2. The approval takes a WebAuthn touch on a credential in the configuration, bound to the commit and the bundle's digest. warte never enrols a credential itself.
  - **`warte push-helper` pushes it.** The helper runs under its own user with only `push:claim`. It claims each approved change once and gets a one-repository token of a second App. It checks the bundle, pushes exactly that commit to a new `agent-wf/<id>` branch and revokes the token. Its report's log must extend warte's hash anchor. warte revokes its own copy of the token after 10 minutes at the latest.
  - **warte merges it.** It opens the pull request and merges it, or queues it, pinned to the approved commit. It waits for the owner's GitHub review of that commit and for every required check to complete with success; a skipped job is not a pass. A moved head, a branch behind its base, a red check or requested changes send the change back to the agent.
  - **Alarms are critical security findings.** They are raised when the App changes something no approval accounts for, a claim is not pushed within 20 minutes, a revocation cannot be confirmed, a log does not chain, or a stored bundle changed.
  - Private repositories are refused. warte refuses to start with `[workflow_push]` on the broker App or its key.

## v1.6.73 — 2026-12-03

- **The briefing's number check no longer refuses correct model text** (REQ-BRIEF-008, #224). "5,169 CI runs" was read as 5 and 169, and counts the facts hand out in `gaps` were refused. Together they refused every model briefing for days and the catch-up period kept growing. Thousands groups (comma, thin or narrow space) are now one number, dots stay version separators, and gap counts are facts.
- **My actions ranks everything on the owner, and says why** (REQ-OWNERACT-005, `warte docs owner-actions`; owner request 2026-12-03). Decisions come first, each with the case against its recommendation (the `Against:` and `Wrong if:` clauses of `recommended_why`, plugin 0.71.7) or a red "no case against given" mark. Chores follow, grouped by machine, each with a rank warte computes and one line naming the rule. P1: red main or a critical security finding. P2: a step that can't be undone, or a decision. P3: something other items wait on. P4: the rest, oldest first. A poster can't raise its own rank. `owner-action.v2` adds `--unblocks` (required in v2, at most 160 characters), `--reversible` and `--waits-on`; v1 posts keep working. warte also collects, without a post, red default-branch workflows, critical findings, review requests, and green pull requests in `[owner_actions] merge_repos` that lack the `automerge` label.

## v1.6.72 — 2026-12-03

- **Sessions re-run their own failed jobs through warte** (REQ-GHTOKEN-009, `warte docs github-tokens`; owner decision 2026-12-03). `warte agent rerun --repo owner/name --run N` asks warte to re-run the failed and cancelled jobs of a run. warte refuses unless the repository is the agent's and inside its `actions:write` grant (403), agents re-ran that run fewer than 2 times (429), and GitHub reports the run completed with failure, cancelled or timed_out and not started by `workflow_dispatch` or `repository_dispatch` (409). warte mints an `actions: write` token for that one repository, reads the run, asks GitHub to re-run it and revokes the token; the token never leaves warte. **No token warte hands out carries `actions: write` any more**: the grant now only allows the re-run, and the sweep revokes a live token that still carries it. Each re-run is a `rerun.v1` row on the agent, a `rerun` line in the token audit, and a line under My actions for 7 days. Starting or cancelling a workflow stays the owner's. Known residual: a re-run of a failed tag-push release run starts its failed publish jobs again.
- **A red run ends when the workflow next passes on the default branch, whatever started it** (REQ-ROUTE-006). A schedule that failed and then passed by a manual run on main stayed red until the next scheduled run; now a later green run of the same workflow on the default branch (push, `workflow_dispatch`, schedule or another event) ends the spell, and so does a green re-run attempt of the failing run itself. A run is judged by its latest attempt. Pull request runs, runs on other branches, a cancelled run and a green run older than the failure never end it. A cancelled run no longer clears a red workflow.
- **Flaky jobs table under CI history** (REQ-FLAKE-005), signed-in only: every job that flipped in 14 days, flaky first, with flips over runs, rate, latest flip, the 3 newest flipped runs and the filed issue. It and `/api/ci-flaky` count from the ledger when shown, so they work without `[routing]`.

## v1.6.71 — 2026-12-03

- **Owner actions resolve themselves without red-run routing** (REQ-OWNERACT-004, `warte docs owner-actions`). `[owner_actions] account = "…"` names the App installation whose pull requests, runs and branches warte reads to close owner actions itself; with `[github_app]` it is enough, and `[routing]`, which also routes red runs to agents, is no longer needed for it. `[owner_actions]` wins over `[routing]`'s account, and a warte with `[routing]` alone resolves as before. warte refuses to start with a blank account, an unknown key, or `[owner_actions]` without `[github_app]`.

## v1.6.70 — 2026-12-03

- temper reports may carry nine hardening checks (TEST-TEMPER-007, as temper specified them). Per repository: `protection.code_owner_review`, `protection.last_push_approval`, `protection.check_source_pinned`, `protection.bypass_actors` (critical), `actions.pr_approval` and `secrets.environment_scoped`. Once per organisation, in `org_checks` only: `org.secrets_visibility` and `org.runner_groups` (both critical) and `org.actions_pr_approval`. Each accepts only the codes temper emits for it, and a report with an `org.*` check on a repository is refused. temper turns each on behind its own flag once the hub runs this version; expect `error_permission` on the org checks and `actions.pr_approval` until the temper App may read them.

## v1.6.69 — 2026-12-03

- **My actions: what only the owner can do, in one place** (REQ-OWNERACT-001..003, `warte docs owner-actions`, #254). A session asks for a push, merge, rerun, review, setting or confirmation with `warte agent action post`, naming the machine, the one-line command, an optional link, why, and when it is done (`pr-merged`, `run-success`, `branch-at` or `manual`). warte refuses a multi-line or over-long command, a link off github.com, the GHE host or warte, a machine label that is not 1 to 40 identifier characters, and anything it does not know, and stores nothing then. The poster is the token's agent. An agent may have at most 20 open items; the next is refused with 429. The signed-in My actions view lists the open items by machine, each command verbatim with a copy button, marked "runs as you", and red when it pipes into a shell, uses `eval` or chains more than 2 commands. warte never runs a command. An item resolves itself when its pull request is merged, its run succeeded or its branch reached the sha. warte checks at intake and then every 10 minutes, for the `[routing]` account's repositories, with read-only App tokens. Otherwise the owner presses Done. Either way the posting agent gets an `owner-action-done.v1` row, and `warte agent action list` shows it.
- The `warte agent` commands also read `PULSEENGINE_WARTE_URL`, `PULSEENGINE_WARTE_CACERT` and `PULSEENGINE_WARTE_TOKEN(_FILE)` when the `WARTE_*` names are unset, so sessions need no second token.

## v1.6.68 — 2026-12-03

- **`warte ci-agent`** (REQ-CIAGENT-001, `warte docs ci-agent`, #244). The fleet agent for a self-hosted CI host moves into warte as `warte ci-agent snapshot|agent|arch`: runners and load, the organisation's queue and a ledger of finished jobs, sent to one or more ground stations over the existing fleet-agent wire, so the hub needs no change. It only reads. Host paths and unit patterns are `[ci_agent]` keys with neutral defaults, and an unknown key is an error. GitHub calls use reqwest's blocking client with roots from the OS store (REQ-TLS-001). Step 1 of 2; folding it into `warte probe` is a separate design.
- temper reports may carry the `workflow.hostname_scan` check (TEST-TEMPER-006, temper#151): `missing` when the scan workflow is absent, `weaker_than_standard` when it is present but its check is not required. temper emits it only behind a flag until the hub runs this version.
- A spent time limit on a disk holder's git check always reports "too long" (REQ-PRESSURE-003). The exit status was read before the deadline, so a git that had already exited could win the race and leave the holder idle instead of unknown; it failed CI once on #255.

## v1.6.67 — 2026-12-02

- **Flake rate per job** (REQ-FLAKE-001..003, `docs/topics/ci-red.md`). Once an hour, from the ledger alone, warte counts flips: a job that failed in one attempt of a run and passed in a later attempt of the same run. A cancelled attempt, a failure with an infrastructure signature and one that never got a runner are not flips. A job with 3 or more flips in 14 days is flaky; 1 or 2 is "watch", shown by `GET /api/ci-flaky` (signed-in only) and reported to nobody. Each repository with a flaky job gets one `flake-report.v1` row on its agent, an issue draft. A job is reported once, and again only after 3 more flips. A report unanswered for 7 days, or for a repository without an agent, goes to the coordinator at most daily; infra re-runs go to the coordinator only.
- **Flake reports in `warte agent inbox`** (REQ-FLAKE-004). An open report shows as `flaky <repo> … [flake-<repo>]`; `warte agent ack flake-<repo> filed <issue>` answers it with the issue the session filed.
- `crates/warte-check` carries the release version again; it had stayed at 1.6.65 in v1.6.66.

## v1.6.66 — 2026-12-02

- **Read-only agent tokens, and `--all` for a read-only agent** (REQ-GHTOKEN-007, `docs/topics/github-tokens.md`). `warte agents repos grant <name> read-only` gives an agent tokens with `contents: read` and `metadata: read` only, whatever `permissions` says. Only a read-only agent may reach every repository of an account, with `warte agents repos set <name> --all <account>`; its tokens name no repositories and reach every repository the installation covers, private ones included. `read-only` excludes `actions:write` and cannot be taken back while `--all` holds.
- **A write grant can be limited to some of an agent's repositories** (REQ-GHTOKEN-008). `grant <name> actions:write --repo <owner/repo>` (repeatable): a token carries the permission only when every repository it reaches is in the list. Narrowing the list revokes live tokens outside it within a minute.
- **`workflows:write` is withdrawn** (REQ-GHTOKEN-005, owner decision 2026-12-02). No agent token carries `workflows`: workflow files change through the owner's own push. `grant … workflows:write` is refused; a grant stored by an earlier warte is listed as `workflows:write withdrawn, not minted` and never minted, and `revoke <name> workflows:write` clears it. Tokens minted before the upgrade expire within an hour. Grantable per agent are `actions:write` and `read-only`.
- **A JSON-lines record is written in one piece** (REQ-JSONL-001). The token audit, the agent removal log, the belt and the session lifecycle log append each record and its newline in one write, so concurrent appends no longer split records across lines. Lines broken by an earlier warte stay in the files; readers skip lines that do not parse.

## v1.6.65 — 2026-12-02

- **Red runs route themselves to the repository's agent** (REQ-ROUTE-001..004, `docs/topics/ci-red.md`). With `[routing]` set, warte checks every 5 minutes for workflows whose latest finished run failed on the default branch (push or manual run) or on a schedule, within 14 days. It writes one `ci-red.v1` row per red spell to the agent that owns the repository: the failing jobs and steps, and up to 10 error lines from the check-run annotations or the log tail, each at most 300 characters and marked as data. The agent answers with `claimed`, `fix-pr <n>` or `not-ours <reason>` (infra, upstream, other-repo, flaky, config). An open pull request that names the run counts as an answer when its author is the owner, an org member or a collaborator. An agent's repo claim counts only inside the org, and a repository two agents claim has no owner and escalates. A red run nobody answers within `escalate_after_h` (default 24), or one marked not-ours, goes to the coordinator agent and to the attention strip, at most once a day. warte reads with an App token carrying actions, checks and pull requests read, and refuses one with more. `GET /api/ci-red` is for signed-in people and carries no error lines.
- **`warte agent inbox` and `warte agent ack`** (REQ-ROUTE-005). An agent reads its own red runs with its warte token (text or `--format json`) and answers them from the command line. Exit 0 on an answer, 1 when warte refuses, 2 when it cannot be reached.
- A manual run on the default branch counts as a red run in the briefing, as a push does.
- **The app switcher works on a phone when signed in** (TEST-NAV-004). The signed-in line pushed the switcher to the left edge and its panel off the screen; on narrow screens the switcher now stays top right and the signed-in line gets its own row.

## v1.6.64 — 2026-12-01

- **rcgen 0.14** (#218, TEST-CA-002). The CA now signs through rcgen's `Issuer`, built once from the CA's parameters or read from its certificate, instead of re-signing its own certificate for each one it issues. A CA made by the previous release keeps working: a fixture CA from warte 1.6.60 issues agent and probe certificates under the new code whose issuer name and key id match the CA byte for byte and that rustls verifies against it, and the certificates the old code issued still verify.
- @playwright/test 1.65 for the end-to-end tests (#215).
- temper reports may carry the `actions.pinned` check (TEST-TEMPER-005).

## v1.6.63 — 2026-12-01

- **Security: RUSTSEC-2026-0620** (curve25519-dalek 4.1.3). ed25519-dalek 3.0.0 brings curve25519-dalek 5.1.0. warte's token key is unchanged in format: a new key is 32 bytes from the OS through `SigningKey::from_bytes`, the same path a persisted seed takes. A seed from the previous release gives the same public key, the same signatures, and its tokens still verify (TEST-TOKEN-001).

## v1.6.62 — 2026-11-28

- **My queue without a personal token** (REQ-PRREVIEW-003, #240). A `[[reviews.sources]]` entry with `app_account` reads through warte's GitHub App installed on that account, for the `login` set in `[reviews]` or the source. Each scan mints a read-only installation token (pull requests, issues, checks, statuses; members only with teams) and refuses one with more. The searches name the login and stay inside the account, and the App never asks who it is. Every queue and outside scan first reads the rate limit and skips itself while under 20% is left, so the agents sharing the App never starve. Outside contributions read such sources too. The login from the sign-in token replaces the configured one in a later step of #240.

## v1.6.61 — 2026-11-28

- **GitHub logins in the sign-in token** (REQ-AUTH-004, #242). `docs/topics/github-logins.md` defines the `github_logins` claim (GitHub host to login, absent when nothing is linked) and its one source, user metadata `github_login:<host>`. `deploy/zitadel/` holds two Zitadel Actions v1 scripts, pinned by the SHA-256 sums in that page. One stores the login on a GitHub or GitHub Enterprise sign-in, only under the host the deployer bound that provider to. The other builds the claim from metadata alone, for the ID token and userinfo but not access tokens, so a local account mapped by the deployer gets it too and sign-in works while GitHub is down. Neither reads the provider's tokens. The page also gives the provisioning calls, with linking manual only.

## v1.6.60 — 2026-11-28

- **temper reports may carry the CI concurrency check** (REQ-TEMPER-002, TEST-TEMPER-004). temper-report.v1 gains the check id `ci.concurrency` with the codes `pr_not_cancelled`, `main_cancellable`, `release_cancellable` and `error_parse`; `ok`, `not_applicable`, `error_api` and `error_permission` as before. One code per repository; no workflow paths are carried. temper emits it behind a flag until the ground station runs this version.
- **Outside contributions** (REQ-OUTSIDE-001, #238). A new CI view, Outside, lists open issues and pull requests in the orgs and accounts you watch whose author is not an owner, an org member or someone you list as inside (people, or teams by `org/team`); bots are left out. Items no insider has answered come first. Membership is GitHub's own author association on each repository, so no member list is read. Configure `[outside] watch` per `[[reviews.sources]]` host or label; it uses the same tokens and the same access rule as My queue.

## v1.6.59 — 2026-11-28

- **My queue: several GitHub hosts, assignments and mentions** (REQ-PRREVIEW-002, #236, #237). The Reviews view is now My queue. `[[reviews.sources]]` lists the hosts it reads (github.com, GitHub Enterprise Cloud or Server), each with your own read-only token and teams; a single `token_file` still works. Next to review requests it lists team review requests apart, pull requests and issues assigned to you, and issues and pull requests that mention you with no post of yours since. With more than one host the view filters by account; a host whose scan fails keeps its last lists and does not hold up the others. `GET /api/reviews` now answers `{accounts: [...]}`.

## v1.6.58 — 2026-11-28

- **Each badged view says what its badge counts** (REQ-DASH-021, #235). Outages, Machines and Compliance open with a "Needs a look (N)" block right under the heading: exactly the N items the top-bar badge counts, red first, then by severity or due date. The view tabs carry the badge too, and opening a badged group lands on that view at the block. The group badge is now red plus amber, in the colour of the worst. Two counts that disagreed with their views are fixed: the Machines badge counted forecasts that only Overview showed, and Outages used default disk levels while its badge used the configured ones.
- **`warte agents --health` names its values** and refuses others with exit 2: healthy, degraded, unhealthy or unknown, in any case.
- **Examples use reserved values.** Docs, the probe templates and two unit tests now use RFC 5737 addresses, `example-user` home paths and `.example` host names, so a private-name scan cannot mistake an example for a real host.
- **A VPS provider name left the tests and the changelog.** Jobs, probe-renewal and temper-feed tests, the Playwright jobs fixture and five changelog lines named a real machine; they now use `example-vps`. `tests/public_names.rs` forbids that name and one more, by hash.
- tower-http 0.7 (#217).

## v1.6.57 — 2026-11-28

- **Bench devices on the Machines view** (REQ-PROBE-019, #230). Where the bench device registry exists, the probe matches each registered debug probe, board and bus interface against sysfs (USB serial or vendor:product id, interface state), never opening a device, and reports only its name, present or missing, the key that matched and since when it is missing. Serials and USB ids stay on the host. Machine cards list the devices, missing first; a device missing for its `missing-alert-minutes` (default 15, `0` never) is a red finding and notifies. See `docs/topics/bench-devices.md`.
- **The WASI component also runs on PulseEngine's own chain** (REQ-COMPONENT-001, TEST-COMPONENT-002). A new advisory CI job, kiln run, installs the covalent layer 2026.11.28 (pinned in `tools/chain/varve.toml`, varve installed cosign-verified into a job-local root), fuses `warte-check.wasm` with `meld fuse --reproducible` twice and requires identical bytes, and runs the fused module under kiln with the same 0/1/2 expectations as the wasmtime job. jig moves to v0.1.9 (its record commit, which ships jig.wasm) in both workflow calls, and the verdict control's fixtures carry the new job; the unplanted fixture now shows an advisory failure (kiln) that the verdict must tolerate.

## v1.6.56 — 2026-11-27

- **temper reports may carry the required-contexts mirror check** (REQ-TEMPER-002). temper-report.v1 gains the check id `protection.required_contexts_mirror`, one finding per repository at severity medium, comparing `.github/required-contexts.txt` with the union of classic required contexts and ruleset required checks: `ok`, `not_applicable` (no file), `drift_file_only`, `drift_protection_only` or `drift_both` (ok false), and `error_permission` or `error_api` (ok null). The three drift codes are new. The report stays closed: context names stay in temper's own output, and any other unknown id, code or field still rejects the whole report. temper starts sending the check only once this release is deployed.

## v1.6.55 — 2026-11-27

- **`warte agents` works on the host again** (REQ-CLI-002). It read `/api/agents` without a token, and since that route needs `agents:read` it failed with a JSON decode error, leaving no way to look up the id `warte agents rm` takes. It now reads the configured database directly, like `warte agents rm`. `--format json` prints the same objects as the API, `--health unhealthy` now matches (it compared against the capitalised JSON value and never matched), and a missing database exits 1 without creating one.

## v1.6.54 — 2026-11-27

- **warte's report validators run as a WASI component** (REQ-COMPONENT-001). The architecture.v1 check and the temper-report.v1 parser move into `crates/warte-check`, a crate with no async runtime and no I/O, which `warte serve` uses natively and which builds for wasm32-wasip2 as the command component `warte-check <architecture|temper-report> <file>` (exit 0, 1, 2). A new CI job, WASI component, runs the crate's tests under a pinned wasmtime and checks the release component on a good report and a planted bad one. It is not a required check. `warte arch check` and the ground station's report intake are unchanged.
- **The jig verdict control knows the new job.** Its fixture needs files and its `--never-skip` list now include `component`, and a test in `tests/ci_workflows.rs` holds both fixtures to `required`'s needs list. Without them, the push run on #227's merge went red in `baseline / controls`.
- **The required-checks mirror gains jig's pair** (owner, 2026-11-27): `.github/required-contexts.txt` adds `required / verdict` and `baseline / guard` beside the existing five, ahead of the same change to main's protection.

## v1.6.53 — 2026-11-27

- **temper reports may carry the shared README blocks check** (REQ-TEMPER-002, temper#128). temper-report.v1 gains the check id `readme.shared_blocks`, one finding per repository: `ok`, `not_applicable`, `divergent_declared`, or `divergent_undeclared` for a drifted block or an unsyncable README, at severity low. The report stays closed: no free text and no new field, and any other unknown id, code or field still rejects the whole report. temper starts sending the check only once this release is deployed.

## v1.6.52 — 2026-11-26

- **Agent triage of alerts before they page, shadow mode first** (REQ-ALERT-006, #219). Every opened or escalated alert is stored with its context (other open findings, recent CI runs for the same repo or pool, the key's last week), and a triage agent posts `real` or `noise` with a one-line reason through `warte.alert-triage.v1`. warte holds no model credential: a deployment timer polls `GET /api/alerts/triage/pending` with an `alerts:triage` token and starts a headless run only when alerts are pending. The Queue view shows signed-in users each verdict and the measures (missed real alerts as a count, the keys the agent got wrong, noise caught, agreement), and gives the owner a one-tap Real or Noise. `[alert_triage] mode = "shadow"` (the default) leaves paging unchanged. `mode = "gate"`, for after the owner approves it, holds amber alerts the agent calls noise out of ntfy; red alerts and escalations always page, an alert with no verdict pages after 30 minutes, and a runner silent for 30 minutes holds nothing back.

## v1.6.51 — 2026-11-26

- **A JSON Schema for architecture.v1** (REQ-ARCHVIEW-002). `schemas/architecture.v1.json` (JSON Schema 2020-12) lets a producer, such as spar's planned `emit --format architecture-v1`, pin the contract at a commit and golden-test against it. It covers the structure, every enum, the id pattern and refuses unknown fields; its description lists, numbered, the eight rules only `warte arch check` enforces (references, uniqueness, host and agent placement, credential names, zone crossings, secret values). A test keeps the schema and the check in agreement in both directions. `controller` is an array of opaque ids on components and connections; warte does not resolve them.

## v1.6.50 — 2026-11-25

- **Re-queue offers after a merge-queue ejection caused only by unacquired hosted jobs** (REQ-QUEUE-004, #122). When every job that failed in a merge-group run was a hosted job no runner acquired (skipped and neutral jobs count as succeeded), warte reads the PR's head once and offers the PR's agent a re-queue on `GET /api/requeue?repo=` (`warte.requeue.v1`): 30, 60 and 120 minutes after each ejection, at most three times per PR per UTC day. warte stays read-only on GitHub; the agent re-checks the ejection and re-queues with its own token, and every required check still runs. Each offer is an amber alert; a fourth ejection that day is a red one. If an offered PR is then ejected for another reason, offers for that repo stop (red alert) until the owner clears them on the Queue view.

## v1.6.49 — 2026-11-25

- **Hosted jobs that never got a runner are told apart from failures** (REQ-QUEUE-003, #122). In GitHub-only mode the ledger marks a job `infra:not-acquired` when it was cancelled, no runner took it, no step ran, and GitHub annotated it "not acquired by Runner" (one annotation read per such job, at most 20 per pass). `/api/queue` gains `not_acquired`, the count per pool and UTC day over the last 7 days, and the Queue view shows today's count per pool. The re-queue offers (phase 2) follow once their interface is agreed.

## v1.6.48 — 2026-11-25

- **Disk levels apply to volumes a sandboxed probe sees read-only** (REQ-PROBE-DISK-001). The probe dropped every read-only mount, and a probe unit with `ProtectSystem=strict` sees the host's data volumes read-only, so they were missing from Machines and `[alerts.disk]` never applied to them. On Linux only image filesystems (squashfs, iso9660 and similar) are hidden now; on macOS the read-only system volume stays hidden.
- **`/api/health` reports the real uptime** (REQ-HEALTH-UPTIME-001). `uptime_secs` was always 0.
- **CI: jig shadow pilot on jig v0.1.5.** Both jig calls move to the commit that records v0.1.5. No required check changes.

## v1.6.47 — 2026-11-25

- **A house controller's warnings become alerts** (REQ-ALERT-005). With a `[house]` section, every warning with severity `alarm` opens a red alert keyed by its id, clears when the id is gone, and is pushed with `[notify]`. A `sensor_silent` warning waits 6 hours (`silent_hold_min`). Without the section nothing changes (`warte docs deployment`).

## v1.6.46 — 2026-11-24

- **Disk alert levels per mount** (REQ-ALERT-004). `[alerts.disk]` sets amber and red for a mount point, e.g. `"/srv/ci" = { amber = 75, red = 85 }`, for a volume that fills faster than 85/95 leaves time for. Other mounts keep 85 and 95.
- **Alerts can be pushed to an ntfy topic** (REQ-ALERT-003). With a `[notify]` section, every alert that opens, escalates or clears is also published, with priority by severity, paths replaced by `[path]`, and the token read from a mode-600 file. Without it nothing changes (`warte docs deployment`).
- **CI: jig shadow pilot on jig v0.1.4.** Both jig calls move from v0.1.1 to the commit that records the v0.1.4 archive digest; the `required / verdict` job now uploads its record as the `jig-record-<attempt>` artifact. No required check changes.

## v1.6.45 — 2026-11-22

- **The token broker serves more than one account** (REQ-GHTOKEN-006). Install the App on another account and list it under `[[github_app.installation]]` with its `installation_id`; the same App id and key serve all. An agent's repositories must all be under one account, and its token comes from that account's installation, so a token never reaches two accounts. Existing single-account configs work unchanged (`warte docs github-tokens`).

## v1.6.44 — 2026-11-22

- **The artifact store and multi-instance sync are removed** (REQ-RETIRE-001, #37, #38). Neither was finished: sync applied no record, and the artifact store's upload and download were stubs whose integrity check always passed, while the docs claimed more. Gone: `/api/artifacts`, `/api/artifacts/{id}/download`, `/api/sync/state`, `/api/sync/update`, the `sync:update` right, `warte artifact`, the Artifacts view and overview count, and the `artifact-distribution` and `multi-instance-sync` docs topics. The `crdts` dependency and 10 crates it pulled in are dropped. Migration 016 drops their three empty tables (`artifacts`, `sync_state`, `instances`), after the operator confirmed 0 rows in each in production. Upgrade note: a token minted with `--right sync:update` is refused at mint time now; drop the right.
- **varve pin to layer 2026.11.36** (REQ-PIN-002, #53). It carries warte, so `varve which warte` works in this repo, and rivet v0.43.3, which CI and the release workflow now build.
- **Plans for the four redesigns** in `docs/plans/`: state to rivet (#37), the advisory sweep (#47), artifacts to varve (#38), and sigil signing with the varve layer (#53).
- **No CI runner host names in the public tree.** Two test fixtures and the fleet API's description named a self-hosted runner host; they now use neutral names, and `tests/public_names.rs` refuses any lowercase `<name>-ci-<digits>` host in a tracked file.

## v1.6.43 — 2026-11-22

- **Security findings from your machines** (REQ-FINDINGS-001, #114). Detectors on a host (a baseline-drift check, AIDE, Falco) write a findings file, and the probe forwards it signed: `warte probe send --feed security=<file>`. Machines gains Security: the open findings per host, highest first, and you can accept a known state into that host's baseline so it stops alerting. High and critical findings, and a host whose findings stopped for over 36 hours, show on the night glance. The report carries metadata only; a file with any other field is refused. A database migration adds the findings.

- **Reviews** (REQ-PRREVIEW-001, #85). CI gains Reviews: the pull requests you have to review, why each is listed (you, your team, a watched author or repository), its size, whether it is green or which check failed, the review decision, your own last review, and how long it has waited. Re-reviews (commits since your review) come first, then the longest waiting; approved, green and mergeable ones are greyed out last. It reads GitHub with your own read-only token from `[reviews] token_file`, one search per bucket every ten minutes. Signed in only, or without `[auth]` only on a warte bound to loopback, since titles and authors are private work data.

- **A Seams view, and an intake for reports** (REQ-REPORTS-001, #76, #87). Compliance gains Seams: every cross-repository contract the weekly seam-check finds, with its status, provider and consumers, violations first, then warnings and open questions, and the report marked stale after 8 days. The checker posts its report to `POST /api/reports/seam-check` with a token that may post only that (`reports:write:seam-check`); warte checks it and keeps the latest. Signed in only, since the report covers private repositories. The incident ledger follows once its report carries a schema.

- **`warte admit`** (REQ-QUEUE-005, #70). Asks for admission before a pull request and exits with the verdict: 0 open, 10 batch, 11 hold, 1 on any error. `warte admit --repo R --kind K && gh pr create ...` can no longer open a pull request against a batch or a hold, and an unreachable warte is never a go.

- **Your night window from Focus** (REQ-FOCUS-001, #180). `warte probe focus` on the Mac reads the Sleep Focus's schedule and turns it into the attention schedule's available hours (22:30 to 06:30 at night gives 06:30 to 22:30); `--write` updates only `available` in the attention file and never touches `off`. It needs Full Disk Access and sends nothing anywhere. Anything uncertain, such as an unreadable or changed file, a disabled schedule, a Sleep Focus driven by Health, or a schedule for some days only, writes nothing and says why.

- **Answer the agents' decisions in warte** (REQ-DECIDE-001, #184). Agents gains Decisions: every open decision an agent has asked, security and red-main ones first, with its options and the recommended one marked. Each option is a button, with an optional note for the agent. Only you, signed in as the owner, can answer, from this page; warte checks that the decision is still open, at the same revision, and offered that option, then hands the answer to the agent that asked, which picks it up once. Answered or withdrawn decisions disappear.

- **The night glance** (REQ-GLANCE-001, #179). `/glance` is one phone-sized line, and `GET /api/glance` the same as JSON: either "All quiet, N decisions wait for the next window", or a short list of only what cannot wait: a decision tagged security or red-main (or the tags in `[glance] always_open`), a repository red on its default branch, a release that failed and was not rerun green, a critically full disk. Routine decisions and silent agents are only counted, never listed. Signed-in only; it answers and triggers nothing.
- **Heartbeats may say how a session stands.** `POST /api/agents/{id}/heartbeat` accepts `{"status": "ended" | "idle" | "working"}`; a beat without a status is as before. A database migration adds the field.

- **An architecture view** (REQ-ARCHVIEW-001). Machines gains Architecture: the hosts, services, agent sessions, credential stores and devices of the setup, grouped by trust zone, with every connection, whether it is authenticated and encrypted, which credential it presents, and its STPA-Sec controllers. Connections that cross a zone are marked, and those that cross without authentication or encryption come first, highlighted. It reads an `architecture.v1` file from `[architecture] file`, as your model export writes it; `warte arch check FILE` checks one (exit 0, 1 or 2). Credentials are named, never shown, and a file holding anything that looks like a secret is refused. The view shows data only when you are signed in; without `[auth]` it shows none, and `GET /api/architecture` needs a token with the new right `architecture:read`. The contract is in `warte docs architecture-view`.

- **Fleet agent transport v2: QUIC, mutual TLS and relay-sec** (REQ-SEC-003, #41). With `[hub] quic`, the ground station listens for agents over QUIC with TLS 1.3 mutual authentication against warte's CA, runs relay-sec's handshake on the first stream, and takes only packets sealed under that session: housekeeping in DATAGRAM frames, the ledger on streams. A certificate that does not chain or is revoked, a host without a security association, a bad tag and a replayed epoch or frame are refused and counted under Health, Ground station internals, Transport. `warte probe enroll` now also hands out the agent's SPI and relay-sec key (saved as `telemetry-sa.json`, mode 0600), and `warte probe revoke` deletes them. Wire v1 over UDP keeps working beside it until `require_quic` is set. The contract is in `warte docs ground-station`. A database migration adds the security associations.

- **Your attention schedule in warte** (REQ-ATTN-001, #181). Decision windows, available hours, focus blocks, off periods and timezone are kept per login and served at `GET /api/attention` in pulseengine.eu's `attention.schema.json` shape, which the notice client already asks for first. Edit yours under **My hours**, next to the sign-out link. An agent reads the schedule of the person it works for when its token is minted with `--right agents:read --owner <subject>`; without a schedule or an owner it gets 404 and keeps its local file, as before. Only you can change your schedule, from the app, guarded by a per-session CSRF token and an origin check; every rule is checked before anything is stored, and a broken field is named, never its value. A database migration adds the schedules.

- **Sensitive reads need an agent token even without a login** (REQ-API-007, #46). Without `[auth]`, `GET /api/agents/{id}/data`, `/api/access/list/{agent}`, `/api/artifacts/{id}/download` and `/api/sync/state` now answer 401 without a warte token and 403 without `agents:read`; data and access lists answer only for the token's own agent unless it holds `agents:any`. Fleet status, the registry list and the dashboard stay open without `[auth]`, and with `[auth]` a login opens these four as before. A browser without `[auth]` can no longer download artifacts from the Artifacts view. **Upgrade:** a client that reads agent data without `[auth]` needs a token with `agents:read`, and `agents:any` to read other agents; give it one before upgrading, or it gets 401 or 403.
- **Docs:** an agent behind a sandbox network proxy that cannot resolve mDNS names needs a resolvable `WARTE_URL` (`warte docs github-tokens`).

- **Runner usage per repository** (REQ-CI-009). `GET /api/runner-usage?repo=&from=&until=` reports one repository's runner-minutes in total, per runner pool and per event, minutes per run and per pull-request branch, and per pool the runner wait at the 50th and 90th percentile, for a window of up to 31 ledger days. It reads only the job ledger, names no runner, and answers `null`, not 0, where there are no samples. Only public repositories are answered; a private, archived or unknown name gets the same 404. Compare two windows to see what a CI change did.
- **Agents may be granted workflows write** (REQ-GHTOKEN-005). `warte agents repos grant <agent> workflows:write` lets that agent's GitHub tokens push changes under `.github/workflows/`, which GitHub refuses without it; `revoke` takes it back and its live tokens are revoked within a minute. Like `actions:write` it is off by default, per agent, set only on the host, and never part of the `[github_app]` permissions. A database migration adds the grant, off for every existing agent.
- **jig shadow pilot** (REQ-CI-008). CI calls the shared jig baseline (guard, pins, supply, planted controls) and its required verdict, pinned by commit SHA, beside warte's own jobs. sieve classifies each pull request without skipping anything yet. An advisory canary-stable job builds and tests on Rust stable, reported by name in the verdict and never red on its own. CI now runs on every pull request and in the merge queue. The required checks are unchanged.

## v1.6.42 — 2026-11-21

- **The app switcher is a menu at the top right** (REQ-NAV-003). A four-dot button opens a panel with the home link and every app, each with a mark in a tile, its name and its description; the current app's tile is filled. Escape or a tap outside closes it. The links are the same as before, one per entry in the nav file, and the page is unchanged without `[nav]`.
- **nav v2: an optional mark per app** (REQ-NAV-003). warte accepts nav files of version 1 and 2. In version 2 an app may carry a `mark` of 1 to 8 characters; without one the menu shows the first letter of the name. Switch the file to version 2 only after every app on the host accepts it; `warte nav check` reports the version it read.

## v1.6.41 — 2026-11-21

- **Five groups instead of 19 tabs** (REQ-DASH-019, #187). The menu is Now (North Star, Overview, Outages, Briefing), CI, Machines, Agents and Compliance; the open group's views form a second row, and a group opens on its first view. With no view in the address the page still opens on Overview. Every view keeps its route and address, so links and bookmarks open it and its group. Friction and Artifacts leave the row while empty, the row says what it hides, and a link still opens them. Groups carry red and amber counts: outages on Now, forecasts on Machines, failing or stale temper checks on Compliance. `GET /api/dashboard/nav-state` answers both.
- **A "Needs your attention" strip under the menu** (REQ-DASH-020, #187). It shows only while something waits, and each item opens its view: a disk 95% full or more (counted, no host named) and each workflow red on a public repository's default branch. Both kinds may show at any hour; routine items wait for the owner's attention schedule (#181).

## v1.6.40 — 2026-11-21

- **A North Star view** (REQ-NS-005). The North Star tab, also linked from the Overview line, shows what pulseengine.eu's /north-star page shows, from the same published files: the North Star sentence, then one card per objective with its value as "N of M" and a bar, the change since the previous value and its age, the evidence rows with links, what is not counted, every commitment with the current period marked, the products and tool repositories that pull it, and the indicator, guard and blind spot, always shown. States come from published fields only: unmeasured (never 0), stale after a month (31 days; the age in red, the value kept), off-target only when a commitment publishes `target_value`, and "no repo in the denominator" for `of = 0`. Each card lists one value per varve layer of the current period from what warte observed, labelled as warte's own, never interpolated. `GET /api/north-star` adds `board`.

## v1.6.39 — 2026-11-21

- **Lockfiles are enforced and audited** (REQ-CI-007). Every cargo build, test and clippy in CI and the release build pass `--locked`, so an out-of-date Cargo.lock fails instead of being rewritten. A new CI job, Dependency audit, runs cargo audit on Cargo.lock and npm audit on the Playwright lock with no advisory waived, after planted controls that must fail on every run: a stale lock, a RustSec advisory and an npm advisory. Fixed on the way: quick-xml 0.37 to 0.42 for the feed parser (RUSTSEC-2026-0194, -0195; an entity in a feed title now keeps its surrounding spaces) and @playwright/test 1.50.1 to 1.55.1 (GHSA-7mvr-c777-76hp). The Rust toolchain is pinned to exactly 1.100.0 in every CI and release job instead of the floating `stable`, so a new Rust release reaches the build only as a reviewed change (found by jig's pin check).
- **sqlx 0.8 to 0.9** (RUSTSEC-2026-0459). The bundled SQLite moves to libsqlite3-sys 0.40, past the fix for uninitialized page-cache memory with a database and -wal of different page sizes. sqlx 0.9 also drops rsa from Cargo.lock (RUSTSEC-2023-0071). No code changes; migrations and queries are unchanged.

## v1.6.38 — 2026-11-20

- **Public servers are checked against the operating system's trust store** (REQ-TLS-001). warte no longer carries its own root list (webpki-roots); it reads the system keychain on macOS and the system CA bundle on Linux when it builds a client, so a CA distrust arrives with the host's package updates instead of a warte release. A host needs its CA bundle (`ca-certificates` on Debian and Ubuntu). A CA configured with `ca_bundle`, `WARTE_CA_BUNDLE`, `--ca-cert` or `WARTE_CA_CERT` is still trusted in addition, and a proxy CA already in the system store needs no setting.

## v1.6.37 — 2026-11-20

- **Per-agent GitHub tokens** (REQ-GHTOKEN-001..004, #189). With `[github_app]`, an agent exchanges its warte token (new right `github:token`, bound to its own name) at `POST /api/agents/{name}/github-token` for a GitHub App installation token that lasts one hour and reaches only the repositories the operator assigned on the host with `warte agents repos`. Permissions are contents, pull requests and issues write plus actions and metadata read; `actions: write` is granted per agent. Requests may only narrow. Tokens are never written anywhere, are revoked within a minute when the agent is removed or its scope narrowed, and are rate-limited (12 per agent, 300 in all per hour; a live token is reused). `github-tokens.jsonl` audits every issuance without the token. On the agent, `warte agent github-token` and the git credential helper `warte agent git-credential` get a token without a file. Without `[github_app]` nothing changes. Guide: `warte docs github-tokens`.

## v1.6.36 — 2026-11-20

- **The North Star on the Overview** (REQ-NS-001, the first bet of the North Star release plan in docs/plans/2026-11-19-north-star-release.md). With `[north_star]`, warte reads pulseengine.eu's published North Star and indicator files every 6 hours, keeps every observation, and shows one line on the Overview (for example `O2 1/2 (2 d) · O4 1/839 (1 d) · 3 unmeasured`) and the detail at `GET /api/north-star`: value, previous value, age, guard and blind spot. An objective without a published file is unmeasured, never 0; a removed file turns it unmeasured at the next poll; data older than 45 days is stale. warte renders and does not compute.

## v1.6.35 — 2026-11-19

- **Health opens with the operator duties** (REQ-OPS-005). The duties come first, then the agent and CI counts and the timers. The telemetry link and the collection errors are folded under "Ground station internals", whose summary says whether anything needs a look. The CI host's panel is gone from Health: its swap and pressure lines moved to its card on Machines, which already showed load, memory and disks.

## v1.6.34 — 2026-11-19

- **The briefing shows what is red now and strikes through what was done** (REQ-BRIEF-007). Above the bullets, a red block lists each workflow whose latest finished run failed on a repository's default branch or as a scheduled run, linked to the run; a later green run clears it. The IT section lists the period's merged pull requests and closed issues with titles, struck through. Ledger job records carry the run's branch as optional `br`; records from older agents are counted as a gap, never guessed red.

## v1.6.33 — 2026-11-18

- **Registering an agent twice returns the same agent** (REQ-API-006). `POST /api/agents/register` with a name this warte already has returns that agent's id, re-issues its certificate and updates its repo, identity type and key, instead of adding a second agent with the same name. Agents duplicated by older releases stay; register returns the newest of them, which is also the first one `GET /api/agents` lists.
- **`warte agents rm <id> --reason …`** removes such a duplicate on the host, against its own database and never over HTTP. It refuses an unknown id, an agent holding access policies, and one with data rows unless `--with-data`; each removal is logged with its reason in `agents-removed.jsonl` next to the database.
- **A missing temper report is noticed across restarts** (REQ-TEMPER-003). warte timed "no temper report since warte started" from its own start, so a ground station redeployed more often than `stale_after_s` never raised it. The first time it listened is now kept in `temper-since` in the hub data directory.

## v1.6.32 — 2026-11-18

- **Disk holders carry a cleanup verdict, contract disk-hygiene v1** (REQ-PRESSURE-003). `warte probe pressure` gives every scratchpad, `target/` and worktree a `verdict`: `in-use` when a live session or any process has its working directory inside it, `dirty` for a worktree with uncommitted changes or commits on no remote, `unknown` when git fails or takes over 20 s, else `idle`, with `why`. Before, a worktree a session used from its main checkout showed `live: false`, which a cleanup could read as unused. docs/topics/disk-hygiene.md states what a cleanup may remove (`idle` only), the thresholds and the kill criteria. warte still deletes nothing.

## v1.6.31 — 2026-11-18

- **Agent session lifecycle, contract lifecycle v1** (REQ-SESS-002). `warte sessions status|start|pause|resume|rm --config sessions.json` starts and keeps the sessions a sessions v1 file lists. `start` starts each missing session (enabled, not paused, not running) as a detached zellij session running `claude --remote-control <name>` with the listed model, effort and permission mode, resuming the newest session id for its directory; `--dry-run` prints the argv. warte never kills a process: there is no stop command, and `rm` is refused while the session runs and never deletes a transcript. Every action takes a `--reason`, kept in a local event log. It reads no hostnames.
- **CI on a pinned Ubuntu image** (REQ-CI-006). Every GitHub-hosted Ubuntu job, including the fork guard's hosted fallback and the release jobs, runs on `ubuntu-24.04` instead of `ubuntu-latest`, which GitHub is moving to Ubuntu 26.04. tests/ci_workflows.rs fails on any `ubuntu-latest` outside a comment.

## v1.6.30 — 2026-11-18

- **Agent tokens can read their own records** (REQ-API-005). A new mintable right, `agents:read`, lets a warte agent token through the login gate on `GET /api/agents` and on `GET /api/agents/{id}` and `/data` for its own agent; another agent's id stays `403` unless the token also holds `agents:any`. It is not in a bare mint: `warte token mint <agent> --right agents:read` adds it. A notice client resolves its id from the list and reads back what it posted.

## v1.6.29 — 2026-11-14

- **Briefing catch-up after missed periods** (REQ-BRIEF-006). When no model text arrived for one or more periods, the next briefing covers them too: its facts start the day after the last model-written briefing, at most 7 days back, and it replaces the plain briefings it covers (the view says how many). `GET /api/briefing/facts` returns the longer period and `replaces`. A submission may send `until`; if the period has grown since the job read the facts, it is refused with "read the facts again". The operator kit's job sends it.
- **CI runner routing fails closed** (REQ-CI-003). Build, Clippy and Rivet run self-hosted only for a push or for a pull request whose head repository is this repository; any other pull request, including one whose fork was deleted, runs GitHub-hosted. The earlier `head.repo.fork` test sent a pull request with no head repository to self-hosted. tests/ci_workflows.rs requires the new expression.

## v1.6.28 — 2026-11-14

- **Raspberry Pi under-voltage and throttling** (REQ-PROBE-018). The probe reads the `rpi_volt` hwmon alarm, `vcgencmd get_throttled` and the kernel's "Undervoltage detected" count since boot, all without root. Under-voltage or throttling now is red; under-voltage since boot is amber (red at 10 or more messages) and stays on the host card until reboot, so it cannot hide between two reports. The Power charts gain under-voltage, throttling and the message count. Older probes send no power field and are read as before.

## v1.6.27 — 2026-11-13

- **News from the tools' public feeds, contract news v1** (REQ-NEWS-001). With `[news]` listing Atom or RSS feeds (a GitHub repository's `releases.atom` is one), warte polls them daily and keeps every entry: source, date, title, link, a plain-text excerpt and a content hash. `warte news --since 2026-11-01 [--source …] [--grep …]` and `GET /api/news` answer "what changed from then to now". A reader with the `news:write` right marks items found, decided, landed or dismissed through `POST /api/news/state`, and the mark survives edits to the upstream notes. Feed text is stored as plain text and served as data. `GET /api/news/sources` shows each feed's last poll as a result kind, never a raw error.

## v1.6.26 — 2026-11-13

- **Agent session list, contract sessions v1** (REQ-SESS-001). One JSON file lists the agent sessions a machine runs: id, remote-control name, working directory, model, effort, permission mode, machine role and an enabled flag, every field required. `warte sessions check <file>` exits 1 naming the file and the field when a rule fails. This is the first part of the agent-fleet procedure warte publishes; a deployment's private configuration renders the file per machine and runs the check before deploying it.
- **`warte nav check <file> [--self <id>]`** (REQ-NAV-002) gives the verdict startup would, with the same message, so a configuration can refuse a bad nav file before it can stop an app.
- **nav v1 refuses `\` in URLs.** `/\evil.example` passed the rule "starts with `/`, not `//`", and browsers read `/\` as `//`, an off-site link. A file with a backslash URL now stops startup.
- **Arrays in place of objects are refused** in both contracts; serde accepted `"home": ["t", "/"]` as a positional struct. The contracts now also state that `version` is the integer 1, duplicate keys are refused, `"desc": null` means no description and lengths count Unicode code points.
- **A value of the wrong type now names its field** in both contracts (`apps[1].name: invalid type …`); serde's message alone did not.

## v1.6.25 — 2026-11-12

- **Home link and app switcher, contract nav v1** (REQ-NAV-001). With `[nav] file = "…"` and `self = "warte"`, warte reads one JSON file that the operator writes for all apps on a host. The dashboard header then shows `← <home>` and every app in file order, with warte's own entry marked as current. The file is checked once at startup, and a broken rule stops startup with the field named. The rules (version, unknown keys, id, name, URL and description limits, 1 to 20 apps) are the contract in `warte docs nav`, so every app that renders nav v1 accepts and refuses the same files. Without `[nav]` the page is byte-identical to before.

## v1.6.24 — 2026-11-12

- **Fix: v1.6.23 did not start on a database an earlier release had migrated** (REQ-STORE-003). v1.6.23 edited a comment in the released migration `005_drop_ci_telemetry.sql`. sqlx checksums the whole file, so v1.6.23 exited with "migration 5 was previously applied but has been modified" on any existing database; a fresh one was fine. Do not run v1.6.23 on an existing database; v1.6.22 and v1.6.24 work. The file is restored byte for byte. `warte::db::RELEASED_MIGRATIONS` pins the SHA-384 of every released migration, and a test fails on any edit. Another test starts the build on a database that recorded the released checksums, and checks that a different checksum is refused. Released migrations are exempt from the private-name scan, because their bytes are frozen. Checked by hand as well: on a database made by the v1.6.22 binary, v1.6.23 exits and this build runs.
- **The briefing job asks for the exact shape and tries once more** (REQ-BRIEF-005). The first one-day briefing was refused because the model did not send exactly three bullets, so the plain version stood. The operator kit's `jobs/briefing.sh` now spells out that `bullets` is an array of exactly three strings, written even on a quiet day, and checks the shape before posting. A refused answer gets one more model call that carries the refusal reason; after a second refusal the job exits non-zero and the plain version stays. A test runs the script against a live warte with a fake model; the previous script fails it.

## v1.6.23 — 2026-11-12

- **warte is a public template** (REQ-TEMPLATE-001). Public warte no longer names the owners' private configuration repository or their own hosts. The text says "fleet agent", "the original hub" or a generic example host instead, including in the rivet artifacts.
  - **Brand setting:** the hub page's name is now a setting, `warte hub --brand`, default warte.
  - **Defaults:** the default hub data directory is `/var/lib/warte-hub`, and the hint for importing from the original hub is now `warte migrate hub`.
  - **Name check:** a new test scans every tracked file against SHA-256 hashes of the forbidden words, so the check itself names none. It fails on an empty scan and spares existing requirement IDs; planting a name turns it red.
  - **Not changed:** existing requirement IDs and git history.
- **Contracts for what a deployment feeds warte** (REQ-TEMPLATE-002). Four interfaces are now versioned contracts, each stating its version, its first release and its changes:
  - the fleet agent's wire format: CCSDS APIDs, ledger record fields including `sig`, and day manifests, in `ground-station.md`;
  - job state files and the expected-jobs manifest, in the new `warte docs job-state`;
  - the costs report schema;
  - the operator duties.

  Tests fail when the ledger record fields, the APIDs or the job state fields drift from the documents. The hub's `openapi.json` is now warte's own contract, titled "warte hub".

## v1.6.22 — 2026-11-12

- **Briefing period setting** (REQ-BRIEF-004). A new setting, `[briefing] period_days`, sets the briefing period length from 1 to 7 UTC days. The default stays at 2, so existing installs don't change; any other value stops warte at start. Set to 1, the briefing covers yesterday and is written every day, to go with a daily model run.
  - **Periods:** counted from the epoch, so consecutive periods follow on without gaps or overlap, and every install with the same length agrees on them.
  - **Text:** the plain version says "a quiet day", "two days" or "N days", and the count check accepts the period length.
- **Fix: a model briefing that names the date was refused.** The count check (REQ-BRIEF-002) treated the year as a number not in the facts: the first live model run got "the number 2026 is not in the facts". The year, month and day of every date in the period now count as facts, and so does a day written day.month (`10.11`). A year outside the period is still refused.

## v1.6.21 — 2026-11-12

- **Shared incidents** (REQ-CI-005, DD-CI-002). When one cause fails CI jobs in several repositories, warte now shows it once instead of once per failure. The case that prompted it is the 2026-11-11 DNS outage, when apt failed the same way in warte, gale and others.
  - **Signature:** each failed job gets an error signature: a resolver failure, a connection timeout or refusal, or server errors (HTTP 500 to 504), each for one host. It is built from fixed patterns in the end of the job's log. No log text, path or secret is kept or shown, and a record carrying anything outside this vocabulary is ignored.
  - **Grouping:** failures with the same signature in two or more repositories, each within an hour of the last, form one incident. The overview has a Shared incidents panel covering the last day, an ongoing incident raises an alert, and `GET /api/incidents` returns the incidents.
  - **Host names:** a host is named only when it is a well-known public dependency or a name the dependency canaries watch. Any other host still groups the same way, but is shown only as "a host".
  - **Where signatures come from:** in GitHub-only mode, warte reads the log of each failed job from the last day once (at most 30 per ledger pass) and keeps only the signature. The download host never receives the token. Job records gain an optional `sig` field, so older agents keep working; the fleet agent will send them in a later release of the agent.
  - REQ-CI-005 moved from v1.7.0 to v1.6.21 as a logged scope decision.

## v1.6.20 — 2026-11-12

- **CI health trends** (REQ-PREDICT-005, DD-PREDICT-004). This is the fourth part of predictive maintenance. warte compares the last seven days of CI with the seven before, from the finished-job ledger, so it makes no extra GitHub requests and works in GitHub-only mode. It looks at:
  - the failure rate, per repository and overall;
  - flaky jobs, meaning jobs that failed and then passed when the run was re-run;
  - the queue wait per runner pool;
  - how long a release run takes.

  It calls out only large changes that rest on enough data. Examples are a failure rate of 10% or more that at least doubled, or a queue wait of 5 minutes or more that at least doubled. The overview has a new CI health panel, and `GET /api/ci-health` returns the same data.

## v1.6.19 — 2026-11-12

- **Expiry dates** (REQ-PREDICT-004, DD-PREDICT-003). This is the third part of predictive maintenance. warte lists what runs out, soonest first. Without any configuration that is its own CA and TLS certificates, and the token each job last used, shown by the job's name. An optional `[expiry]` section adds:
  - TLS endpoints: warte reads every certificate the endpoint sends without trusting it, so a proxy's internal intermediate is checked too;
  - PEM files, for roots that endpoints do not send;
  - dates warte cannot read for itself, such as signing keys and GitHub App keys.

  An end date within 30 days is an amber outage finding, and within 7 days or past it a red one, so the alerts notify. The overview has a new Expiring panel, and `GET /api/expiry` returns the same list. Endpoints and files are shown by label, never by address or path. No new dependency.

## v1.6.18 — 2026-11-12

- **Dependency canaries** (REQ-PREDICT-003, DD-PREDICT-002). This is the second part of predictive maintenance. With `[canaries]`, warte resolves the names your CI downloads from (for example the Ubuntu mirrors, crates.io, ghcr.io and npm) every five minutes. It asks each configured resolver directly and the system's resolver too.
  - A failure counts after two rounds in a row, and warte names the likely cause from which resolvers still answer:
    - a name that fails through some resolvers but resolves through others is a resolver problem, which is what happened on 2026-11-11;
    - a name that fails everywhere is the dependency's DNS;
    - a resolver that answers no name is that resolver;
    - nothing resolving anywhere is warte's network.
  - Each cause is an outage finding, so the alerts notify. The overview's new Dependencies panel and `GET /api/canaries` show every check.
  - Resolvers are shown by label only, never by address. The query is written in warte, so no DNS library is added.
  - It works with or without a ground station, so it also runs in GitHub-only mode.

## v1.6.17 — 2026-11-11

- **The operator kit** (REQ-OPS-001..004). This release writes down what whoever runs warte owes it, ships a template for each duty, and shows which duties are done. Until now the reference operator held this knowledge privately.
  - `docs/topics/operator.md` (`warte docs operator`) lists the duties: feed the CI source, run a probe on each machine, send the costs and skill-usage reports, run the briefing and triage jobs, and provide a login. Each comes with how often, its token right, and when warte calls it late.
  - `deploy/operator/` holds the templates, with placeholders only. That means systemd units for warte and the probe, a launchd plist, a Caddy snippet, and job scripts for costs, briefing and triage run by one `warte-job@.service`. The scripts read their token from a systemd credential, never from the command line or the environment.
  - Every release now carries `operator-kit-<version>.tar.gz`, made with `git archive` from the tagged commit and listed in the signed `SHA256SUMS.txt`, so an operator fetches and verifies it like the binary.
  - **Operator duties** on the Health view and `GET /api/operator` (signed in) show each duty as met, late or not set up, judged from warte's own data.
  - Tests keep the document, the templates and the code in step: every right is named, every route and `warte` command a template uses exists and parses, and no template holds a real host, address or secret.
- **`--config` is honoured** (REQ-DEPLOY-003). Every command accepted `--config` and `WARTE_CONFIG` but read `./warte.toml` regardless, so a service started from another directory ran on defaults. The named file is now the one read, and a named file that does not exist stops warte.

## v1.6.16 — 2026-11-11

- **Coming up: disks and memory forecast before they fill** (REQ-PREDICT-001/002, DD-PREDICT-001). This is the first part of predictive maintenance. For every machine that reports, warte fits a straight line through the last week's hourly means of each disk's used share and of memory use. It lists a forecast when the line rises steadily (R² at least 0.7), rests on at least 24 hours and 12 points, and reaches 95% within 14 days at its current rate.

  Each forecast shows its evidence: the value now, the rate per day, the date, and the data it rests on. Too little data is counted as such, never forecast. The overview shows the forecasts as a Coming up panel, and `/api/forecast` answers the same, open like `/api/machines`. A forecast due within 3 days is an amber outage finding and within 1 day a red one, so the alerts notify.
- **The self-probe no longer blocks the server** (REQ-PROBE-001). On a Mac, sysinfo's disk listing has taken 31 s. The ground station's own probe ran it on an async thread, holding that thread for as long as the call took. On a single-threaded runtime that stalls everything, which made a ground-station test fail most of the time on a developer Mac. Process and disk listing now run on the blocking pool.
- REQ-CI-005 (backlog): failures that share one cause across repositories are to be shown as one incident. This comes from the 2026-11-11 Google Public DNS failure for Canonical's package servers.

## v1.6.15 — 2026-11-11

- **The v1.6.11 and v1.6.14 changes get their own requirements**, so they can be released. Both tags were refused by the release gate because no rivet artifact was scoped to them, and neither has a GitHub release. REQ-COSTS-003: a counter that was not measured shows as not measured, never as 0 (the v1.6.11 change). REQ-COSTS-004: a report whose newest data is more than a day old is stale (the v1.6.14 change). No code changes; v1.6.15 carries both.

## v1.6.14 — 2026-11-11

- **A fresh costs report with old data is stale** (REQ-COSTS-002). On 2026-11-11 the transcript archive had failed for three days. The nightly report was generated on time from stale input and showed as "fresh". warte now compares the newest day with data against the report's generation. More than a day apart makes the report stale, and the Costs view says the input may have stopped. `/api/costs` adds `data_through` and `data_lag_days`.

## v1.6.13 — 2026-11-11

- **Login through Zitadel** (DD-AUTH-001, REQ-AUTH-001..003). With an `[auth]` section, personal data needs a login. That means costs, skills, briefing, triage, agents, artifacts, Ask, friction and health. Fleet status stays open on the LAN, and so do the APIs agents and probes use.

  warte never sees a password. Either a proxy passes the provider's JWT, or **Sign in** hands the browser to Zitadel (code flow with PKCE, state and nonce) and warte keeps a server-side session behind an HttpOnly, Secure, SameSite=Lax cookie. Either way warte verifies the signature (JWKS), issuer, audience and expiry. Roles come from Zitadel project roles (viewer, member, owner). `alg: none`, shared-secret tokens and bare identity headers are refused.

  Every read route has a data class, and a route without one needs a login and fails a test. Without `[auth]` nothing changes.

  An independent security review before release found six issues, all fixed with a test each:
  - A login is bound to the browser that started it (login CSRF).
  - The return path is a local path from a short allow-list. A tab character could turn it into another site on a root deployment.
  - Only warte's project-scoped roles count.
  - A flood of login starts pushes out the oldest instead of locking everyone out.
  - The provider's keys are fetched at most once a minute, even while it is down.
  - The local test issuer is matched by exact host.

  Tokens with a `crit` header are refused, and `ca_bundle` trusts a LAN CA for the provider.

## v1.6.12 — 2026-11-11

- **Issue triage queue** (REQ-TRIAGE-001/002). Every 10 minutes warte reads the organisation's public event feed, without a token and with its ETag, and queues each issue a person opens or reopens. Bots, configured logins, pull requests and issues carrying an agent marker are skipped. `GET /api/triage` hands the oldest out, at most 10 an hour, and counts the rest. The reply run, posting as its own bot outside warte, marks each one done with `triage:write`. warte stays read-only on GitHub. Configure with `[triage] org = ...`.
- **The briefing's plain version claims counts only** (REQ-BRIEF-002). The first live briefing said the checks "held those changes back until they passed" and that "the agents" finished the work. Neither is in the facts: a failed job may be on main or never fixed, and merged pull requests include people's and bots'. It now names the counts and the repositories with the most failed jobs. The open pull requests are counted in full, not capped at the 20 listed. Template briefings already kept are written again from their facts when shown.

## v1.6.11 — 2026-11-11

- **Costs schema 2: `loop_guard_fired` is optional** (REQ-COSTS-002). Where no loop guard is installed, the extractor leaves it out, and the Costs view says "not measured" instead of a 0 that could never be anything else. Asked for by the owner through the extractor's maintainer.

## v1.6.10 — 2026-11-11

- **The briefing** (REQ-BRIEF-001..003). Every two days, a Briefing view says what the agents did:
  - one line anyone understands;
  - three plain bullets: done; what went wrong and how it was caught; what waits for you;
  - collapsed, the numbers for an IT reader: merged pull requests, closed issues, releases, CI runs and failed jobs per repository, pull requests open for more than a day, this week's notional cost against last week's, and the setup changes of the last two weeks.

  How it is made:
  - The facts are read from GitHub without a token, so only public repositories appear.
  - warte writes a plain version from the facts at once.
  - A scheduled model run elsewhere may post a friendlier text with `briefing:write`. It is kept only if every repository, number and version it names is in the facts; otherwise the plain version stays and the view says why.
  - Every briefing is kept with its facts. Configure with `[briefing] org = ...`.
- **Crash loops of template units are told apart** (REQ-PROBE-016). The probe kept restart counts per template, so twelve `github-runner@runnerN.service` instances collapsed onto `github-runner@.service`. The list showed it twice, and the deltas were wrong. Counts are now kept per instance on the machine. What is published is one entry per template, with the worst instance's restarts, and names the instances that restarted when their name is a plain word (`runner3`); an instance named after a path or a user id is never shown. The probes need this release for it.

## v1.6.9 — 2026-11-10

- **Costs schema 2** (REQ-COSTS-002). The nightly costs report may now carry `weeks`: per ISO week, the sessions; advisor calls, compactions, cross-session messages received and SendMessage calls, main sessions and subagents apart; and per repository and active skill, tool uses and tool errors by tool (MCP tools by server), permission denials, failure streaks (3 or more in a row) and loop-guard firings. Counts and names only: error text, a raw MCP tool name, a path or more errors than uses refuse the report. The Costs view shows the newest week against the one before, the failed calls by tool and the wasted effort by repository and skill. Schema 1 is still accepted. The schema is in `warte docs costs-schema`.
- **An idle scene** (REQ-DASH-018). After two minutes without a key, click or move, a translucent seasonal layer drifts over the dashboard, which stays readable underneath; any input takes it away. The theme changes every month (frost, carnival, spring rain, blossom, seeds, fireflies, the lake, shooting stars, migration, leaves, lanterns, Advent lights; six months on in the southern hemisphere), and calendar moments take over on their day: carnival, Easter, the solstices, the Perseids, Halloween, St. Martin, the Advent Sundays, New Year's fireworks. The caption has the sun (daylight left, or when it rises), the moon's phase drawn as it is, the weather and a fact from the ground station. warte stores no location: the browser's time zone stands in. Off with `?calm` or `[idle] enabled = false`; `[idle] weather = false` keeps the browser from calling Open-Meteo.
- **Machines view** (REQ-PROBE-003) verified: Beszel is retired.

## v1.6.8 — 2026-11-10

- **The monthly report works without a fleet agent** (REQ-RUNNERS-005). The GitHub source now keeps the job ledger: every `ledger_interval_s` (600) it reads the finished jobs of the scanned repos for the last `ledger_days` (2) days and today, records each once, and marks a day complete only when the day is over, every run created on it has finished and its jobs were read. Runner minutes, costs per pool, waits and flow efficiency in `/api/report` then come from GitHub's own records. Listings go out with their ETag, finished runs are read once and complete days are not listed again. The report matches GitHub runner names to their labels in this mode too.

## v1.6.7 — 2026-11-08

What went unnoticed on a host for days now reaches Outages and the outage alerts. On one host, temper crash-looped for two days and a newer kernel waited 22 days for a reboot; warte showed neither.

- **Red machine findings and late feeds are outages** (REQ-TEMPER-003). The outage alerts only ever looked at the CI fleet and GitHub's status. Now Outages has a "machines and feeds" panel and the alerts notify red machine findings and a temper report that is missing or older than `[temper] stale_after_s`.
- **Crash loops are found** (REQ-PROBE-016). A `Restart=` loop never reaches `failed`, so failed units missed it. The probe reports services whose restart count rose since its last report or that wait to restart; 3 or more in one interval is red.
- **A pending reboot is found from the files themselves** (REQ-PROBE-015): Debian's reboot-required file with its package count, or a newer kernel in `/boot` than the one running. Amber at once, red after 7 days, its age taken from the files, so it no longer resets.
- **ext4 errors are reported** (REQ-PROBE-017). Each mounted ext4 filesystem's error count, read without root: amber above zero, red when it rose. On gale an SD card's write failure showed only as a failed unattended-upgrades unit.
- **Kernel drift compares like with like**: machines of the same OS, architecture and kernel flavour. One VPS's amd64 kernel was reported "behind" the Raspberry Pis'.

The probes need this release for the reboot reason and the crash loops.

## v1.6.6 — 2026-11-08

- **GitHub runners are told apart** (REQ-RUNNERS-001..004). GitHub-hosted jobs no longer share one `hosted` pool: each runs-on label is its own pool (`hosted:ubuntu-latest`, `hosted:macos-15`, `hosted:linux-16core`), with a kind (standard hosted, larger hosted, self-hosted) and an OS. CI history charts queued and busy per pool; start estimates use each pool's own waits; the monthly report shows runner minutes per pool and, where `[runners]` gives a per-minute rate, a notional cost. **API change:** `pool` in `/api/eta`, `/api/report` and the queue now reads `hosted:<label>` for GitHub-hosted jobs (old records keep `hosted`).
- **A runner inventory in config** (REQ-RUNNERS-002). Where GitHub refuses to list the org's runners (GitHub Enterprise without admin rights), `[[runners.pool]]` gives each pool's labels, count, kind, OS and size; idle capacity then shows. Where GitHub lists runners, its list wins. Each runner says where it is known from (`config`, `inferred`).
- Not yet: without a fleet agent the monthly report has no job ledger (REQ-RUNNERS-005, next release); at home the fleet agent still reports GitHub-hosted finished jobs as one `hosted` pool until it sends the label.

## v1.6.5 — 2026-11-08

- **Disk pressure** (REQ-PRESSURE-001, REQ-PRESSURE-002). `GET /api/pressure?host=` answers whether a host is low on disk: a verdict per writable volume (`ok`, `low` under 20 GB free, `critical` under 10 GB, both set in `[pressure]`), the host's being the worst, and the GB that agent scratchpads, `target/` directories and git worktrees hold there, as totals only. Who holds it is shown only on the machine: `warte probe pressure` lists each holder with its path, session id, live sessions and size, largest first. The probe sizes holders only while a volume is low, at most every 10 minutes, within 60 seconds, on the low volumes only; it follows no symlink and deletes nothing.

## v1.6.4 — 2026-11-08

- **The retired `/ci` paths answer `410 Gone` with their replacement** (REQ-SMITHY-008). Since v1.6.3 they answered a bare `404`, and an agent calling `/ci/api/eta` could read the failed call as "nothing queued". Now each answers `410` with JSON naming the path under warte's own API (`/ci/api/eta?repo=spar&pr=1` → `/api/eta?repo=spar&pr=1`, `/ci/api/state` → `/api/queue`).

## v1.6.3 — 2026-11-08

`/ci` is retired: everything it offered is in warte's own API and dashboard since v1.6.2.

- **`/ci` is retired** (REQ-SMITHY-007). `warte serve` no longer mounts the absorbed hub page and API under `/ci`; it answers `404`. Everything it offered is under warte's own API and dashboard: `/ci/api/eta` → `/api/eta`, `/ci/status.md` → `/api/status.md`, `/ci/api/report` and `/ci/report.md` → `/api/report` and `/api/report.md`, `/ci/api/history` → `/api/history/fleet`, the page → the CI history and Health views. `/ci/api/state` has no successor (it carried raw log lines). The standalone `warte hub` still serves the old API on its own port.

## v1.6.2 — 2026-11-07

Everything the ground station's `/ci` page offered, in warte's own API and dashboard: the start estimate, status as Markdown, the monthly conveyor-belt report, fleet trends and the CI host's timers. `/ci` itself still answers in this release; it is retired in the next.

- **The `/ci` page's history and reports, in warte** (REQ-SMITHY-006). A new **CI history** view: fleet trends (runners busy and online, jobs queued on our runners and on GitHub's, the longest wait, PRs waiting, the CI host's load) over 6 h, 24 h or 7 d, and the monthly conveyor-belt report (work against waiting per pool, whether the runner pool is the bottleneck by hour, the busiest workflows, the runners) for this and the two previous months. **Health** shows the CI host's timers. Under warte's API: `/api/status.md`, `/api/report`, `/api/report.md` and `/api/history/fleet`, the same answers as their `/ci` counterparts. `/ci` stays until its readers have moved.
- **`/api/eta` under warte's own API** (REQ-SMITHY-005). The start estimate that was only at `/ci/api/eta`: per running job where and for how long, per queued part its pool, how long it waited and when it probably starts (`start_in_low_s`, `start_in_high_s`, `overdue`, `basis`). Same answer as `/ci/api/eta`, which stays for now; agents and the ci-status skill can move to `/api/eta` before the `/ci` view is retired.

## v1.6.1 — 2026-11-07

Agents as they are: "waiting for you" only when an agent asks you, done and idle otherwise; Copilot CLI and Mistral Vibe recognised; `warte probe install-hooks`; each probe's version and certificate end on its card. The probes need this release for the new hook states and Vibe; probes older than 1.5.0 cannot renew their certificate.

- **`warte probe install-hooks` offers the activity hook to every agent here** (DD-PROBE-003). Claude Code (`~/.claude/settings.json`), Copilot CLI (its own `~/.copilot/hooks/warte.json`) and Mistral Vibe (two entries appended to `~/.vibe/hooks.toml`). It shows the exact change, writes only after a yes (or `--yes`), backs each file up next to itself, keeps every other hook and setting (untouched keys in `settings.json` keep their exact text) and adds nothing where the hook is already there. `warte docs cli-reference` lists the events per agent.

- **"Waiting for you" means the agent is asking you** (REQ-PROBE-014). Every session that finished its turn showed as waiting, orange with a beacon, for as long as it sat there: on the main Mac most had been "waiting" for days. Now only a permission prompt, a question or a form counts as waiting. A finished turn is "done", and after 30 minutes "idle", parked without a beacon. The probe reports since when, and the airport shows "waiting for you · 5 min". Activity files from older hooks are read as done. A probe older than this sends "waiting for you" without a time, and the airport shows that as done too, so the map is right before the probes are updated.
- **The airport shows every session**. A machine draws at most 6 planes; its label now says "12 agents (+6 not drawn) · 1 asking you", and selecting it lists every session with its state and how long. The perimeter fence's caption no longer swallows clicks on the machine label under it.
- **Copilot CLI and Mistral Vibe sessions are recognised, once each**. Vibe (`vibe-rs` and its `vibe-app-server`) was not recognised at all; a Copilot CLI installed with npm counted twice (its loader and its native binary). The probe keeps the innermost process of such a pair. `warte probe hook` understands Copilot's and Vibe's hook events and tool names, and takes `--event` for hook configs that name the event themselves.
- **macOS: smartctl from Homebrew is found under launchd** (REQ-PROBE-012). A launchd agent's PATH has no `/opt/homebrew/sbin`, so the probe never found smartctl there; it now also looks in `/opt/homebrew/sbin` and `/usr/local/sbin`. Only on macOS: on Linux the root collector runs only the `smartctl` on its PATH.

- **Each machine shows its probe version and when its certificate ends** (REQ-PROBE-013). The card adds the version after "via probe", marked when it is older than the ground station's, and the date the certificate ends; `/api/machines` publishes both (`report.probe_version`, `cert_until`). Probes older than 1.5.0 cannot renew their certificate: a finding says so 14 days before it ends (red at 3 days) and names the version needed. A probe that can renew but still has under 7 days left is a finding too (red at 2 days), because renewal starts at 10. An older version alone is not a finding.

## v1.6.0 — 2026-11-06

Machine history and hardware. warte now keeps 90 days of history for every number a probe reports and charts it, and probes report health, network, temperatures, processes and hardware. Items in v1.6.0's rivet scope that were not built (40, among them the Devices view, the airport map and the AADL fleet model) moved to v1.7.0.

- **No "collector not running" where there is nothing to collect** (REQ-PROBE-012). A machine whose disks have no SMART (SD card, virtio, a USB-attached SSD) reports the privileged collector as `none`, whether or not a collector is installed. Before, the ground station's own card said "SMART: collector not running" because its SSD is on USB.

- **Probes report hardware: disk health, debug probes and boards, GPUs** (REQ-PROBE-012, #52). Disks get SMART status, wear, media errors, power-on hours and temperature; USB devices are listed with the driver holding them, and debug probes (J-Link, ST-LINK, CMSIS-DAP, Raspberry Pi Debug Probe, Black Magic, FTDI, LPC-Link2, XDS110, Espressif, EDBG, …) are recognised by id; GPUs with model and, with nvidia-smi, load, memory and temperature. Findings: SMART failing (red), wear at 80 % (amber) / 95 % (red), media errors, and a debug probe seen this week that is gone. Cards get a chip per attached probe kind; the history gets Disk health and Hardware groups and an "Attached now" list. No serial numbers are published. On Linux SMART needs root, and the probe gets none: `warte probe privileged`, a separate root oneshot with no network, writes SMART to a file that the probe reads as untrusted data (strict schema, size cap, names and values re-checked) and reports "privileged collector not running" when it is missing or stale (`warte docs probe-privileged` has both systemd units). On macOS the probe reads SMART itself, unprivileged.

- **An open machine history stays open** (REQ-MHIST-003). The 30-second refresh folded it again after a few seconds. The page now tells the server which histories are open, and it renders them open and filled in. The address holds the open machine and the range (`#machines/<host>?range=7d`), so a reload or a shared link opens the same history.

- **Probes report health, network, temperatures and processes** (REQ-PROBE-011, #52). Each report now carries CPU and memory pressure and OOM kills (Linux), per-interface traffic and errors (loopback and virtual interfaces left out), temperatures per sensor family (macOS too, without root: IOKit as an ordinary user), battery charge and cycles, the top 5 processes by CPU and by memory (names only, summed per name), failed systemd units, reboot required, pending (security) updates (apt every 6 h, macOS `softwareupdate` daily) and NTP state and clock offset (Linux). All of it except the process list becomes machine history, charted under Network, Temperature, Health and Power; the process list shows under "Processes now" in a machine's history; cards get chips for failed units, reboot, updates, battery and the hottest sensor. New findings: failed units, reboot required over 3 days, security updates pending over 7 days, clock off by over 500 ms (red over 5 s), NTP not synchronised, an OOM kill in the last hour, a sensor near or at its critical temperature. Names pass a strict whitelist or are dropped; the read API publishes the block without error text. On its first run on the main Mac it showed one process holding a full core and 33 `node` processes using about 7 cores, which is the load of 10.6 on 10 cores.

- **Terraform for one hosting setup moved out of the public repo**: `terraform/main.tf` and REQ-DEPLOY-001/TEST-DEPLOY-001 are gone from warte; deployment lives in the private infrastructure repository.

- **Machine history: numbers over time, not just now** (REQ-MHIST-001..003). Beszel kept a few series and too little of them. warte now keeps every machine's numbers itself, in its own file next to the machines state (`history.redb`, pure-Rust redb): per minute for 7 days and hourly min/avg/max for 90 days (`[history] keep_days`). Every probe report goes in (load and load per core, memory, swap, disk used per mount, disk IO per device and IO pressure on Linux, agent sessions, uptime), and so does every ground-station snapshot (CPU and memory pressure, runners online/busy/offline, per-runner CPU and memory, queue depth and longest wait), the ground station's existing 7 days imported once. Only names and numbers are stored. Writes are buffered for the SD card (durable every 5 minutes and at shutdown) and a store error never touches a report: it is one amber finding. The Machines view gets trend lines on each card with a 1 h · 24 h · 7 d · 90 d switch that the browser remembers, and a collapsible full history per machine grouped by CPU, memory, disks, IO, runners, queue and agents, with hover values; gaps break the line. Disk, load, memory and IO findings link to their chart. `GET /api/history/machines[/<host>/metrics|/<host>/series]` serves the series. Works the same without a fleet agent, so GitHub-only setups get charts too.

- **Probe inventory: what agents actually run** (REQ-PROBE-010, #52). The session-start hook checks, in the agent's own PATH, every tool varve has a shim for, and records the ones another binary shadows; the probe adds their versions. The probe also reports installed Claude Code plugins and the machine's scheduled jobs with their last result (macOS LaunchAgents, systemd timers, crontab schedule and program name, never arguments). Machines shows them folded on each card and raises drift findings: tools run unpinned, a scheduled job whose last run failed, a plugin behind the newest version installed anywhere. On the first run on the main Mac it found varve's shims missing from agents' PATH (8 tools unpinned, rivet 0.38.0 among them) and a monthly job killed with signal 9. The read API and the views show where a binary comes from ("cargo install", "Homebrew") instead of its path, and only a count of what could not be read.

- **Outages and alerts without a fleet agent** (REQ-ALERT-002). In GitHub-only mode the findings are worded for GitHub ("No GitHub scan for …", "GitHub scan: …") instead of a fleet agent and a telemetry link, and a rate limit is its own finding instead of only stale data. A secondary rate limit (`retry-after`) is now remembered, so no request goes out before it lifts. Documented under "Without a fleet agent".

- **Skills view: which agent skills are actually used** (REQ-SKILLS-001, #125). Same design as Costs: a workstation job counts skill invocations in its local agent transcripts and pushes one `skill-usage.v1` report, whole, by `POST /api/skill-usage` (new right `skills:write`: `warte token mint <agent> --right skills:write`) or as a file (`[hub] skill_usage_file`, re-read when it changes). warte keeps the latest report per `source` and shows, per skill, invocations (model / slash / subagent), sessions and SKILL.md reads, summed and per source; the installed skills never invoked; the share of sessions using any skill; and each report's window and age. `GET /api/skill-usage` serves the reports. Unknown fields, free text (a strict character class on every string) and negative counts are rejected with a 400, nothing is stored, and the reason never quotes the input.

- **Outage alerts no longer flood** (REQ-ALERT-001). In their first night live they recorded 100 notices in 4.5 hours, 82 of them packet loss: when the link lost ~1.5%, each of 46 telemetry streams opened its own finding in the same minute and cleared one by one, and CPU pressure hovering at 10% opened and cleared six times. Packet loss is now one finding for the link ("loses packets on 46 streams, worst …"); amber findings wait five evaluations to open and fifteen to clear (red keeps two and three); and one evaluation records at most five notices, the rest folded into one summary.

- **GitHub's status in Outages, and hosted jobs stuck in the queue detected** (REQ-STATUS-001, REQ-DASH-008/009, #120). On 2026-11-04 GitHub had two Actions incidents and up to 61 GitHub-hosted jobs queued against ~17 running, while Outages showed only a disk warning and "GitHub's own status is not monitored yet": the status client was built but never called, although its requirements were accepted. Outages now reads githubstatus.com's `summary.json` (one request, 5 min cache, 5 s timeout, a failure retried after a minute, no GitHub API calls): overall status, components not operational, unresolved incidents, https links only. GitHub-hosted jobs queued 15 min or more are a *degraded* finding per runner type. `status_url = "off"` now really turns it off.

- **Outage alerts reach the owner** (REQ-ALERT-001). Every minute the server evaluates the findings Outages shows (the fleet's and GitHub's) and records a factory notice (`notice.v1`, schema version 2) under its agent `warte-alerts` when one opens, escalates or clears, so `notice.py digest` / `review` show it under the owner's attention settings. A finding opens after two consecutive evaluations and clears after three without it; while open it does not repeat unless it gets worse.

- **The Overview shows Outages at a glance** (REQ-DASH-017): the number of findings, the worst one, and GitHub's status, in a strip that opens Outages.

- **Hosted queue history per runner type** (REQ-HIST-001). Each history point carries GitHub-hosted queued and running jobs per `runs-on` label (the 12 busiest), so a backlog can be attributed to macOS or Linux afterwards. Older points without it still load.

- Removed the unmounted placeholder `src/server/auth.rs` (#60); the auth middleware in use is `crate::auth`.

- **Agent bearer tokens can be minted** (REQ-API-003). The server signed and verified tokens but nothing issued one, so every agent write got 401. `warte token mint <agent-id> [--valid-hours N]` prints a token on the ground station host. The signing key was a fresh random key per start; it is now a seed file (`token-seed`, mode 0600, created on first start), so tokens survive restarts. Deleting that file invalidates every token.

- **Tokens carry rights, and write only as their own agent** (REQ-API-004, #117). Each write route now needs its right in the token (`agents:register`, `agents:heartbeat`, `agents:data`, `access:grant`, `access:revoke`, `sync:update`, `costs:write`); without it the answer is 403, and a missing or invalid token stays 401. On `agents/register` the `name`, and on `agents/{id}/...` the name of the agents row `{id}`, must equal the token's agent id unless the token holds `agents:any`. `POST /agents/{id}/data` for an unknown agent is 404, not 500. A write route with no row in the table is refused. `warte token mint` keeps the three agent rights by default; `--any-agent` adds `agents:any`, `--right <r>` (repeatable) adds a named right, and an unknown right is an error. **Tokens minted before this change keep working for agent writes only as their own agent, and no longer reach `access/*`, `sync/update` or `costs`: re-mint with `--right costs:write` for the cost job, and with `--any-agent` for a token that posts as many agents.** The contract lists each route's right.

## v1.5.1 — 2026-11-04

- **temper's compliance report, via its host's probe** (REQ-TEMPER-002, DD-TEMPER-002). temper drops its HTML dashboard; its results reach warte instead. temper writes `temper-report.v1` (enums, identifiers, times and hex only) on its own host, and that host's probe sends it with `warte probe send --feed temper=<path>`: one CCSDS segmented sequence on APID 0x400, the relay-ccsds codec of the CI agent's telemetry, signed with the probe key. warte accepts it only from the `[temper] host` probe, fresh, not replayed, from an unrevoked certificate, and valid against the schema (rejected whole otherwise, the input never quoted). The new **Compliance** view and `GET /api/compliance` show failed checks worst first, temper's failed or stuck tasks, its reviews and its own GitHub API use, and say when the last full sweep is older than 26 h. warte makes no GitHub API calls for it.
- **Fixed:** the auth middleware kept its own list of the open probe routes instead of the documented one; it now uses that list, and a test posts to each route without a token.
- **Release assets the pulseengine varve layer can carry.**
  - The signed checksums are now `SHA256SUMS.txt` and `SHA256SUMS.txt.cosign.bundle`, the PulseEngine release standard. varve's layer deposit reads only those names, so under the old ones the pulseengine realm could not carry warte. **Anyone who fetches `SHA256SUMS` or `SHA256SUMS.cosign.bundle` by name must switch to the new names.**
  - `sbom.json` is in the checksums, so the cosign signature now covers the SBOM.
  - Each binary has SLSA build provenance: `gh attestation verify warte-<version>-<platform> --repo pulseengine/warte`.

## v1.5.0 — 2026-11-04

Probes on every machine: they enroll, send signed reports, renew their own certificates and report disk IO. warte also runs on GitHub Enterprise without runner-admin rights and without burning the token's rate limit. Not started items moved to v1.6.0 (owner's decision 2026-11-04): QUIC/relay-sec transport, sigil signing, the varve layer, live push, Devices, Topology, mDNS, advisories.

- **Probes enroll, send and renew.**
  - **Enrollment** (DD-PROBE-002): `warte probe token --host <h>` on the ground station mints a one-time token (15 min, single use, bound to the host, stored as its SHA-256). `warte probe enroll <token> --ground <url>` on the machine makes its key locally (0600) and sends only a certificate request; warte's CA signs a 30-day certificate for the token's host.
  - **Signed reports** (REQ-PROBE-006): `warte probe send` signs its report with that key and posts it to `POST /api/probe/report`. It is stored only if the certificate is warte's and valid, names the report's host, the signature verifies, and the report is fresh and newer than the last one (no replays). A signature, not mutual TLS, so it works behind a reverse proxy.
  - **Renewal** (REQ-PROBE-007): at two thirds of its life, `probe send` renews first: a CSR for the same key, signed with it, to `POST /api/probe/renew`, no token. An expired certificate needs a new token. `warte probe revoke --host <h>` refuses every certificate the host holds now (migration 007).
  - The release build fails unless `warte probe --help` lists `enroll`, `send` and `hook`: v1.4.0 had only `report` and broke a probe host it was installed on.
  - Releases ship `linux-arm64` too, for probes on Raspberry Pis (REQ-RELEASE-006).
- **Probe IO** (REQ-PROBE-008): on Linux, reports carry each block device behind a reported disk, whether it spins, its busy share, time per request and rates since the previous report, and IO pressure (PSI). Findings: a spinning disk at 60 % busy or 100 ms per request is amber, 90 % red; IO pressure at 20 % amber, 50 % red. Optional fields: old probes and ground stations keep working. `/api/machines` publishes `io`; a test fails when a report field is neither published nor listed as hidden on purpose.
- **Walking agents that say what they do** (REQ-PROBE-009): `warte probe hook`, run by Claude Code's hooks, records only a verb ("editing", "running tests", "waiting for you") per agent; the airport shows agents walking with their repo and verb.
- **Airport map** (REQ-DASH-015, part 1): the fleet as an airport, from live data: the ground station as the tower, machines as piers, boards as stands, agent sessions as planes, busy runners as planes on runways with their PR, job and time, the queue as a holding pattern. Full screen with `f`. Every string is drawn as text, never markup.
- **Jobs view** (REQ-JOBS-001): scheduled jobs across hosts from the state files `pe-job` writes, against a manifest: ok, failing, overdue (no success within its window) or missing. A stopped timer or a dead host shows as overdue, not as silence.
- **GitHub as the CI source, at enterprise scale.**
  - **Rate limits** (REQ-GHSRC-003): every listing is asked again with its ETag; an unchanged one is a 304, which GitHub does not count. warte sends nothing while `rate_reserve` (150) or fewer requests are left, so other users of the token keep headroom. The default interval is now 120 s.
  - **Without runner-admin rights** (REQ-GHSRC-004): when the org runner list is unreadable (403, or 404 for ordinary members), busy self-hosted runners are taken from their running jobs, so Queue, Ask, `/api/eta` and admission count running self-hosted work. The Overview shows "self-hosted jobs running" instead of runways 0/0.
  - **Runner groups without a `self-hosted` label** (REQ-GHSRC-005): `self_hosted_labels` (`WARTE_SELF_HOSTED_LABELS`), `*` wildcards, case-insensitive.
- **Critical Path draws the chain** (REQ-DASH-006, #44): `repo_dependencies` in warte.toml declares which repo depends on which. The view shows the longest chain with a repo queued or running, its bottleneck, and a lower bound on release time from the measured pool waits. The path search now walks every simple path and needs a blocking repo, as the requirement says. rivet externals and GitHub's dependency graph as sources follow (REQ-CRIT-001, v1.6.0).
- **Ask refreshes itself** (REQ-DASH-016): its answer and in-flight list re-ask every 30 s while visible; the form stays as typed.
- **the original hub retired** (REQ-MIGRATE-001, REQ-SMITHY-004): warte's ground station replaced it in place, reading its data directory as-is, after a parallel run in which one fleet agent fed both and a full UTC day of ledgers matched (6765 records, 0 differences).
- **A config file that does not parse stops warte from starting** (REQ-DEPLOY-002). Before, warte fell back to its defaults and ran for minutes without its hub, fleet model and jobs while looking healthy.
- **Docs:** enterprise deployment notes (REQ-DOCS-010): GHE data residency behind a TLS-intercepting proxy, a static musl build, HTTP basic auth in front with the three probe routes left open (the documented Caddy matcher is checked against the server's exempt paths).
- **CI:** all GitHub Actions pinned to commit SHAs.

## v1.4.0 — 2026-10-29

One release for everything since v1.3.2: the ground station absorbed into warte, warte without a fleet agent (GitHub API, including `.ghe.com`), machine supervision, the agent APIs, and the control-tower dashboard. Machine supervision covers the ground station's own machine and the CI host; other machines join once probes can enroll and send (v1.5.0). Retiring the original hub follows its parity run (moved to v1.5.0).


- **Fleet model** (REQ-FLEET-001). The fleet a deployment intends (machines, where they live, which bench board is attached to which machine) is an AADL model of the new `Warte_Fleet` types (`architecture/fleet/`), instantiated with spar. `warte fleet show` reads the instance, and exits 1 when the model has problems. With `fleet_model` set, warte compares the model with what reports in: `GET /api/fleet`, plus a "model vs reality" panel in Machines that draws modelled-but-silent machines dashed. spar models; warte draws.
- **Costs:** a `costs_file` that exists but cannot be read (a denied directory, a unit sandbox hiding the path) is now shown as rejected, with the error kind (`cannot read the report: permission denied`), instead of looking like "no report received yet" (#80). Only a missing file stays the quiet empty state.
- **GitHub's API as a CI source** (#81, REQ-GHSRC-001/002). warte now works without a fleet agent: set `WARTE_GITHUB_API_URL` (default `https://api.github.com`; `https://api.<tenant>.ghe.com` for Enterprise Cloud with data residency; `…/api/v3` for GHES), `WARTE_GITHUB_ORG` and `WARTE_GITHUB_TOKEN`. The scan fills the ground station's model, so every view and the agent APIs work unchanged. It follows paging, waits out rate limits, and shows a refused token in Health and Outages. `WARTE_CA_BUNDLE` trusts a TLS-intercepting proxy's CA. The status-page URL is configurable or `off`. The `WARTE_GITHUB_ORG`/`WARTE_GITHUB_TOKEN` settings, parsed but unused since v1.3, now drive this source.
- **Costs view** and `GET /api/costs` (REQ-COSTS-001). They show the notional cost of agent chats and subagents, labelled **notional list price, not billed**: list prices applied to the token counts in agent transcripts.
  - **What it shows:** $ per day for the last 30 days, the top sessions, repositories and models, and subagent spend by task category. It also shows the share of subagent work that ran on a cheaper tier than its caller.
  - **How the report arrives:** a workstation job copies it to the ground station (`[hub] costs_file`, re-read when it changes). `POST /api/costs` also takes it, behind bearer-token auth.
  - **What gets rejected:** reports with unknown fields, free text in a name, or bad amounts. Nothing from them is stored, and the reason shown never quotes the input. The read API is public (#46), so a task description must not reach it.
- The dashboard view lives in the URL (`#machines`, `#queue`, ...). A reload stays on the view, a link opens it, and back/forward move between views. Before, a reload always went back to the Overview.
- **Security:** removed the permissive CORS layer. It let any web page a LAN user opened read warte's whole unauthenticated read API cross-origin. Nothing needed it: the dashboard is same-origin, and agents use the CLI. `/api/machines` publishes a reduced record, without tool paths, tool error output, process ids or working directories.
- **Machines view** and `GET /api/machines` (REQ-PROBE-001/003). The ground station probes its own machine every minute (`[hub] probe_self`, on by default) and shows a card per machine: OS, kernel, load, memory, disks, agent CLIs with versions, and agent sessions. The CI host gets a card from the fleet agent's data. Findings across machines, worst first: kernel or tool versions behind the newest seen, disks at 85% or more, low memory, load above the core count, and machines silent for 3 minutes. More machines appear as they are enrolled.
- **`warte probe report`** (REQ-PROBE-001, first part) prints what a machine is and runs: OS, kernel and architecture, CPU and load, memory and swap, disks, the agent CLIs and tools on PATH with their versions (`claude`, `copilot`, `codex`, `gh`, `varve`), and the agent sessions running now. It is read-only and sends nothing yet. For agent processes it reports the agent, pid, start time and working-directory name, never command lines. Sending (QUIC + mTLS + relay-sec), one-time-token enrollment (DD-PROBE-002) and hook-based agent state (DD-PROBE-003) build on it.

- **Every view now reads the ground station, not just the Overview.**
  - **Ask** lists everything queued or running right now; click a row to ask, no typing. The repo field suggests the repos in flight.
  - **Queue** shows each pool with a meter and its measured waits, plus every queued run on the departures board.
  - **Critical Path** shows which repos hold the queue, and each pool's p50/p90/max wait on one scale.
  - **Health** shows the CI host's load, memory, swap, CPU/memory/IO pressure and disks, the telemetry link's loss per stream, and collection errors.
  - **Outages** lists the problems detected now, worst first: stale telemetry, offline runners, OOM kills, full disks, pressure, overdue runs, link loss. It replaces a hardcoded "GitHub: operational" badge that claimed something warte never checked.
  - **Agents and Artifacts** get titles and empty states that say how to fill them.
- **Removed** the unauthenticated `/api/ws` and `/api/events`. They broadcast agent heartbeats and access-right grants and revocations to anyone who could reach warte, and nothing used them: the dashboard refreshes every 30 s, and agents use `/api/watch`. REQ-REALTIME-001 moves to v1.5.0 and returns with authentication.
- `warte watch --ca-cert <pem>` (or `WARTE_CA_CERT`) trusts a reverse proxy's local CA, e.g. Caddy's `tls internal`. Without it, watching `https://<host>/warte` failed with `UnknownIssuer`. A file holding no certificate is an error up front.
- **`warte watch --ci`** (REQ-WATCH-001/002, DD-WATCH-001) blocks until a PR's or branch's CI runs start or finish, then prints JSON and exits: 0 on a change, 3 on timeout, 2 on usage errors, 1 on errors. Agents run it as a background command instead of polling. The server side is the long-poll `GET /api/watch`. Its cursor is the CI state itself, so a caller resuming with `--since` cannot miss a change and the server keeps no event log. Holds are capped at 900 s, 8 per client and 1024 in total.
- **The Overview is a control tower** (REQ-DASH-014). It shows a runway gauge with one cell per runner, KPIs with two-hour trends and six hours of traffic, all drawn from the ground station's own history. Each runner is a flight strip showing what it is running, for how long, its cgroup CPU and memory, and whether GitHub's busy flag disagrees with the host. A departures board lists queued runs, longest waiting first. It estimates start from the pool's measured median wait and marks runs past p90 as overdue. Every view gets warte's own look: night sky, tower cyan for what is moving, amber for what is waiting, and a UTC tower clock. No new requests and no external assets: the page is still offline-capable, and motion stops under `prefers-reduced-motion`.
- `GET /api/queue` and `GET /api/admission` give agents a machine-readable queue and an `open | batch | hold` verdict before they open a PR (#55). The verdicts come from the ground station's snapshot, the thresholds live in warte, and stale data never gates. Documented in the new `/api/openapi.json`.

- **Ground station** (absorbed hub, DD-SMITHY-001): `warte hub` takes the original hub's flags and reads its data directory as-is; it serves the hub API unchanged. Behaviour on the ground-station host's real data was checked against the original hub's own binary: 0 differences in 26 requests (`scripts/hub-parity.sh`).
- `warte serve` runs the ground station in-process when warte.toml has a `[hub]` section, and mounts its API under `/ci`. The Queue, Critical Path, Ask and Health views now read the hub's live data, escape repo/branch/job names, and show the snapshot's real age.
- **Removed duplicates of the hub:**
  - the poller (never started), the GitHub and GitLab webhooks, and the `eta` module;
  - the `ci_jobs`, `wait_history` and `ci_status` tables (migration 005);
  - `warte migrate` for the original hub, which imported a format the original hub never had;
  - the stub `/api/dashboard/ask`.
  REQ-POLLER-*, REQ-CI-DATA-001, REQ-WEBHOOK-001/002 and REQ-ASK-* are deprecated in rivet and traced to DD-SMITHY-001.
- **Fixed:**
  - Routing: since at least v1.0.0 every API route was mounted at `/api/api/...`, so `/api/health` returned 404 and the dashboard page was unreachable. The API is now at `/api` and the dashboard at `/`.
  - The dashboard Ask form posted to a route that requires auth (401). Ask is now a read-only GET.
  - Views no longer show a hardcoded "fresh" badge, and the footer shows the real version.
  - Every dashboard view now HTML-escapes agent- and author-controlled text: agent names and repos, artifact fields, hardware boards, friction and schedule entries, and Ask input. Before, an agent could put script into the page for every dashboard viewer.
  - The leftover authentication exemption for `/api/webhooks/*` is removed together with the webhooks.
  - The dashboard uses relative URLs, so it works behind a path prefix (e.g. `https://<host>/warte/`). Unknown paths return a text 404; before, browsers saved the empty 404 response as `document.txt`.
- **Dashboard in a browser** (found on the ground-station host; HTTP-level tests had passed):
  - Overview was always empty: its response was an out-of-band swap into an element that didn't exist.
  - Ask fetched the whole page into the content area. Ask is now a view with its own form.
  - The footer claimed an SSE connection that never existed (no extension loaded, nothing publishing). It is replaced by a 30-second refresh of the current view until `warte watch` brings live updates.
  - htmx is vendored and served by warte (2.0.4, Zero-Clause BSD) instead of loaded from unpkg.com.
  - Overview now shows the fleet (runners, queue, freshness).
  - New Playwright suite (`tests/playwright`, modelled on rivet's) with a CI job; on the old dashboard 8 of its 18 tests fail.
- Deployment is environment-specific and no longer lives in this repository: it moved to the operators' private Ansible (a role for warte: hash-checked binary, systemd unit, Caddy route for private-network clients including the LAN's IPv6 prefix, landing-page link). This public repository keeps only generic documentation.
- **Traceability corrected:** REQ-CRIT-001 and REQ-DASH-006 had been `accepted`, but the Critical Path view never showed the dependency chain they describe (`CriticalPathComputer` is not called by any view). Both are back to `approved` for v1.5.0 (#44).

## v1.3.2

- Release pipeline: the SBOM job installed `cargo-cyclonedx` unpinned and called a flag (`--output-file`) the current release doesn't have, so v1.3.1's release run failed and no GitHub release was created. The tool is now pinned (0.5.9) and called with `--override-filename sbom` (CycloneDX 1.5). A new oracle requires every `cargo install` in the workflows to pin `--version` or `--rev`.
- The v1.3.1 release run otherwise confirmed the pipeline end to end: the rivet gate passed for the tag, both builds passed the `warte --version` check, and checksums and cosign signing succeeded.

## v1.3.1 — tagged 2026-10-28, not released

Tagged at `b5ce41c`; the release run failed at SBOM generation (fixed in v1.3.2), so there are no v1.3.1 binaries.

- CI installs rivet from `pulseengine/rivet` git at a pinned rev (v0.41.1, matching the varve layer). It used to install crates.io `rivet-cli`, which is a different project (#34).
- The release gate runs `rivet release status` for the tag being cut and fails on rivet's exit code (#34).
- CI jobs (build, test, clippy, rivet) run on the self-hosted `rust-cpu` pool. Pull requests from forks are routed to GitHub-hosted runners. That is routing, not isolation: a fork PR can edit the workflow, so the self-hosted runner-group policy and fork-PR approval are the actual boundary. All release jobs run on GitHub-hosted runners and restore no caches (#35).
- rivet is installed into a job-scoped `$RUNNER_TEMP` directory and never reused from `$HOME`; third-party actions are pinned to commit SHAs; workflows default to `bash`.
- Release assets: binaries, `SHA256SUMS` and the cosign bundle are now laid out flat, so signing and the GitHub release find them. Before this, every Release workflow run (v1.0.0–v1.3.0) failed, and the published releases have no assets. A missing asset now fails the release (`fail_on_unmatched_files`).
- License changed from MIT to **Apache-2.0**, the PulseEngine default; `LICENSE` added (there was none before). This also lets the original hub's code move into warte unchanged (v1.4.0).
- `tests/ci_workflows.rs` checks all of the above from the parsed workflow YAML; each check was confirmed to fail on an injected violation.
- Release notes moved from 13 root `RELEASE_NOTES_*` files into this changelog; root `SHA256SUMS*` files removed (they ship as release assets). `Cargo.toml` version now follows the release, and release CI checks that `warte --version` reports the tag (#39).

## v1.3.0

2 artifact(s) in scope: 2 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-CRIT-003` (accepted) — GitHub dependency graph API integration — auto-discover dependencies from GitHub

#### verification

- `TEST-CRIT-003` (accepted) — test_spdx_sbom_deserialization + test_integration_creation + test_integration_ghe — GitHub dependency graph API

### Limitations in relation to the committed scope

None — every artifact committed to v1.3.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

1 of 2 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-CRIT-003`

1 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-CRIT-003` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-CRIT-003` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 2 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v1.2.0

2 artifact(s) in scope: 2 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-CRIT-002` (accepted) — Rivet externals integration — auto-discover cross-repo dependencies for critical path

#### verification

- `TEST-CRIT-002` (accepted) — test_rivet_externals_deserialization + test_integration_creation + test_build_computer_with_manual_deps — rivet externals integration

### Limitations in relation to the committed scope

None — every artifact committed to v1.2.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

1 of 2 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-CRIT-002`

1 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-CRIT-002` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-CRIT-002` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 2 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v1.1.0

4 artifact(s) in scope: 4 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-CRIT-001` (accepted) — Critical path dependency graph — real repo dependencies from rivet/GitHub
- `REQ-DASH-012` (accepted) — FREE board listing in hardware availability — show all boards, not just claimed

#### verification

- `TEST-CRIT-001` (accepted) — test_critical_path_simple_chain + test_critical_path_with_blocking + test_critical_path_no_dependencies + test_repo_node_is_blocking — dependency graph critical path
- `TEST-DASH-009` (accepted) — FREE board listing in hardware availability — all boards from catalog + claims, FREE/CLAIMED status

### Limitations in relation to the committed scope

None — every artifact committed to v1.1.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

2 of 4 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-CRIT-001`
- `TEST-DASH-009`

2 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-CRIT-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-DASH-012` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-CRIT-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-DASH-009` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 4 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v1.0.0

4 artifact(s) in scope: 4 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-DASH-011` (accepted) — Hardware availability in queue view — boards free/claimed, by whom, since when
- `REQ-POLLER-002` (accepted) — Poller measured wait recording — record queued → started transitions from polling

#### verification

- `TEST-DASH-008` (accepted) — Hardware availability in queue view — boards CLAIMED/FREE, agent, duration
- `TEST-POLLER-002` (accepted) — Poller measured wait recording — queued → started transitions tracked, waits recorded in wait_history

### Limitations in relation to the committed scope

None — every artifact committed to v1.0.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

2 of 4 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-DASH-008`
- `TEST-POLLER-002`

2 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-DASH-011` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-POLLER-002` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-DASH-008` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-POLLER-002` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 4 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.9.0

3 artifact(s) in scope: 3 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-DASH-009` (accepted) — Wire StatusClient into outages view — real GitHub status in dashboard
- `REQ-DASH-010` (accepted) — Dashboard navigation — add buttons for queue, critical path, resources, outages, friction, schedule, health views

#### verification

- `TEST-DASH-007` (accepted) — StatusClient wired into outages view + nav buttons for all 11 dashboard views

### Limitations in relation to the committed scope

None — every artifact committed to v0.9.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

1 of 3 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-DASH-007`

2 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-DASH-009` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-DASH-010` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-DASH-007` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 3 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.8.0

6 artifact(s) in scope: 6 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-DEPLOY-001` (accepted) — Edge proxy deployment automation — Terraform for two VPS providers
- `REQ-STATUS-001` (accepted) — GitHub status API integration — real status from status.github.com
- `REQ-WEBHOOK-002` (accepted) — GitLab webhook endpoint — receive pipeline events

#### verification

- `TEST-DEPLOY-001` (accepted) — Terraform configuration — edge VPS + secondary VPS + WireGuard mesh + DNS
- `TEST-STATUS-001` (accepted) — test_status_client_creation + test_status_client_custom + test_status_serialization + test_incident_serialization — GitHub status API
- `TEST-WEBHOOK-002` (accepted) — GitLab webhook endpoint — X-Gitlab-Token verification + pipeline event processing

### Limitations in relation to the committed scope

None — every artifact committed to v0.8.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

3 of 6 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-DEPLOY-001`
- `TEST-STATUS-001`
- `TEST-WEBHOOK-002`

3 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-DEPLOY-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-STATUS-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-WEBHOOK-002` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-DEPLOY-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-STATUS-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-WEBHOOK-002` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 6 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.7.0

3 artifact(s) in scope: 3 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-DASH-007` (accepted) — Dashboard resources view — who needs what (RAM, disk, runners, boards)
- `REQ-DASH-008` (accepted) — Dashboard outages + friction views — GitHub status, fleet health, tool errors

#### verification

- `TEST-DASH-006` (accepted) — Dashboard resources + outages + friction + schedule + health views — complete dashboard

### Limitations in relation to the committed scope

None — every artifact committed to v0.7.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

1 of 3 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-DASH-006`

2 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-DASH-007` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-DASH-008` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-DASH-006` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 3 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.6.0

3 artifact(s) in scope: 3 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-DASH-005` (accepted) — Dashboard queue view — runner pool, waiting jobs, hardware availability
- `REQ-DASH-006` (accepted) — Dashboard critical path view — longest chain of dependent gates

#### verification

- `TEST-DASH-005` (accepted) — Dashboard queue + critical path views — runner pools, waiting jobs, bottlenecks, ETA pool stats

### Limitations in relation to the committed scope

None — every artifact committed to v0.6.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

1 of 3 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-DASH-005`

2 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-DASH-005` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-DASH-006` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-DASH-005` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 3 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.5.0

4 artifact(s) in scope: 4 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-POLLER-001` (accepted) — Periodic CI status poller — fallback when webhooks are not configured
- `REQ-WEBHOOK-001` (accepted) — GitHub webhook HTTP endpoint — receive workflow_run events

#### verification

- `TEST-POLLER-001` (accepted) — test_poller_config_default + test_poller_config_custom + test_poller_creation — periodic CI status poller
- `TEST-WEBHOOK-001` (accepted) — GitHub webhook endpoint — HMAC-SHA256 signature verification + workflow_run event processing

### Limitations in relation to the committed scope

None — every artifact committed to v0.5.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

2 of 4 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-POLLER-001`
- `TEST-WEBHOOK-001`

2 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-POLLER-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-WEBHOOK-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-POLLER-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-WEBHOOK-001` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 4 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.4.0

4 artifact(s) in scope: 4 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-CI-DATA-001` (accepted) — GitHub CI data collection — webhook receiver + status poller for ETA estimation
- `REQ-DASH-004` (accepted) — Dashboard HTML frontend — HTMX-based overview, ask, queue views

#### verification

- `TEST-CI-DATA-001` (accepted) — test_parse_datetime + test_infer_runner_pool + test_webhook_deserialization + test_process_webhook — GitHub CI data collection
- `TEST-DASH-004` (accepted) — Dashboard HTML frontend — HTMX-based overview, ask, agents, artifacts views with SSE

### Limitations in relation to the committed scope

None — every artifact committed to v0.4.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

2 of 4 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-CI-DATA-001`
- `TEST-DASH-004`

2 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-CI-DATA-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-DASH-004` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-CI-DATA-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-DASH-004` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 4 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.3.0

10 artifact(s) in scope: 10 delivered, 0 withheld.

### Functionalities provided

#### requirement

- `REQ-ASK-001` (accepted) — ETA estimation from measured waits (the ask feature)
- `REQ-ASK-002` (accepted) — ETA estimation API endpoint
- `REQ-ASK-003` (accepted) — Measured wait history storage
- `REQ-DISCOVERY-003` (accepted) — Full mDNS wire protocol via mdns-sd ServiceDaemon
- `REQ-REALTIME-001` (accepted) — WebSocket for real-time dashboard and mobile updates
- `REQ-SIGIL-001` (accepted) — Sigil/wsc signature verification for artifacts

#### verification

- `TEST-ASK-001` (accepted) — test_eta_estimator_no_samples + test_eta_estimator_with_samples + test_percentile — ETA estimation from measured waits
- `TEST-DISCOVERY-002` (accepted) — Full mDNS wire protocol via mdns-sd ServiceDaemon — register, browse, goodbye, TTL expiry
- `TEST-REALTIME-001` (accepted) — test_event_broadcaster + test_event_serialization + test_all_event_types — WebSocket/SSE real-time updates
- `TEST-SIGIL-001` (accepted) — test_sigil_verifier_creation + test_sha256_fallback_sign + test_sha256_fallback_verify + test_wsc_signature_serialization — sigil/wsc signatures

### Limitations in relation to the committed scope

None — every artifact committed to v0.3.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

4 of 10 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-ASK-001`
- `TEST-DISCOVERY-002`
- `TEST-REALTIME-001`
- `TEST-SIGIL-001`

6 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `REQ-ASK-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-ASK-002` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-ASK-003` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-DISCOVERY-003` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-REALTIME-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-SIGIL-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `TEST-ASK-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-DISCOVERY-002` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-REALTIME-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-SIGIL-001` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 10 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.2.0

29 artifact(s) in scope: 29 delivered, 0 withheld.

### Functionalities provided

#### design-decision

- `DD-DISCOVERY-001` (accepted) — mDNS via zeroconf crate, optional with static fallback
- `DD-DOCS-001` (accepted) — Embedded docs via clap + include_str! (like varve docs)
- `DD-PLATFORM-001` (accepted) — CiPlatform trait with GitHub + GitLab implementations
- `DD-RELEASE-001` (accepted) — Release pipeline via GitHub Actions + varve sbom + cosign
- `DD-RESEARCH-DB-001` (accepted) — BUILD: stay on SQLite + CRDT, evolve with per-table CRDT mapping
- `DD-RESEARCH-MDNS-001` (accepted) — ADOPT mdns-sd crate, BUILD discovery semantics in src/discovery/
- `DD-RESEARCH-TOOLS-001` (accepted) — BUILD: no adoption of similar tools — warte is purpose-built
- `DD-REUSE-001` (accepted) — Relay contract patterns: thin interfaces, seam traits, consumption contracts
- `DD-TEMPER-001` (accepted) — Temper as HTTP link, not code absorption

#### requirement

- `REQ-DISCOVERY-001` (accepted) — mDNS/Bonjour service discovery for multi-instance
- `REQ-DISCOVERY-002` (accepted) — Discovery security — mDNS over authenticated channel
- `REQ-DOCS-001` (accepted) — Embedded queryable documentation (warte docs)
- `REQ-DOCS-002` (accepted) — Documentation coverage check (warte docs check)
- `REQ-LAYER-001` (accepted) — Warte binary included in the varve toolchain layer
- `REQ-PLATFORM-001` (accepted) — Support enterprise GitHub (GHE) in addition to github.com
- `REQ-PLATFORM-002` (accepted) — Support GitLab CI as a platform
- `REQ-PLATFORM-003` (accepted) — Platform abstraction layer for CI providers
- `REQ-RELEASE-001` (accepted) — Release artifact pipeline (SHA256SUMS, SBOM, SLSA, cosign)
- `REQ-RELEASE-002` (accepted) — Release execution with V-model traceability gate
- `REQ-REUSE-001` (accepted) — Reuse relay's contract patterns for agent orchestration
- `REQ-TEMPER-001` (accepted) — Temper integration as optional link, not full absorption

#### verification

- `TEST-DISCOVERY-001` (accepted) — test_discovery_service_create + test_discovery_add_static_peer + test_discovery_update_peer — mDNS discovery service
- `TEST-DOCS-001` (accepted) — test_all_topics_load + test_coverage_passes + test_unknown_topic — embedded docs load and coverage check
- `TEST-DOCS-002` (accepted) — warte docs --check — CLI docs coverage command
- `TEST-LAYER-001` (accepted) — varve layer integration — warte.toml pin, varve-realms.toml, CLI conventions, embedded docs
- `TEST-PLATFORM-001` (accepted) — test_github_cloud/enterprise + test_gitlab_cloud/self_hosted + test_fleet_aggregator — CiPlatform trait
- `TEST-RELEASE-001` (accepted) — release-pipeline.sh + release.yml — SHA256SUMS, SBOM, SLSA, cosign, V-model gate
- `TEST-REUSE-001` (accepted) — test_agent_contract + test_consumption_contract + test_contract_serialization — relay contract patterns
- `TEST-TEMPER-001` (accepted) — test_temper_client_creation + test_temper_client_trailing_slash + test_temper_link_creation + test_dashboard_summary_serialization — temper HTTP link

### Limitations in relation to the committed scope

None — every artifact committed to v0.2.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

8 of 29 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `TEST-DISCOVERY-001`
- `TEST-DOCS-001`
- `TEST-DOCS-002`
- `TEST-LAYER-001`
- `TEST-PLATFORM-001`
- `TEST-RELEASE-001`
- `TEST-REUSE-001`
- `TEST-TEMPER-001`

1 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `DD-DISCOVERY-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-DOCS-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-PLATFORM-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-RELEASE-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-RESEARCH-DB-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-RESEARCH-MDNS-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-RESEARCH-TOOLS-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-REUSE-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-TEMPER-001` — 0 link(s), 0 source marker(s); decision-justification met
- `REQ-DISCOVERY-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-DISCOVERY-002` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-DOCS-001` — 2 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-DOCS-002` — 2 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-LAYER-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-PLATFORM-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-PLATFORM-002` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-PLATFORM-003` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-RELEASE-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-RELEASE-002` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-REUSE-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-TEMPER-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `TEST-DISCOVERY-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-DOCS-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-DOCS-002` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-LAYER-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-PLATFORM-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-RELEASE-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-REUSE-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-TEMPER-001` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 29 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled

## v0.1.0

61 artifact(s) in scope: 61 delivered, 0 withheld.

### Functionalities provided

#### aadl-analysis-result

- `AADL-ANALYSIS-001` (accepted) — SPAR EMV2 fault tree — single points of failure
- `AADL-ANALYSIS-002` (accepted) — SPAR connectivity analysis — data flow paths

#### aadl-component

- `AADL-COMP-001` (accepted) — EdgeProxy — sole internet-facing component (CTRL-004)
- `AADL-COMP-002` (accepted) — WarteInstance — the control tower (CTRL-001)
- `AADL-COMP-003` (accepted) — MobileClient — iOS/Android control (CTRL-003)
- `AADL-COMP-004` (accepted) — AgentRuntime — worker machine agent (CTRL-005)

#### aadl-flow

- `AADL-FLOW-001` (accepted) — Agent registration flow (mTLS authenticated)
- `AADL-FLOW-002` (accepted) — Artifact download flow (integrity-verified)
- `AADL-FLOW-003` (accepted) — Multi-instance sync flow (CRDT, mTLS)
- `AADL-FLOW-004` (accepted) — Mobile control flow (mTLS + biometric)

#### design-decision

- `DD-ARCH-001` (accepted) — Rust + Axum + Tokio for the server stack
- `DD-ARCH-002` (accepted) — SQLite for local state, with CRDT-based sync for multi-instance
- `DD-ARCH-003` (accepted) — mTLS with per-agent certificates for agent authentication
- `DD-ARCH-004` (accepted) — Sigil/wsc signatures for artifact integrity
- `DD-ARCH-005` (accepted) — Push-based revocation with active disconnection
- `DD-ARCH-006` (accepted) — WebSocket/SSE for real-time dashboard and mobile push
- `DD-ARCH-007` (accepted) — Edge proxy as the sole internet-facing component (two VPS providers)
- `DD-ARCH-008` (accepted) — Mobile app uses native iOS (Swift) and Android (Kotlin)
- `DD-ARCH-009` (accepted) — Migration from the original hub — agent fleet data import
- `DD-ARCH-010` (accepted) — Migration from temper — repo hardening config import
- `DD-ARCH-011` (accepted) — CLI follows PulseEngine CLI conventions
- `DD-ARCH-012` (accepted) — RBAC with per-resource, per-action scoping

#### requirement

- `REQ-ACCESS-001` (accepted) — Access rights are managed via a central policy service
- `REQ-ACCESS-002` (accepted) — Access revocation propagates within 5 seconds
- `REQ-ACCESS-003` (accepted) — Access rights are scoped per resource and action
- `REQ-AGENT-REG-001` (accepted) — Agent registration requires cryptographic identity proof
- `REQ-AGENT-REG-002` (accepted) — Agent identity is bound to a unique agent ID
- `REQ-API-001` (accepted) — REST API with structured JSON responses
- `REQ-API-002` (accepted) — API requires authentication for all mutating operations
- `REQ-ARTIFACT-001` (accepted) — Artifact downloads require agent authentication
- `REQ-ARTIFACT-002` (accepted) — Artifacts carry verifiable integrity proofs
- `REQ-ARTIFACT-003` (accepted) — Artifact download is scoped to agent access rights
- `REQ-CAPTURE-001` (accepted) — Agents capture and report structured data
- `REQ-CAPTURE-002` (accepted) — Captured data is queryable via the API
- `REQ-CLI-001` (accepted) — CLI follows PulseEngine CLI conventions
- `REQ-DASH-001` (accepted) — Dashboard displays status with freshness indicators
- `REQ-DASH-002` (accepted) — Dashboard provides agent registry overview
- `REQ-DASH-003` (accepted) — Dashboard provides CI status overview
- `REQ-EDGE-001` (accepted) — Edge proxy terminates TLS 1.3 and enforces rate limiting
- `REQ-EDGE-002` (accepted) — Edge proxy validates all requests against schemas
- `REQ-EDGE-003` (accepted) — Edge proxy auto-patches within 24 hours
- `REQ-MIGRATE-001` (accepted) — Migrate agent fleet data from the original hub
- `REQ-MIGRATE-002` (accepted) — Migrate repo hardening config from temper
- `REQ-SYNC-001` (accepted) — Instances synchronize state via an authenticated sync protocol
- `REQ-SYNC-002` (accepted) — Sync conflicts are detected and resolved deterministically
- `REQ-SYNC-003` (accepted) — Instance divergence is detected and alerted

#### verification

- `TEST-AADL-001` (accepted) — spar parse + spar analyze — AADL model validates with 0 errors
- `TEST-ACCESS-001` (accepted) — test_access_control_grant_revoke — grant, check, revoke lifecycle
- `TEST-ACCESS-002` (accepted) — test_access_control_orset_fail_safe — OR-Set concurrent grant+revoke resolves to REVOKED
- `TEST-AGENT-HB-001` (accepted) — test_agent_heartbeat — heartbeat updates agent health status
- `TEST-AGENT-REG-001` (accepted) — test_agent_registration — agent registration creates valid agent record
- `TEST-API-AUTH-001` (accepted) — test_token_issue_and_verify + test_token_expired + test_token_invalid_format + test_token_tampered + test_base64url_roundtrip — bearer token auth
- `TEST-ARTIFACT-001` (accepted) — test_artifact_store_and_integrity — store, download, verify integrity
- `TEST-CA-001` (accepted) — test_ca_create_and_load + test_issue_agent_cert — CA creates, loads, and issues agent certificates
- `TEST-CAPTURE-001` (accepted) — agent data capture and query endpoints
- `TEST-CLI-001` (accepted) — test_cli_version_format — CLI version follows PulseEngine conventions
- `TEST-DASH-001` (accepted) — dashboard overview returns agent and artifact counts
- `TEST-EDGE-003` (accepted) — Edge proxy auto-patching configuration — unattended-upgrades with 24h CVE window
- `TEST-HEALTH-001` (accepted) — health endpoint returns structured status with freshness
- `TEST-MIGRATE-001` (accepted) — test_migrate_hub + test_migrate_temper — migration commands import data from the original hub and temper
- `TEST-SYNC-001` (accepted) — test_sync_version_vectors — version vector increment, merge, divergence

### Limitations in relation to the committed scope

None — every artifact committed to v0.1.0 is release-ready.

### Result of verification measures

Each delivered artifact is judged by the traceability rules its schema declares for its type. A `verifies` link or source marker is evidence for any type.

25 of 61 delivered artifact(s) carry NO evidence (no `verifies` link, no source marker, and no traceability rule of their type met):

- `AADL-ANALYSIS-001`
- `AADL-ANALYSIS-002`
- `AADL-COMP-001`
- `AADL-COMP-002`
- `AADL-COMP-003`
- `AADL-COMP-004`
- `AADL-FLOW-001`
- `AADL-FLOW-002`
- `AADL-FLOW-003`
- `AADL-FLOW-004`
- `TEST-AADL-001`
- `TEST-ACCESS-001`
- `TEST-ACCESS-002`
- `TEST-AGENT-HB-001`
- `TEST-AGENT-REG-001`
- `TEST-API-AUTH-001`
- `TEST-ARTIFACT-001`
- `TEST-CA-001`
- `TEST-CAPTURE-001`
- `TEST-CLI-001`
- `TEST-DASH-001`
- `TEST-EDGE-003`
- `TEST-HEALTH-001`
- `TEST-MIGRATE-001`
- `TEST-SYNC-001`

11 delivered artifact(s) miss a warning- or info-severity rule (advisory; listed per artifact below).

- `AADL-ANALYSIS-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `AADL-ANALYSIS-002` — 0 link(s), 0 source marker(s); no rule governs its type
- `AADL-COMP-001` — 0 link(s), 0 source marker(s); aadl-component-has-allocation missing (info)
- `AADL-COMP-002` — 0 link(s), 0 source marker(s); aadl-component-has-allocation missing (info)
- `AADL-COMP-003` — 0 link(s), 0 source marker(s); aadl-component-has-allocation missing (info)
- `AADL-COMP-004` — 0 link(s), 0 source marker(s); aadl-component-has-allocation missing (info)
- `AADL-FLOW-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `AADL-FLOW-002` — 0 link(s), 0 source marker(s); no rule governs its type
- `AADL-FLOW-003` — 0 link(s), 0 source marker(s); no rule governs its type
- `AADL-FLOW-004` — 0 link(s), 0 source marker(s); no rule governs its type
- `DD-ARCH-001` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-002` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-003` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-004` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-005` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-006` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-007` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-008` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-009` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-010` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-011` — 0 link(s), 0 source marker(s); decision-justification met
- `DD-ARCH-012` — 0 link(s), 0 source marker(s); decision-justification met
- `REQ-ACCESS-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-ACCESS-002` — 2 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-ACCESS-003` — 2 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-AGENT-REG-001` — 2 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-AGENT-REG-002` — 2 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-API-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-API-002` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-ARTIFACT-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-ARTIFACT-002` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-ARTIFACT-003` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-CAPTURE-001` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-CAPTURE-002` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-CLI-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-DASH-001` — 2 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-DASH-002` — 2 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-DASH-003` — 1 link(s), 0 source marker(s); requirement-coverage missing (warning), requirement-verification met
- `REQ-EDGE-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-EDGE-002` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-EDGE-003` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-MIGRATE-001` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-MIGRATE-002` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-SYNC-001` — 2 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-SYNC-002` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `REQ-SYNC-003` — 1 link(s), 0 source marker(s); requirement-coverage met, requirement-verification met
- `TEST-AADL-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-ACCESS-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-ACCESS-002` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-AGENT-HB-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-AGENT-REG-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-API-AUTH-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-ARTIFACT-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-CA-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-CAPTURE-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-CLI-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-DASH-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-EDGE-003` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-HEALTH-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-MIGRATE-001` — 0 link(s), 0 source marker(s); no rule governs its type
- `TEST-SYNC-001` — 0 link(s), 0 source marker(s); no rule governs its type

### Approval

0 of 61 delivered artifact(s) carry a `reviewed-by` record.

### Not covered by this note

Automotive SPICE 11-03 names these release-note elements. rivet does not yet compute them, so they are declared rather than omitted:

- **application parameters** — not modelled
- **configurations and variants** — the variant subsystem exists but is not wired in here
- **intended area and environment of usage** — not modelled
- **impact to other components linked to the release** — needs the cross-repo externals graph
- **upstream or downstream compatibility** — not modelled
- **copyright and license information** — the cargo-deny licenses gate produces this but it is not read here
- **approval for delivery by responsible roles** — per-artifact reviewers are listed under Approval; a release-level sign-off by a responsible role is not recorded (REQ-333)
- **dependencies to other linked products** — not modelled
