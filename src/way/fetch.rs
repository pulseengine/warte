//! Brings each project's records from the head of its default branch on GitHub
//! (DD-WAY-001). warte only reads: with its own App, contents and runs. What an
//! agent sends to warte never comes here.

use super::read::{folders, parse, run_file, yaml_in, Facts, Files};
use super::report::{read, Report, WayConfig, FILE_MAX, REPORT_MAX};
use crate::ghtoken::GithubAppConfig;
use crate::lanes::verify::get;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// A YAML file larger than this is not read.
const YAML_MAX: u64 = 4 * 1024 * 1024;
/// Files of the branch kept here are read again after this long.
const KEEP: Duration = Duration::from_secs(30 * 86_400);

/// Read each `interval_s`; without projects or `[github_app]` it does not run.
pub fn spawn(state: &crate::server::AppState) {
    let (Some(cfg), Some(app)) = (state.config.way.clone(), state.config.github_app.clone()) else {
        return;
    };
    if cfg.projects.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let mut seen = Seen::default();
        loop {
            for e in pass(&cfg, &app, &mut seen).await {
                tracing::warn!(error = %e, "way");
            }
            tokio::time::sleep(Duration::from_secs(cfg.interval_s.max(60))).await;
        }
    });
}

/// What does not change, kept between passes.
#[derive(Default)]
pub struct Seen {
    /// Project, newest release and commit -> whether the commit contains it.
    newest: BTreeMap<(String, String, String), bool>,
    /// Project and commit of a run -> whether the default branch contains it,
    /// and the head it was looked for in: a missing one may still be merged.
    on_main: BTreeMap<(String, String), (bool, String)>,
    /// Project and CI run -> its commit, and whether it succeeded.
    ci: BTreeMap<(String, u64), (String, bool)>,
    /// Projects whose last pass went well: the log names each once.
    good: std::collections::BTreeSet<String>,
}

/// One pass over all projects; what went wrong, by project. A project that
/// could not be read keeps its last report, which the page marks as old.
pub async fn pass(cfg: &WayConfig, app: &GithubAppConfig, seen: &mut Seen) -> Vec<String> {
    let http = crate::tls::http()
        .user_agent(concat!("warte/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap_or_default();
    let perms = ["contents", "actions"].map(|k| (k.to_string(), "read".to_string()));
    let now = crate::hub::now();
    let token = crate::ghtoken::installation_token_with(&http, app, &cfg.org, perms.into(), now);
    let token = match token.await {
        Ok(t) => t,
        Err(e) => {
            // nothing was read of any project; the log has the reason in full
            seen.good.clear();
            for p in &cfg.projects {
                trouble(cfg, p, "GitHub gave warte no access");
            }
            return vec![e];
        }
    };
    let hub = Hub {
        http,
        api: app.api_base.trim_end_matches('/').into(),
        token,
        dir: cfg.dir.clone(),
    };
    let mut errors = vec![];
    for p in &cfg.projects {
        let done = project(&hub, cfg, p, seen).await;
        if done.is_err() {
            seen.good.remove(p);
        } else if seen.good.insert(p.clone()) {
            // enough to compare it with another reading of the same commit
            let (commit, results) =
                last_report(cfg, p).map_or_else(Default::default, |r| (r.commit, r.results.len()));
            tracing::info!(project = %p, commit = %commit, results, open = cfg.open, "way: read");
        }
        if let Err(e) = done {
            trouble(cfg, p, &e);
            errors.push(format!("{p}: {e}"));
        }
    }
    forget_old(&cfg.dir.join("blobs"));
    forget_files(&cfg.dir);
    errors
}

/// The page says beside the last reading why there is no newer one.
fn trouble(cfg: &WayConfig, name: &str, why: &str) {
    if let Some(mut last) = last_report(cfg, name) {
        last.trouble = why.into();
        let _ = keep(cfg, &last);
    }
}

fn last_report(cfg: &WayConfig, name: &str) -> Option<Report> {
    let (good, _) = read(&cfg.dir);
    good.into_iter().find(|r| r.project == name)
}

fn keep(cfg: &WayConfig, r: &Report) -> Result<(), String> {
    let bytes = serde_json::to_vec(r).map_err(|_| "the report did not serialise")?;
    if bytes.len() as u64 > REPORT_MAX {
        return Err("more results than the page takes".into());
    }
    let name = format!("{}.json", r.project);
    put(&cfg.dir.join("reports").join(name), &bytes)
}

/// Remove recorded files that no report names any more, so that a file taken
/// out of its repository is not served from here.
fn forget_files(dir: &Path) {
    let (good, bad) = read(dir);
    if !bad.is_empty() {
        return;
    }
    let files = good.iter().flat_map(|r| &r.files).filter(|f| f.here);
    let named: std::collections::BTreeSet<&str> = files.map(|f| f.sha256.as_str()).collect();
    for f in std::fs::read_dir(dir.join("files"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = f.file_name().to_string_lossy().into_owned();
        let sha = name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit());
        if sha && !named.contains(name.as_str()) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

struct Hub {
    http: reqwest::Client,
    api: String,
    token: String,
    dir: std::path::PathBuf,
}

/// A file of the branch: git's name for its content, and its size.
struct Blob {
    sha: String,
    size: u64,
}

impl Hub {
    async fn json(&self, path: &str) -> Result<Value, String> {
        get(&self.http, &self.api, &self.token, path).await
    }

    /// A file's content, from here when it was read before. git names a file
    /// by its content, so both ways are checked the same.
    async fn blob(&self, repo: &str, b: &Blob) -> Result<Vec<u8>, String> {
        let hex = b.sha.len() == 40 && b.sha.bytes().all(|c| c.is_ascii_hexdigit());
        if !hex {
            return Err("GitHub named a file in a way warte does not know".into());
        }
        let kept = self.dir.join("blobs").join(&b.sha);
        if let Ok(bytes) = std::fs::read(&kept) {
            if git_name(&bytes) == b.sha {
                return Ok(bytes);
            }
        }
        let r = self
            .http
            .get(format!("{}/repos/{repo}/git/blobs/{}", self.api, b.sha))
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github.raw+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|_| "GitHub could not be reached".to_string())?;
        if r.status().as_u16() != 200 {
            return Err(format!(
                "GitHub answered {} for a file",
                r.status().as_u16()
            ));
        }
        let bytes = r.bytes().await.map_err(|_| "a file broke off")?.to_vec();
        if git_name(&bytes) != b.sha {
            return Err("a file came with another content than GitHub named".into());
        }
        put(&kept, &bytes)?;
        Ok(bytes)
    }
}

/// git's name for a file with this content.
fn git_name(bytes: &[u8]) -> String {
    use ring::digest;
    let mut c = digest::Context::new(&digest::SHA1_FOR_LEGACY_USE_ONLY);
    c.update(format!("blob {}\0", bytes.len()).as_bytes());
    c.update(bytes);
    hex::encode(c.finish())
}

/// Write a file whole or not at all.
fn put(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let part = path.with_extension("part");
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&part, bytes))
        .and_then(|()| std::fs::rename(&part, path))
        .map_err(|e| format!("not written: {}", e.kind()))
}

fn forget_old(dir: &Path) {
    let old = |f: &std::fs::DirEntry| {
        let age = f.metadata().and_then(|m| m.modified());
        age.is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > KEEP))
    };
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if old(&f) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

async fn project(hub: &Hub, cfg: &WayConfig, name: &str, seen: &mut Seen) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let repo = format!("{}/{name}", cfg.org);
    let head = hub.json(&format!("/repos/{repo}/commits/HEAD")).await?;
    let commit = head["sha"].as_str().unwrap_or_default().to_string();
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("GitHub named no commit".into());
    }
    let tree = format!("/repos/{repo}/git/trees/{commit}?recursive=1");
    let tree = hub.json(&tree).await?;
    if tree["truncated"].as_bool() != Some(false) {
        return Err("the list of files came incomplete".into());
    }
    let list = tree["tree"].as_array().ok_or("no list of files")?;
    let all: BTreeMap<&str, Blob> = list
        .iter()
        .filter(|f| f["type"] == "blob" && f["mode"] != "120000")
        .filter_map(|f| {
            let sha = f["sha"].as_str()?.to_string();
            let size = f["size"].as_u64()?;
            Some((f["path"].as_str()?, Blob { sha, size }))
        })
        .collect();
    let rivet = all.get("rivet.yaml").ok_or("no rivet.yaml")?;
    let rivet = hub.blob(&repo, rivet).await?;
    let (sources, results) = folders(&rivet)?;
    let rule = super::read::rule(&rivet);
    let mut files = Files::new();
    let mut big: Vec<(String, String)> = vec![];
    for (path, b) in &all {
        let wanted = run_file(path, &results) || sources.iter().any(|s| yaml_in(path, s));
        if wanted && b.size <= YAML_MAX {
            files.insert(path.to_string(), hub.blob(&repo, b).await?);
        } else if wanted {
            big.push((path.to_string(), format!("{path} is too large")));
        }
    }
    // a long parse, away from the threads that answer readers
    let (r, name_) = (repo.clone(), name.to_string());
    let home = cfg.steps_from.clone();
    let big_entries = big.iter().any(|(path, _)| !run_file(path, &results));
    let (mut parsed, cited, runs) = tokio::task::spawn_blocking(move || {
        let p = parse(&r, &files, &results);
        let shown = || p.shown(&name_, &home);
        let cited: Vec<_> = shown().filter_map(|(_, a, _)| a.cited.clone()).collect();
        let runs: Vec<_> = shown()
            .map(|(r, _, _)| (r.record.commit.clone(), r.ci))
            .collect();
        (p, cited, runs)
    })
    .await
    .map_err(|_| "the files could not be read".to_string())?;
    for (_, b) in big {
        parsed.unread(b);
    }
    parsed.unread_entries |= big_entries;

    for s in &sources {
        if !all.keys().any(|p| yaml_in(p, s)) {
            parsed.unread(format!(
                "{s}, named in rivet.yaml, holds no file warte can read"
            ));
            parsed.unread_entries = true;
        }
    }

    let mut facts = Facts::default();
    // many tests may cite one file: each pair is looked at once
    let cited: std::collections::BTreeSet<_> = cited.into_iter().collect();
    for (uri, sha) in cited {
        let Some(b) = all.get(uri.trim_start_matches("./")) else {
            continue;
        };
        if b.size > FILE_MAX {
            continue;
        }
        let known = facts.files.get(&uri);
        if known.is_some_and(|is| !is.eq_ignore_ascii_case(&sha)) {
            continue;
        }
        let bytes = hub.blob(&repo, b).await?;
        let (bytes, is) = tokio::task::spawn_blocking(move || {
            let is = hex::encode(Sha256::digest(&bytes));
            (bytes, is)
        })
        .await
        .map_err(|_| "a file could not be checked")?;
        if is.eq_ignore_ascii_case(&sha) {
            put(&cfg.dir.join("files").join(&is), &bytes)?;
        }
        facts.files.insert(uri, is);
    }
    let newest = match hub.json(&format!("/repos/{repo}/releases/latest")).await {
        Ok(v) => v["tag_name"].as_str().unwrap_or_default().to_string(),
        Err(e) if e == "not found" => String::new(),
        Err(e) => return Err(e),
    };
    facts.newest = newest.clone();
    for (c, ci) in runs {
        let hex = (7..=40).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_hexdigit());
        if hex {
            let key = (name.to_string(), c.clone());
            let known = seen.on_main.get(&key);
            if !known.is_some_and(|(on, at)| *on || *at == commit) {
                let path = format!("/repos/{repo}/compare/{c}...{commit}?per_page=1");
                let on = match hub.json(&path).await {
                    Ok(v) => match v["status"].as_str() {
                        Some("ahead" | "identical") => Some(true),
                        Some("behind" | "diverged") => Some(false),
                        _ => None,
                    },
                    // a commit GitHub does not know in this project
                    Err(e) if e == "not found" || e == "GitHub answered 422" => Some(false),
                    // no answer: the page says "couldn't check"
                    Err(_) => None,
                };
                match on {
                    Some(on) => seen.on_main.insert(key.clone(), (on, commit.clone())),
                    None => seen.on_main.remove(&key),
                };
            }
            if let Some((on, _)) = seen.on_main.get(&key) {
                facts.on_main.insert(c.clone(), *on);
            }
        }
        if hex && plain_tag(&newest) {
            let key = (name.to_string(), newest.clone(), c.clone());
            if !seen.newest.contains_key(&key) {
                let path = format!("/repos/{repo}/compare/{newest}...{c}?per_page=1");
                match hub.json(&path).await {
                    Ok(v) => {
                        let s = v["status"].as_str().unwrap_or_default();
                        seen.newest
                            .insert(key.clone(), matches!(s, "ahead" | "identical"));
                    }
                    // a commit GitHub does not know: "version not compared"
                    Err(e) if e == "not found" || e == "GitHub answered 422" => {}
                    Err(e) => return Err(e),
                }
            }
            if let Some(v) = seen.newest.get(&key) {
                facts.in_newest.insert(c, *v);
            }
        }
        let Some(id) = ci else { continue };
        let key = (name.to_string(), id);
        if !seen.ci.contains_key(&key) && !facts.ci.contains_key(&id) {
            match hub.json(&format!("/repos/{repo}/actions/runs/{id}")).await {
                Ok(v) if v["status"] == "completed" => {
                    let head = v["head_sha"].as_str().unwrap_or_default().to_string();
                    let run = (head, v["conclusion"] == "success");
                    // one of the last days may still run again and end red
                    if settled(&v["updated_at"]) {
                        seen.ci.insert(key.clone(), run.clone());
                    }
                    facts.ci.insert(id, run);
                }
                Ok(_) => {
                    facts.running.insert(id);
                }
                // GitHub forgets runs after a while
                Err(e) if e == "not found" => {}
                Err(e) => return Err(e),
            }
        }
        if let Some(v) = seen.ci.get(&key) {
            facts.ci.insert(id, v.clone());
        }
    }
    let plan = parsed.plan(&cfg.steps_from, &newest, &rule);
    let mut report = parsed.report(name, &cfg.steps_from, &facts, chrono::Utc::now());
    let page = head["html_url"].as_str().unwrap_or_default();
    let base = page.split_once("/commit/").map(|(b, _)| b);
    let base = base.filter(|b| b.starts_with("https://"));
    for e in &mut report.results {
        e.link = match base {
            Some(b) => format!("{b}/blob/{commit}/{}", e.link),
            None => String::new(),
        };
    }
    report.commit = commit;
    report.plan = Some(plan);
    // a result merged days after it ran is new on the day it came
    if let Some(last) = last_report(cfg, name) {
        for e in &mut report.results {
            let same = |x: &&super::report::Entry| {
                (&x.record.run, &x.record.artifact) == (&e.record.run, &e.record.artifact)
            };
            e.came = match last.results.iter().find(same) {
                Some(x) => x.came,
                None => Some(report.sent_at),
            };
        }
    }
    keep(cfg, &report)
}

/// Whether a CI run's last change is some days ago.
fn settled(updated_at: &Value) -> bool {
    let at = updated_at
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
    at.is_some_and(|t| (chrono::Utc::now() - t.to_utc()).num_days() >= 3)
}

/// A tag that can stand in a path as it is.
fn plain_tag(t: &str) -> bool {
    let ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    !t.is_empty() && t.bytes().all(ok) && !t.contains("..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_the_name_git_gives_it() {
        // `printf 'hello\n' | git hash-object --stdin`
        assert_eq!(
            git_name(b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
    }
}
