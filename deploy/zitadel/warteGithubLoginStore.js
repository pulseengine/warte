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
 * The host is taken from the provider's html_url, so one script serves
 * github.com, GitHub Enterprise Cloud and Server. Nothing else is stored:
 * never ctx.accessToken, ctx.refreshToken or ctx.idToken.
 *
 * The action name in Zitadel must be exactly the function name below.
 * Create it with allowedToFail = true: a failure here must not block sign-in.
 */
function warteGithubLoginStore(ctx, api) {
  if (ctx.v1.authError !== "none") {
    return;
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
  if (!m) {
    return;
  }
  var host = m[1].toLowerCase();
  api.v1.user.appendMetadataRaw("github_login:" + host, login);
}
