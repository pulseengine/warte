# Workflow changes approved in warte

No token warte hands to an agent can write workflow files. A change to
`.github/workflows` reaches GitHub only as the exact commit the owner approved
in warte, pushed by a separate helper, and merged by warte only after the
owner's GitHub review and every required check passed on that commit
(REQ-WFPUSH-001..005).

## The path

1. **The agent submits.** It commits the change on the default branch's
   current head, signed with its ssh key, bundles it and submits it:

   ```
   git bundle create change.bundle <base>..HEAD
   warte agent workflow-change submit --repo owner/name --base <base> --bundle change.bundle
   ```

   warte refuses unless:
   - the repository is public and assigned to the agent;
   - `<base>` is the default branch's head;
   - the bundle is exactly one commit on it, signed by a key in
     `allowed_signers`, and changes at least one workflow file;
   - the change is within the line limit;
   - no other change is open for the repository, and the fleet has fewer
     than `max_open` open.

   warte reads the bundle in its own scratch repository, with no hooks and no
   user or system git config.
2. **warte computes what it changes.** From the old and new files, red flags first:
   - privileged triggers added (`pull_request_target`, `workflow_run`);
   - triggers removed, or path, branch or type filters changed;
   - write permissions granted, or a permissions block dropped;
   - self-hosted runners;
   - actions not pinned to a commit SHA;
   - secrets newly read;
   - event data expanded into the file;
   - downloaded scripts run;
   - jobs whose condition, name or `continue-on-error` changed, or that were
     removed. Each of these can turn a required check green without the work
     passing.

   Files outside `.github` are flagged because a required job may run them.
   Nothing the agent wrote about its change is shown.
3. **The owner approves or refuses** at `/workflow-changes`. My actions lists
   it at P2. Approving takes a WebAuthn touch on a credential in
   `[workflow_push]`, over a single-use challenge bound to the commit and the
   bundle's digest. Use the phone passkey or a security key, never the
   built-in authenticator of a machine that runs agent sessions: a session
   that drives the browser can raise that prompt. warte never adds a
   credential itself. `/workflow-changes/enrol` only shows the lines for the
   operator to add.
4. **The helper pushes.** `warte push-helper` runs under its own user with a
   token holding only `push:claim`. It:
   - claims the approved change, once, and gets a token of the second App for
     that one repository (contents, workflows and pull requests write);
   - fetches the base from GitHub into its own scratch directory and checks
     the bundle's digest, its head, its parent and its signature;
   - pushes exactly that commit to a new `agent-wf/<id>` branch, never forced;
   - revokes the token and reports, with its log entries chained to the hash
     warte gave it.

   warte revokes its own copy of the token at the report, and 10 minutes
   after minting at the latest. An approval older than 24 hours is no longer
   claimed.

   While warte can't read its database it hands out no token and answers 503.
   The helper asks for the bundle and sends its report up to six times, ten
   seconds apart. If the bundle stays unread it pushes nothing and refuses
   nothing: the change stays approved, but as its one claim is used it goes
   back to its agent when the approval is 24 hours old. warte stores a
   report's log and the change's state together, and takes the same report
   twice.
5. **warte merges.** It opens the pull request and merges it, or adds it to
   the merge queue, pinned to the approved commit, only when:
   - the head is still that commit, the base is still the approved branch,
     nothing conflicts, and GitHub does not call the branch behind (it does so
     only where the base requires up-to-date branches);
   - the default branch requires checks, and every required check reported
     from its expected App and concluded success (a skipped job is not a
     pass). warte counts the checks that rulesets and classic branch
     protection require together. If it cannot read one of them it merges
     nothing, sends nothing back and tries again. It reads with a token of
     the `[github_app]` App that carries `metadata` read only. Without that
     App, with an App on another GitHub server, or when GitHub gives or
     accepts no token, it reads without one, and GitHub then allows only 60
     reads an hour per address. A commit status does not say which App sent
     it, so a required check that is pinned to an App and reported as a
     status waits;
   - nothing failed and nothing is still running;
   - the owner's newest GitHub review approves that commit.

   While a check or the review is missing or still running, the change waits.
   A pull request that GitHub shows as merged, with the approved commit into
   the approved branch, counts as merged whoever merged it. warte cannot judge
   a workflow that a ruleset requires (rule `workflows`), so such a change
   waits until you merge it yourself.
   A closed pull request, a moved head, a branch behind its base, a failed
   check, a skipped required check, a default branch without required checks
   or requested changes send it back to the agent with the reason, and the
   agent resubmits.

## Taking over an existing pull request

A pull request that already changes workflow files, for example one another
tool opened, goes the same way:

1. Rebase its change onto the default branch's current head, as one commit
   signed with your own key. Check the content first: you submit it as yours.
2. Submit it with `warte agent workflow-change submit`.
3. After the owner's approval and green checks, warte merges the pull request
   of the new `agent-wf/<id>` branch.
4. Close the original pull request with a link to the merged one.

The helper never updates the original branch. It only creates `agent-wf/<id>`
branches and never forces a push, because its App may bypass rules on
`agent-wf/*` alone.

## Alarms

These are critical security findings, which reach the owner at any hour:
- the App changed a repository in a way no approval accounts for;
- a claimed change was not pushed within 20 minutes;
- a token revocation that cannot be confirmed;
- the base branch of a change warte merged is not confirmed after the merge;
- the App merged a change without warte asking for it;
- a helper log does not extend warte's anchor;
- a stored bundle changed after approval.

## Configuration

```toml
[workflow_push]
app_id = 123456                       # the second App, never the [github_app] broker App
app_slug = "example-push"
key_path = "/etc/warte/push-app.pem"  # not the broker's key; readable by warte only
owner_login = "example-user"          # whose GitHub review the merge waits for
helper_agent = "push-helper"          # the only agent that may claim
rp_id = "warte.example"
origin = "https://warte.example"
allowed_signers = "/etc/warte/agent-signers"
# max_open = 20, max_workflow_lines = 200, max_bundle_bytes = 2097152

[[workflow_push.installation]]
account = "example-org"
installation_id = 7

[[workflow_push.approver]]
id = "<credential id from the enrol page>"
public_key = "<COSE key from the enrol page>"
label = "phone passkey"
```

The second App needs contents, workflows and pull requests write. It is a
separate App because GitHub grants bypass and permissions per App: a separate
App keeps push authority apart from the broker App that mints agents' tokens.
It must be a bypass actor only on `agent-wf/*` branches, never on the default
branch, so GitHub's own rules still gate the merge. Private repositories are
refused.

The section starts without an approver, so the first credential can be
enrolled: open `/workflow-changes/enrol` on the phone or security key, add
the printed lines and restart. Until one is listed every approval is refused.
Changing `rp_id` or `origin` means enrolling again under the new name: a
credential is bound to the relying party it was created for.

Mint the helper's warte token with exactly `push:claim` and nothing else
(`warte token mint push-helper --only --right push:claim --valid-hours 2160`
for 90 days), and run the helper under its own user. It reads the warte URL,
CA and token from `--url`, `--ca-cert` and `--token-file`, or from
`WARTE_URL`, `WARTE_CA_CERT` and `WARTE_TOKEN_FILE`, or from the
`PULSEENGINE_WARTE_*` names agent sessions carry:

```
warte push-helper --allowed-signers /path/agent-signers \
  --scratch /path/scratch --log /path/push.log --url https://warte.example
```
