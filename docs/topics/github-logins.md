# GitHub logins in the sign-in token

warte signs people in through an OIDC provider (see [deployment](deployment.md),
"Login"). For the per-person queue (#240) the provider also tells warte which
GitHub login a person has on each GitHub host. This page is the contract
(REQ-AUTH-004), and a reference implementation for Zitadel that a deployer pins
and fills in.

## The claim

```json
"github_logins": { "github.com": "example-user", "ghe.example.test": "example-user" }
```

- **Name:** `github_logins`, in the ID token and the userinfo answer. It is not put into access tokens, so APIs that receive an access token do not see a person's GitHub logins.
- **Shape:** an object with one key per GitHub host the person is linked
  on. The key is the host as warte names a source: `github.com` for
  `https://api.github.com`, `<tenant>.ghe.com` for GitHub Enterprise Cloud, the
  server's host for GitHub Enterprise Server. The value is the login on that
  host.
- **Absent** when nothing is linked. warte then shows the person no queue of
  their own, and the rest of warte works as before.
- **Never** a GitHub access token. warte holds no person's GitHub token; it
  searches by login with the GitHub App's installation token.

## Where the logins come from: user metadata

The provider keeps one metadata entry per host, and the claim is built from
these entries alone:

| Key | Value |
|---|---|
| `github_login:<host>`, e.g. `github_login:github.com` | the login as raw UTF-8, without JSON quotes |
| `github_idp:<idp id>`, on the **organisation** | the host that identity provider may write, e.g. `github.com`; set by the deployer, one per GitHub provider |

Two writers agree on these keys:

1. **On a GitHub sign-in:** the post-authentication action stores the login
   the GitHub identity provider returned, under the one host that provider is
   bound to (below). It writes nothing when the profile URL is on another host.
   So a provider can never write another host's login, whatever its user
   endpoint answers.
2. **By the deployer:** a local account (password or passkey) is mapped to a
   GitHub login through the management API, with no GitHub sign-in:

   ```
   POST /management/v1/users/{userId}/metadata/github_login:github.com
   {"value": "<base64 of the login>"}
   ```

Because the claim reads metadata only, sign-in and roles keep working when
GitHub is down. Only the per-person queue degrades: it shows its last list
with a stale note, or an empty-queue note, never an error page.

## Linking: manual only

- GitHub is attached to an **existing** local user. Linking is allowed;
  creating a user from a GitHub sign-in is off.
- No automatic linking by username or email. A matching e-mail address on
  GitHub is not proof that it is the same person, so automatic linking could
  hand one person's warte roles to another.
- A person links once, from the provider's login page, after signing in with
  their local account. A deployer may instead set the metadata directly (writer
  2 above).

## Zitadel reference (Actions v1)

Two scripts, in `deploy/zitadel/`, released with warte at each tag. Pin them by
the tag and these SHA-256 sums:

| File | SHA-256 | Flow, trigger |
|---|---|---|
| `warteGithubLoginStore.js` | `ed87c7c4af95a1cf6e4f9ef455df8440a6005a5c6d42b76ff47047184d5a9c76` | External Authentication (1), Post Authentication (1) |
| `warteGithubLogins.js` | `89b516b9ecf759597e2666c09790f7a3c9b325f9acef6f1cd3712bdc786fd1a2` | Complement Token (2), Pre Userinfo creation (4) only |

The action's name must equal its function name, which is the file name without
`.js`. Create both with `allowedToFail: true`, so that a failing script leaves
the claim out instead of blocking sign-in. Checked against Zitadel v4.20.2.

### Provisioning, step by step

All calls are management API v1 calls in the organisation that owns the warte
project, made with a service user's token. Fill in what is in angle brackets.

1. **GitHub identity provider** (github.com; the OAuth app's callback is
   `https://<zitadel>/ui/login/login/externalidp/callback`):

   ```
   POST /management/v1/idps/github
   {"name": "GitHub", "clientId": "<id>", "clientSecret": "<secret>",
    "scopes": ["read:user"],
    "providerOptions": {"isLinkingAllowed": true, "isCreationAllowed": false,
                        "isAutoCreation": false, "isAutoUpdate": false,
                        "autoLinking": "AUTO_LINKING_OPTION_UNSPECIFIED"}}
   ```

   GitHub Enterprise Server is the same with its own endpoints:

   ```
   POST /management/v1/idps/github_es
   {"name": "GitHub Enterprise", "clientId": "<id>", "clientSecret": "<secret>",
    "authorizationEndpoint": "https://<ghes>/login/oauth/authorize",
    "tokenEndpoint": "https://<ghes>/login/oauth/access_token",
    "userEndpoint": "https://<ghes>/api/v3/user",
    "scopes": ["read:user"], "providerOptions": { ... as above ... }}
   ```

2. **Bind each provider to its host** on the organisation, with the provider id from step 1:
   `POST /management/v1/metadata/github_idp:<idp id> {"value": "<base64 of the host>"}`,
   e.g. the host `github.com` for the GitHub provider and `<ghes>` for GitHub
   Enterprise Server. A provider without this entry writes no login.
3. **Offer it on the login page:**
   `POST /management/v1/policies/login/idps {"idpId": "<idp id>", "ownerType": "IDP_OWNER_TYPE_ORG"}`,
   with external identity providers allowed in the organisation's login
   policy.
4. **The warte project:** the roles `viewer`, `member` and `owner`, and role
   assertion on, so the roles are in the token:
   `PUT /management/v1/projects/<project id> {"name": "warte", "projectRoleAssertion": true, "projectRoleCheck": true}`.
5. **The actions:**
   `POST /management/v1/actions {"name": "warteGithubLoginStore", "script": "<file content>", "timeout": "10s", "allowedToFail": true}`,
   and the same for `warteGithubLogins`.
6. **The triggers:**
   - `POST /management/v1/flows/1/trigger/1 {"actionIds": ["<warteGithubLoginStore id>"]}`
   - `POST /management/v1/flows/2/trigger/4 {"actionIds": ["<warteGithubLogins id>"]}`

   Setting a trigger replaces its action list, so include any actions already
   on it.
7. **Local accounts without GitHub sign-in:** set `github_login:<host>` per
   person (writer 2 above).

### Checking it

Sign in, then read the ID token's claims or `GET https://<zitadel>/oidc/v1/userinfo`
with the access token: `github_logins` lists each linked host. When a person
signs in with a password and has metadata set by the deployer, the claim is
the same.
