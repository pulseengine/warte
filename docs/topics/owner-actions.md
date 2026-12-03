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
  --why 'every check passed' --done-when 'pr-merged:example-org/example-repo#12'
```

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
  account = "example-org"   # needs [github_app]; no other key
  ```
- **The owner** marks an item done in My actions
  (`POST /api/owner-actions/done` with `{"id": …}`): a signed-in owner, from
  this origin, with the session's CSRF token, for an open item only.

## The view

`GET /api/owner-actions` (signed-in only) lists the open items with their
posting agent. My actions groups them by machine, `any` last, oldest first.
Each command is shown verbatim and escaped, with a copy button, and is never
run or linked by warte. Every command is marked "runs as you"; one that pipes
into a shell, uses `eval` or chains more than 2 commands is marked red. An
item older than 7 days is marked stale. A stored row that breaks the intake
rules is not shown; it is counted by reason, and its text is never displayed.
