//! `warte admit` (REQ-QUEUE-005, warte#70): the admission check as a command
//! with exit codes, so `warte admit --repo R --kind K && gh pr create ...`
//! cannot open a pull request against a `batch` or `hold` verdict.

/// `open`: go ahead.
pub const EXIT_OPEN: i32 = 0;
/// `batch`: fold the change into a pull request already open, or wait.
pub const EXIT_BATCH: i32 = 10;
/// `hold`: wait `recheck_s` and ask again.
pub const EXIT_HOLD: i32 = 11;
/// Anything else: warte unreachable, a refused request, an unknown verdict.
pub const EXIT_ERROR: i32 = 1;

/// The exit code for an admission answer's body.
pub fn exit_code(body: &str) -> i32 {
    let v: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return EXIT_ERROR,
    };
    match v["verdict"].as_str() {
        Some("open") => EXIT_OPEN,
        Some("batch") => EXIT_BATCH,
        Some("hold") => EXIT_HOLD,
        _ => EXIT_ERROR,
    }
}

/// Ask `GET <base>/api/admission`, print the JSON answer and return the exit
/// code. Errors print to stderr and return [`EXIT_ERROR`].
pub async fn run(
    base: &str,
    repo: &str,
    kind: &str,
    ca_cert: Option<&std::path::Path>,
    trace: Option<(bool, &str)>,
    bearer: Option<&str>,
) -> i32 {
    let mut http = crate::tls::http().timeout(std::time::Duration::from_secs(30));
    if let Some(p) = ca_cert {
        let certs = std::fs::read(p)
            .ok()
            .and_then(|pem| reqwest::Certificate::from_pem_bundle(&pem).ok())
            .unwrap_or_default();
        if certs.is_empty() {
            eprintln!("warte admit: --ca-cert {}: no PEM certificate", p.display());
            return EXIT_ERROR;
        }
        for c in certs {
            http = http.add_root_certificate(c);
        }
    }
    let Ok(http) = http.build() else {
        return EXIT_ERROR;
    };
    let mut req = http
        .get(format!("{}/api/admission", base.trim_end_matches('/')))
        .query(&[("repo", repo), ("kind", kind)])
        .query(&trace_query(trace));
    if let Some(t) = bearer {
        req = req.bearer_auth(t);
    }
    let r = req.send().await;
    let r = match r {
        Ok(r) => r,
        Err(e) => {
            eprintln!("warte admit: {e}");
            return EXIT_ERROR;
        }
    };
    let status = r.status();
    let body = r.text().await.unwrap_or_default();
    if !status.is_success() {
        eprintln!("warte admit: {status}: {}", body.trim());
        return EXIT_ERROR;
    }
    println!("{}", body.trim());
    let v = serde_json::from_str(&body).unwrap_or_default();
    if let Some(why) = crate::auth::not_accepted(bearer.is_some(), &v) {
        eprintln!("warte admit: {why}");
    }
    exit_code(&body)
}

/// The query a `--trace` check adds (REQ-QUEUE-006): `trace=ok|missing` and
/// the branch name, which warte needs to list flagged-then-fixed branches. A
/// branch name outside git's safe subset is left out.
pub fn trace_query(trace: Option<(bool, &str)>) -> Vec<(&'static str, String)> {
    let Some((missing, branch)) = trace else {
        return Vec::new();
    };
    let mut q = vec![("trace", if missing { "missing" } else { "ok" }.to_string())];
    if super::trace::valid_branch(branch) {
        q.push(("branch", branch.to_string()));
    }
    q
}
