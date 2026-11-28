/**
 * warte github_logins, writer 1 of 2 (warte#242, docs/topics/github-logins.md).
 *
 * Zitadel Actions v1, flow External Authentication (1), trigger Post
 * Authentication (1). After a sign-in through a GitHub or GitHub Enterprise
 * identity provider, store the person's GitHub login as user metadata
 *
 *   key   github_login:<host>     e.g. github_login:github.com
 *   value the login, as raw UTF-8 (appendMetadataRaw, no JSON quotes)
 *
 * The host is bound to the identity provider that ran: the organisation's
 * metadata `github_idp:<idp id>` names the one host that provider may write
 * (set by the deployer, see the docs). The provider's profile URL must be on
 * that host, or nothing is written. So one provider can never write another
 * host's login, whatever its user endpoint answers. Nothing else is stored:
 * never ctx.accessToken, ctx.refreshToken or ctx.idToken.
 *
 * The action name in Zitadel must be exactly the function name below.
 * Create it with allowedToFail = true: a failure here must not block sign-in.
 */
function warteGithubLoginStore(ctx, api) {
  if (ctx.v1.authError !== "none") {
    return;
  }
  var idp = ctx.v1.externalUser && ctx.v1.externalUser.externalIdpId;
  if (typeof idp !== "string" || idp === "") {
    return;
  }
  // the host this provider may write, from the organisation's metadata
  var expected = "";
  var org = ctx.v1.org.getMetadata();
  var entries = (org && org.metadata) || [];
  for (var i = 0; i < entries.length; i++) {
    if (entries[i].key === "github_idp:" + idp) {
      expected = String(entries[i].value).toLowerCase();
    }
  }
  if (expected === "") {
    return; // a provider the deployer has not bound to a host
  }
  var info = ctx.v1.providerInfo || {};
  var login = info.login;
  var htmlUrl = info.html_url;
  if (typeof login !== "string" || typeof htmlUrl !== "string") {
    return; // not a GitHub provider, or GitHub answered without a login
  }
  // GitHub logins: letters, digits and single hyphens, at most 39 characters
  if (!/^[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}$/.test(login)) {
    return;
  }
  var m = /^https:\/\/([A-Za-z0-9.-]+(?::[0-9]+)?)\//.exec(htmlUrl);
  if (!m || m[1].toLowerCase() !== expected) {
    return; // the profile is on another host than this provider is bound to
  }
  api.v1.user.appendMetadataRaw("github_login:" + expected, login);
}
