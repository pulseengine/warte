# Contract: owner-action v1, what only the owner can do

Since warte v1.6.69 (REQ-OWNERACT-001..003, seam notice-warte/owner-actions).
A session that needs the owner to push, merge, rerun, review, change a
setting or confirm something queues it in warte. The owner sees every open
item in the signed-in **My actions** view, grouped by machine. warte resolves
an item itself when its condition holds, or the owner marks it done, and the
session reads what became of it.

## Posting

```sh
warte agent action post --action merge --repo example-org/example-repo \
  --machine build-host --command 'gh pr merge 12 --squash' \
  --url https://github.com/example-org/example-repo/pull/12 \
  --why 'every check passed' --done-when 'pr-merged:example-org/example-repo#12' \
  --unblocks 'the release can be tagged; until then the fix waits'
```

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
both fallbacks. The token needs `agents:data`; the route takes the poster from
it, never from the body.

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

## The view

Since v1.6.73 (REQ-OWNERACT-005) My actions shows everything on the owner,
ranked:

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

A posted item and a collected one for the same pull request or run are shown
once: the posted item, with the better rank. `GET /api/owner-actions` also
returns the ranked `chores`.

`GET /api/owner-actions` (signed-in only) lists the open items with their
posting agent. My actions groups them by machine, `any` last, oldest first.
Each command is shown verbatim and escaped, with a copy button, and is never
run or linked by warte. Every command is marked "runs as you"; one that pipes
into a shell, uses `eval` or chains more than 2 commands is marked red. An
item older than 7 days is marked stale. A stored row that breaks the intake
rules is not shown; it is counted by reason, and its text is never displayed.
