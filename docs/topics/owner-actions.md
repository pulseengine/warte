# Contract: owner-action v1, what only the owner can do

Since warte v1.6.69 (REQ-OWNERACT-001..003, seam notice-warte/owner-actions).
A session that needs the owner to push, merge, rerun, review, change a
setting or confirm something queues it in warte. The owner sees every open
item in the owner's **My actions** view, grouped by machine. warte resolves
an item itself when its condition holds, or the owner marks it done, and the
session reads what became of it.

## Posting

```sh
warte agent action post --action merge --repo example-org/example-repo \
  --machine build-host --command 'gh pr merge 12 --squash' \
  --link https://github.com/example-org/example-repo/pull/12 \
  --why 'every check passed' --done-when 'pr-merged:example-org/example-repo#12' \
  --unblocks 'the release can be tagged; until then the fix waits'
```

`--link` is the item's link. `--url` is warte's base URL (else `WARTE_URL` or
`PULSEENGINE_WARTE_URL`). Before v1.6.83 the link was also spelled `--url`;
since then a post that gives `--url` twice exits 2 with a message naming
`--link` (#286).

Since v1.6.73 (REQ-OWNERACT-005) a post with `--unblocks` is
`owner-action.v2`, which warte ranks fully:

- `--unblocks` is required in v2. It's one line of at most 160 characters:
  what happens when the item is done, and what stays stuck if not.
- `--reversible yes|no` says whether the step can be undone. The default comes
  from the action: rerun, review and push yes; merge, setting and confirm no.
- `--waits-on ID` (repeatable, at most 10) names another open owner action
  this one needs first. An id that isn't open is refused with 422.

A post without these flags is still v1: it's accepted and shown with
"unblocks: not said".

It prints the item's id and `open`, `resolved` (the condition already held)
or `duplicate` (an open item is the same). Exit 0 on an answer, 1 when warte
refuses (the reason on stderr), 2 when warte cannot be reached. Check that the
action is still needed before posting: the pull request is still open, the
run still failed.

`warte agent action list` (text or `--format json`) shows the agent's own
items, open and resolved.

Both authenticate like the other `warte agent` commands: `--url`,
`--ca-cert`, `--token` or `--token-file`, else `WARTE_URL`, `WARTE_CA_CERT`,
`WARTE_TOKEN`, `WARTE_TOKEN_FILE`, else `PULSEENGINE_WARTE_URL`,
`PULSEENGINE_WARTE_CACERT`, `PULSEENGINE_WARTE_TOKEN`,
`PULSEENGINE_WARTE_TOKEN_FILE`. A token from either `WARTE_*` name wins over
both fallbacks. The token needs `owner_actions:write` (since v1.6.77) or
`agents:data`; the route takes the poster from it, never from the body.

## The shape: `owner-action.v1`

`POST /api/agents/{name}/owner-actions` with:

```json
{"schema_version": 1, "action": "merge", "repo": "example-org/example-repo",
 "machine": "build-host", "command": "gh pr merge 12 --squash",
 "url": "https://github.com/example-org/example-repo/pull/12",
 "why": "every check passed", "done_when": "pr-merged:example-org/example-repo#12"}
```

Defined in `crates/warte-check/src/owner_action.rs`. Unknown fields are
refused. warte refuses, and stores nothing, when:

- `action` is not `push`, `merge`, `rerun`, `review`, `setting` or `confirm`;
- `repo` is not `owner/name`;
- `machine` is not 1 to 40 letters, digits, `-` or `_`. Use a lowercase role
  label, or `any`; never a hostname or an address;
- `command` or `why` is not one line of at most 500 characters without
  control characters;
- `url`, when given, is not https on github.com or the GHE host named by
  `[github] api_url`, nor a path on this warte;
- a text contains a character that does not show on the page (since v1.6.85).
  The answer names the field and the character, for example
  `command: U+200B does not show to the owner; remove it`. Most
  text in any language and emoji pass. Not accepted: the flags of England,
  Scotland and Wales, Japanese name variants, the word-break sign used in
  Khmer, Thai and Burmese, direction marks in Hebrew and Arabic, and a few
  Bengali and older Malayalam spellings. In `command` the only space is the
  plain one. A decision is stored either way, and the page shows the code;
- `done_when` is not one of:
  - `pr-merged:<owner/name>#<number>`
  - `run-success:<owner/name>:<run-id>`
  - `branch-at:<owner/name>:<branch>:<40-hex sha>`
  - `manual`

An optional `posted_by` is shown as quoted data next to the posting agent,
never in its place. An action equal to an open one on (action, repo,
done_when), or on (action, repo, command) when done_when is `manual`, returns
the open one. An agent with 20 open items is refused a new one with 429 and
the reason, until one is done; a duplicate still answers.

## Resolution: `owner-action-done.v1`

```json
{"schema_version": 1, "id": "<item id>", "resolved_by": "warte", "at": "2026-12-03T10:00:00Z"}
```

An `agent_data` row on the posting agent; `warte agent action list` shows it.

- **warte** resolves an item when its condition holds: the pull request is
  merged, the run completed with conclusion `success`, the branch's head is
  the sha. It checks at intake and then every 10 minutes, for repositories of
  one account only, with `[github_app]` read tokens (`actions` and
  `pull_requests` read; `contents` read for `branch-at`). The account is
  `[owner_actions] account`, else `[routing] account` (since v1.6.71). Without
  `[github_app]` and one of them it does not check.

  ```toml
  [owner_actions]
  account = "example-org"   # needs [github_app]
  # since v1.6.73 (REQ-OWNERACT-005):
  merge_repos = ["example-org/config"]   # only the owner merges here; each also in [reviews] highlight_repos
  automerge_label = "automerge"          # the default: a PR with it is merged by a gate, not collected
  ```
- **The owner** marks an item done in My actions
  (`POST /api/owner-actions/done` with `{"id": …}`): a signed-in owner, from
  this origin, with the session's CSRF token, for an open item only.
  Since v1.6.82 (REQ-OWNERACT-021) Done asks how it went: `"outcome": "done"`
  or `"failed"` ("Didn't work"), and an optional `"note"` of at most 4000
  characters (newlines and tabs allowed, no other control characters; 422
  otherwise). The resolution then carries them:

  ```json
  {"schema_version": 1, "id": "<item id>", "resolved_by": "owner", "at": "2026-12-15T10:00:00Z",
   "outcome": "failed", "note": "error: stale info"}
  ```

  A plain Done stores neither key, as before. A `warte` older than v1.6.82
  refuses a resolution with these keys, so agents should run the new version.
  The posting agent decides what follows a failed step and posts a new item
  if needed.
- **The posting agent** withdraws its own item when it no longer applies
  (since v1.6.81, REQ-OWNERACT-019):

  ```sh
  warte agent action withdraw oa-1a2b3c --reason "merged it another way"
  ```

  `POST /api/agents/{name}/owner-actions/withdraw` with `{"id", "reason"}`,
  with the same rights as posting. The reason is one line, at most 200
  characters. The item is stored as `"resolved_by": "withdrawn"` with the
  reason:
  - it leaves the owner's page and `GET /api/owner-actions` at once and is
    never notified as ready again;
  - `warte agent action list` shows it as withdrawn, with the reason;
  - Recently closed shows it as "its agent withdrew it: <reason>", without
    Reopen. The agent posts it again if it applies after all.

  Another agent's item is `403` and an unknown id is `404`. An item that is
  already resolved answers `200` with how it was resolved and changes nothing.
  A withdrawn item never counts as done: an item with `after: item:<id>` on it
  stays blocked, waiting on "item:<id>, which its agent withdrew: <reason>".

## The view

Since v1.6.73 (REQ-OWNERACT-005) My actions shows everything on the owner,
ranked.

Since v1.6.81 (REQ-OWNERACT-020) it stays current while open. Every 30 s
while the tab is visible, and on coming back to it, the page checks whether
the list changed. The check compares a revision over the items and their
states, never ages. On a change:
- **idle:** the page updates in place and keeps the tab, the phone filter
  and the scroll position;
- **mid-action** (an Undo counting down, a click in flight, a note being
  typed, text selected or a decision open): only a "New or changed
  items. Show" bar appears, and nothing moves until it is clicked.

Since v1.6.85 (REQ-OWNERACT-027) a Done or Didn't work goes to warte at once,
and warte holds it for 10 s before the agent can read it. The card changes
colour immediately. A reload meanwhile shows the countdown still running, with
Undo. With no page open, warte passes it on by itself. If warte restarts in
those seconds, the item stays open; an open page says so and keeps the note.
If warte can't store the answer, the card says "Not saved" and keeps the note
until the next press, for up to 7 days (REQ-OWNERACT-033).

Since v1.6.89 (REQ-DECIDE-012) decisions and chores are one line each.
Open, or "Go through them one by one", shows a single item in large type with
Previous, Next and Back (or Escape). Later and "Skip for now" go to the next
item and leave this one open. A reload stays on the opened item. A chore's
page says what to do in numbered steps, then the command, Done, and the
remaining facts.

Since v1.6.89 (REQ-DECIDE-013) decisions are arranged by project or by time.
Press the star on a project to keep it near the front and wider; stars follow
your login to every device. Finished decisions open under "done" or in the
timeline, read-only.
Where an agent adds it (REQ-DECIDE-014), a decision shows its steps as a
diagram and a background page you can unfold; the list says how long it is.

- **Decisions** come first: every open needs-decision notice, with its rank,
  the question, and the case against the recommendation. That is the text
  after `Against:` and `Wrong if:` in `recommended_why` (plugin 0.71.7). A
  red "no case against given" mark appears when `Against:` is missing.
- **Chores** follow, grouped by machine. The group holding the most urgent
  item comes first, and `any` is last among equals. Each chore shows its rank
  and one line naming the rule that gave it, why it's needed, what it
  unblocks, and whether it can be undone. A count by rank heads the list.

warte computes the rank; a poster can't raise its own:

| Rank | What qualifies (verified by warte) | Order |
|---|---|---|
| P1 | a red default-branch run warte sees (collected, or a posted `run-success` naming it); a critical security finding; a decision of an always-open kind | oldest first |
| P2 | a step that can't be undone (merge; setting or confirm not marked reversible); every decision | oldest first |
| P3 | an item other open items wait on (`waits_on`, its own id and closed ids not counted) | most waiting first |
| P4 | the rest: mechanical | oldest first |

warte collects these without a post, and closes them when the condition
clears:

- red default-branch workflows (P1, the briefing's rule over 14 days, with or
  without `[routing]`);
- critical security findings from the machines' detectors (P1);
- from the review scan, green pull requests in `merge_repos` without the
  auto-merge label and without changes requested (P2 merge), and pull
  requests whose review is requested from the owner (P4).

Since v1.6.81 (REQ-OWNERACT-018) each posted chore links to the GitHub page
where the owner can do it, for example from a phone. The link opens in a new
tab. A poster's `url` wins; otherwise warte derives it from the item's
`done_when` and `after` conditions, on github.com or the configured GHE host:

| Action | Condition it reads | Page |
|---|---|---|
| merge, label | `pr-merged:<repo>#<n>` | the pull request |
| review | `pr-merged:<repo>#<n>` | the pull request's files |
| rerun | `run-success:<repo>:<run>` | the run (its re-run button) |
| tag-go | `tag:<repo>:<tag>`, and a 40-hex sha in `workflow-green` or `branch-at` | a new release with the tag and target filled in |
| setting | `rule:<repo>:...` | the repository's rulesets |

A push has no web equivalent. A push, and any item no page is known for, is
marked "computer needed". When one is, Chores offers "Only what I can do on
GitHub from the phone", which hides them.

A posted item and a collected one for the same pull request or run are shown
once: the posted item, with the better rank. `GET /api/owner-actions` also
returns the ranked `chores`.

`GET /api/owner-actions` (the owner only) lists the open items with their
posting agent. My actions groups them by machine, `any` last, oldest first.
Each command is shown verbatim and escaped, with a copy button, and is never
run or linked by warte. Every command is marked "runs as you"; one that pipes
into a shell, uses `eval` or chains more than 2 commands is marked red. An
item older than 7 days is marked stale. A stored row that breaks the intake
rules is not shown; it is counted by reason, and its text is never displayed.

## owner-action.v3: actions that wait for each other

Since v1.6.77 (REQ-OWNERACT-006..009) a session can queue a whole chain ahead.
An item waits until its conditions hold, and the owner sees it only then.

```sh
warte agent action post --action tag-go --repo example-org/example-repo \
  --machine any --command 'git tag v1.2.0 && git push origin v1.2.0' \
  --why 'the release PR is merged and main is green' --done-when 'tag:example-org/example-repo:v1.2.0' \
  --unblocks 'the release builds; until then users wait for the fix' \
  --after 'pr-merged:example-org/example-repo#41' \
  --after 'workflow-green:example-org/example-repo:ci.yml:main'
```

A post is `owner-action.v3` (`"schema_version": 3`) when it uses any of:

- `after` (`--after COND`, repeatable): at most 10 conditions. All must hold
  before the item is **ready**.
- `expect_sha` (`--expect-sha`): push items only. It's the branch head (40
  hex) the push was prepared against, and it needs a done_when
  `branch-at:<repo>:<branch>:<sha>` on the item's own repository.
- the actions `label` (reversible by default) and `tag-go` (not reversible
  by default), besides push, merge, rerun, review, setting and confirm.

v3 also needs `--unblocks`, as v2 does. v1 and v2 posts are unchanged, and
they're refused if they carry any v3 field. Unknown fields are still refused.
Every value is data: warte never runs it.

### Conditions v1

Each condition is used in `after` and, in v3, in `done_when`. `repo` is
`owner/name`.

| Condition | Holds when | Read with |
|---|---|---|
| `pr-merged:<repo>#<n>` | the pull request is merged | pull_requests read |
| `run-success:<repo>:<run-id>` | the run completed with conclusion success | actions read |
| `branch-at:<repo>:<branch>:<sha40>` | the branch's head is the sha | contents read |
| `workflow-green:<repo>:<file>:<sha40 or branch>` | the latest run of that workflow file (`.yml` or `.yaml`) on that head sha or branch completed with conclusion success | actions read |
| `tag:<repo>:<tag>` | the tag ref exists | contents read |
| `rule:<repo>:<branch>:merge_queue` | an active ruleset on the branch requires a merge queue | metadata read |
| `rule:<repo>:<branch>:context=<name>` | an active ruleset on the branch requires that status check | metadata read |
| `item:<id>` | that owner action is resolved (an id that names no owner action is refused with 422) | nothing |
| `manual` | `done_when` only: the owner marks it done | nothing |

The `rule:` conditions read `GET /repos/{repo}/rules/branches/{branch}`, the
branch's active rulesets. Classic branch protection is not read. A status
check that classic protection requires can't be a condition, so keep such an
item `manual`.

Conditions are read with the same account scope and the same read-only
`[github_app]` tokens as resolution. A condition on another account's
repository, or one warte can't read, is unknown.

### States

Each open item is in one state:

- **ready**: every `after` condition holds. Items without `after` are always
  ready, including v1 and v2 items.
- **blocked**: some `after` condition doesn't hold or is unknown. warte keeps
  the first such condition as `waiting_on`.
- **stale**: a push item is stale in two cases:
  - a newer push item from any agent, for the same repository and branch,
    carries a different `expect_sha`. The newer item may be open or already
    done;
  - the branch on GitHub is neither at `expect_sha` nor descended from it.
    warte asks this with one compare call: `identical` or `ahead` means the
    item isn't stale.

warte computes the states at intake (reading only the new item's conditions)
and in the 10-minute pass. The owner's Done recomputes them at once, without
reading GitHub. Each distinct condition is read once per pass however many
items share it. At most 120 condition reads are made an hour, and at most 40
of them for the items of one agent, so one session cannot use up the hour
for all; beyond that, the last stored answer stands, and a condition with no stored answer is
unknown. A pass makes all its reads first and then decides every item, so an
item never stays ready on an answer that a later read in the same pass
replaced (since v1.6.78). Migration 023 stores the states (`owner_action_state`), the answer
for each condition (`owner_action_conditions`) and the notices sent
(`owner_action_notices`).

Without `[github_app]` and an account, nothing is read on GitHub. Conditions
on GitHub then stay unknown, while `item:` conditions and supersede still
work.

An agent may hold 100 open items for a v3 post and 20 for a v1 or v2 post.
Stale items don't count. A stale item is also never the item a new post
duplicates. A v3 push with another `expect_sha` is a new item, not a
duplicate, even when its done_when is the same.

### What the owner sees

- My actions ranks only **ready** items, as before.
- Below them a folded "N blocked" lists one line per blocked item: what it is
  and the condition it waits on. It shows no command and no button.
- Under every tab "N outdated steps not listed" counts the stale items and, on
  a click, names each with why it is outdated, without its command.
  `GET /api/owner-actions` leaves them out.
- `GET /api/owner-actions` gives `state` and `waiting_on` for each item.

The posting agent sees its stale items, with their reason, in
`warte agent action list` and its list route. The boolean `stale` on an item
is unchanged: it still means older than 7 days.

### The batched notice

After a pass warte may send one ntfy message: "N owner actions ready". It
carries the number only: no command, repository or title. The rules:

- At most one message per decision window of the owner's attention schedule
  (`warte docs api-reference`, Attention schedule), and only when items became
  ready since the last notice.
- Outside a window it sends nothing. The exception is an item of an
  always-open kind that became ready: the item's action, or `red-main` for a
  rerun of a red default-branch run, decided by `[glance] always_open` as for
  decisions.
- Each window is recorded before the message is sent, so it's never sent
  twice.
- Windows follow the schedule's `windows`, `days` and `timezone`. An `off`
  period has no window.

The schedule is the one of `[owner_actions] owner` (a login subject), else
the only stored schedule. Without `[notify]` or a schedule nothing is sent.

```toml
[owner_actions]
account = "example-org"
owner = "owner-login-subject"   # whose attention schedule times the notice
```

## Picked up (since v1.6.82, REQ-OWNERACT-024)

warte records when the posting agent has read the outcome of its item: the
answer to its decision (`GET /api/agents/{id}/data` of its `answer.v1` rows) or
the resolution of its owner action (`warte agent action list`, or a GET of its
`owner-action-done.v1` rows), read with that agent's own token. It stores one
`picked-up.v1` row per item on the agent; `POST /api/agents/{id}/data` refuses
that kind. A read by another agent, `agents:any` included, or by a browser
session marks nothing.

Answered (Decisions) and Recently closed show "picked up <time>" or "not
picked up yet · agent last seen <age>"; the mark turns amber 24 h after the
answer. Withdrawn items and decisions recorded from chat have no mark. warte
only knows the read; whether the agent acted on it is not shown.

## Push commands (since v1.6.82, REQ-OWNERACT-023)

A push item whose `done_when` is `branch-at:<repo>:<branch>:<sha>` must have a
command containing `<sha>:refs/heads/<branch>`; otherwise the post gets 422
naming that refspec. Build the refspec in bash or quote it: in zsh,
`$sha:refs/…` loses `:r` to a history modifier. Items queued before are not
re-checked. A command with an empty lease (`--force-with-lease=<ref>:`, which
means "the branch must not exist") is shown with the red mark "expects the
branch to be absent".
