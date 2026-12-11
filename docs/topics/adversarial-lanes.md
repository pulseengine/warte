# Adversarial review lanes

Every release candidate of a fleet repository gets one cold adversarial
review: a separate agent, with none of the author's context, attacks the
candidate commit and must execute probes or mutants, not only read it
(REQ-LANE-001..007, owner decision 2026-12-09). warte schedules the lanes,
keeps their findings and counts whether they pay for themselves. It never runs
an agent and never holds a model credential: a deployment timer polls warte
and starts the run, as alert triage does. The runner uses opus by default; a
lane on Fable needs the owner's approval case by case. The contract is `warte.lanes.v1`.

## Candidates

A release candidate is an open pull request to the repository's default
branch whose diff changes a version: the package's own `version = "…"` in a
`Cargo.toml` (under `[package]` or `[workspace.package]`), the top-level
`"version":` in a `package.json`, `version = "…"` under `[project]` or
`[tool.poetry]` in a `pyproject.toml`, or `version = "…"` in a `MODULE.bazel`
`module(…)`. The check is conservative: a dependency's version is never a
bump, and neither is a change whose section header the diff does not show, a
newly added file, or a file without a patch.

- warte finds open pull requests with one GitHub GraphQL search per scan for
  each configured account (each account has its own App installation). It
  then makes one `GET /repos/{repo}/pulls/{n}/files?per_page=100` call per new
  head commit, at most `max_file_checks_per_hour` per hour across the fleet,
  and never twice for one head, also when the call failed. The head is
  recorded, and counted against the hourly cap, before the call; if it cannot
  be recorded, the call is not made in that scan. Only the first 100 changed
  files are read.
- Repository names are lowercased once, where they enter warte (the search
  answer, `[lanes]` accounts and `skip`, the admission `repo`, agent
  assignments), and compared exactly after that.
- Pull requests from dependabot, and pull requests whose branch starts with
  `security/`, are never candidates: security fixes ship at once.
- One lane per candidate. A new head on the same pull request moves a lane
  that has not started to that head (or withdraws it when the new head
  changes no version); a started lane finishes on the commit it started on,
  and a pull request whose lane started, ended or was skipped gets no other.
- A repository listed in `[lanes] skip` never gets a lane.

warte reads with its own `[github_app]`: an installation token per account
limited to `contents`, `actions` and `pull_requests` read, minted for one scan
or one check and never handed out.

## Cadence and the waste counter

A repository's *clean streak* is the number of its most recent lanes, in
order, that ended `done` without a finding anyone accepted. A lane that ended
`capped` or `read-only` does not extend the streak, and it does not end it
either.

| clean streak | lanes run on |
|---|---|
| 0 to 2 | every candidate |
| 3 to 5 | every second candidate |
| 6 or more | every fourth candidate |

A candidate that the cadence skips is recorded as `skipped`, so the count of
candidates stays complete. An accepted finding resets the streak to 0: only
lanes that ended after the latest acceptance count.

## Running a lane

The runner holds a warte token with the right `lanes:run`.

1. `GET /api/lanes/pending` lists at most one lane, the oldest queued. It
   returns nothing while another lane is running, and nothing for a repository
   whose admission verdict (`kind=feature`) is not `open`. Without a ground
   station snapshot the verdict counts as open, as admission's own rule has
   it: stale or missing data never gates. The answer carries the repository,
   pull request, head commit, the caps (minutes, tokens) and the
   repository's findings marked fixed since its last lane (`recheck`), for
   the lane to probe again: id, severity, class, fixing commit and test, and
   for a finding that is not confidential its summary and repro too (a
   confidential one never carries its text to the runner). Every poll is the
   runner's heartbeat.
2. `POST /api/lanes/{id}/start` marks it running. A lane still running
   `max_minutes` + 5 minutes after it started is marked `capped` by warte; its
   report is still taken, and it stays `capped`. The wall clock is warte's:
   a report that arrives more than `max_minutes` after the start ends the lane
   `capped`, whatever minutes it reports. The report is stored only if the
   lane is still in the state warte read, so a lane capped meanwhile stays
   `capped`; its findings are stored either way.
3. `POST /api/lanes/{id}/report` ends it, once (a second report is 409). The
   report gives:
   - the model;
   - the tokens and minutes used;
   - the executions: kind (`probe` or `mutant`), target, exit code, result;
   - the findings: severity (`high`, `medium`, `low`), class, summary, repro,
     and `confidential`;
   - optionally, `rechecks`: for each fixed finding the lane ran the
     reproducing test of, whether it was red before the fix and green after.

   A report with no execution ends the lane `read-only`. A report over either
   cap ends it `capped`, and its findings are kept. Otherwise the lane ends
   `done`. Text fields have length limits (model 100, class 60, summary 200,
   repro 4000, target 200, result 500 characters); unknown fields are refused
   (422).

```json
{"model": "…", "tokens": 120000, "minutes": 31,
 "executions": [{"kind": "probe", "target": "parse_header", "exit_code": 101, "result": "panicked"}],
 "findings": [{"severity": "high", "class": "memory", "summary": "…", "repro": "…", "confidential": true}],
 "rechecks": [{"finding_id": 12, "red_then_green": true}]}
```

## Findings

A finding is `open` when reported, and becomes `accepted`, `rejected`,
`fixed` or `closed` from there. Accepting a finding marks it real. Every change
is recorded with who made it.

- The repository's session (an agent token with `lanes:findings` and the
  repository assigned to it by name with `warte agents repos`) and the owner
  may accept a finding. An `--all` grant (every repository of an account,
  read-only) confers no lane rights: it lists no findings and accepts or
  fixes none. A finding of a repository the agent is not assigned answers
  404 "no such finding", the same as an id that does not exist. Only the owner rejects a finding as noise, or closes one.
- Either may mark an accepted finding fixed, with the evidence, and warte
  checks the evidence over the GitHub API before the finding stops blocking:
  1. `commit` is on the default branch;
  2. `red_run` is a run in the finding's repository that concluded `failure`,
     and its head commit changes a test path: the test, without the fix. A
     test path has a directory named `test`, `tests`, `spec`, `specs`,
     `__tests__` or `testdata`, or a file named `*_test.*`, `*.test.*`,
     `test_*.*`, `*_spec.*` or `*.spec.*`; a name that only contains the
     letters (`src/attestation.rs`) is not one;
  3. `green_run` is a run in the same repository that concluded `success` on
     the same head branch, started after `red_run`, at `commit` or at the
     pull request head squashed into it: the fix;
  4. `red_run`'s head commit is an ancestor of `green_run`'s head: one
     `GET /repos/{repo}/compare/{red_head}...{green_head}` whose status is
     `ahead` or `identical`. Otherwise the evidence is refused.

  At most 30 verifications are made per hour across the fleet; every
  attempt counts, refused ones included, before any GitHub call. Past that
  warte answers 429 with the seconds to wait (also in `Retry-After`).

  Evidence that fails a check is refused with the reason, and the finding
  stays accepted.

  `test` names the reproducing test. warte records it, but cannot see from
  the API which test failed, so the next lane runs it before and after the
  fix. If it is not red then green, or the lane reports the finding again
  (the same repository, class and summary), the finding is accepted again,
  blocks again and counts as *reopened after fixed*. A squash merge leaves the
  test out of the merged commit's parent, which is why the red run is on the
  pull request branch.
- Confidential findings are shown only to the signed-in owner and to the
  repository's session through `warte agent findings`. They never appear in
  an issue, pull request, public view or the admission reason; anyone else
  signed in sees that one exists, its severity and state, not its text.

```
warte agent findings list [--format json]
warte agent findings accept <id>
warte agent findings fixed <id> --commit <sha> --test <name> --red-run <run> --green-run <run>
```

The owner decides from the page with `POST /api/lanes/findings/accept`,
`/reject`, `/close` and `/fixed`; `GET /api/lanes` lists the lanes and
findings for anyone signed in.

## Blocking

Each repository's first `shadow_lanes` lanes that end `done` or `capped`
(default 4) block nothing, and neither does a `read-only` lane that ended
before the last of them. After that, while the repository has an
`accepted`, `high` finding that is not fixed or closed,
`GET /api/admission?repo=R&kind=release` answers `hold` with the reason
"open adversarial finding", whatever the finding says and whether or not it is
confidential. If warte cannot read its findings, it answers `hold` with the
same reason: the check fails closed. `R` is the repository's name without the account, as for the
other kinds, so a name held in one account is held in every account. The
other kinds are not affected.

## In My actions

Findings that need someone are chores in the owner's My actions view
(REQ-LANE-006):

- an `open` finding to accept or reject, ranked P2 like any decision;
- an `accepted` finding that holds a release (past the shadow, high), ranked
  P1 with red main, because it blocks a tag.

My actions is open to anyone signed in, so a confidential finding shows its
severity there and no text; its text stays in `GET /api/lanes` for the
owner and with the repository's session. For the owner each chore has its
buttons (Accept and Reject, or Close), which post to
`/api/lanes/findings/{accept,reject,close}` with the session's CSRF token.
Marking a finding fixed needs its evidence, so it stays with the
repository's session (`warte agent findings fixed`) or the owner's
`POST /api/lanes/findings/fixed`. A member sees the chores without buttons.

## In the Costs view

Under the cost report, one row per repository whose lanes ran: lanes run
(ended `done`, `capped` or `read-only`), accepted findings, tokens the lanes
reported, tokens per accepted finding ("no accepted finding yet" while there
is none), the clean streak and the cadence it gives (every, every 2nd or
every 4th candidate), and how often a fixed finding was reopened.

## The 4-week kill criteria

Once 4 weeks have passed since the first lane ended, warte checks after
every scan whether the lanes pay for themselves, with the fleet's numbers
for the last 4 weeks: lanes that ended, and findings accepted or rejected,
in the 4 weeks before the check (REQ-LANE-007). It posts one owner decision (Keep,
Change or Stop the lanes) when either holds:

- accepted findings are fewer than 1 per 10 lanes that ended `done` or
  `capped`;
- rejected findings are more than 70% of the decided ones (accepted +
  rejected).

The decision is a `needs-decision` notice from the agent `warte-lanes`, shown
under Decisions in My actions. It is posted at most once per 4-week window
since the first lane ended (window 1 is weeks 4 to 8, and so on), and it
carries the numbers only, never a finding's text.

## Configuration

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

`[lanes]` needs `[github_app]` with an installation for every account in
`accounts`; warte does not start otherwise. Without `[lanes]` there is no
scan, and the routes answer 404 to a valid lane token. A request with no
valid token gets 401 first, with or without `[lanes]`: authentication runs
before the route.
