/**
 * warte github_logins, the claim (warte#242, docs/topics/github-logins.md).
 *
 * Zitadel Actions v1, flow Complement Token (2), trigger Pre Userinfo
 * creation (4): the ID token, userinfo and introspection, not JWT access
 * tokens, so APIs that receive access tokens do not see the logins. Emits
 *
 *   "github_logins": { "<github host>": "<login>", ... }
 *
 * from the user's metadata keys github_login:<host>, whoever wrote them: the
 * post-authentication action on a GitHub sign-in, or a deployer through the
 * management API for a local account. It reads metadata only, so it works for
 * a password or passkey sign-in with no GitHub involved, and while GitHub is
 * down. The claim is left out when nothing is linked.
 *
 * The action name in Zitadel must be exactly the function name below.
 * Create it with allowedToFail = true: a failure leaves the claim out and
 * sign-in still works.
 */
function warteGithubLogins(ctx, api) {
  var md = ctx.v1.user.getMetadata();
  if (!md || !md.metadata) {
    return;
  }
  var prefix = "github_login:";
  var logins = {};
  var any = false;
  for (var i = 0; i < md.metadata.length; i++) {
    var e = md.metadata[i];
    if (typeof e.key !== "string" || e.key.indexOf(prefix) !== 0) {
      continue;
    }
    var host = e.key.substring(prefix.length).toLowerCase();
    // a login of digits only decodes as a number; a JSON-written one as a string
    var login = e.value === null || e.value === undefined ? "" : String(e.value);
    if (host === "" || login === "") {
      continue;
    }
    logins[host] = login;
    any = true;
  }
  if (any) {
    api.v1.claims.setClaim("github_logins", logins);
  }
}
