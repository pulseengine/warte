//! The trust delta of a workflow change: what the change does to what CI may
//! run, with which rights and on which machines, computed by warte from the
//! old and new file contents. Nothing the submitting agent wrote about its
//! change is used.

use serde_yaml::Value;
use std::collections::{BTreeMap, BTreeSet};

/// How much a flag matters to the approver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Changes who or what can run with secrets, write rights or own runners,
    /// or whether a required check can still fail.
    Red,
    /// Changes what runs; read it.
    Amber,
    /// Worth knowing.
    Info,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Level::Red => "red",
            Level::Amber => "amber",
            Level::Info => "info",
        }
    }
}

/// One finding about the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flag {
    pub level: Level,
    pub file: String,
    pub what: String,
}

/// One changed file: its path, the content before (None when added) and after
/// (None when removed).
pub struct Change<'a> {
    pub path: &'a str,
    pub old: Option<&'a str>,
    pub new: Option<&'a str>,
}

/// Triggers that run with the base repository's rights on input others control.
const PRIVILEGED_TRIGGERS: &[&str] = &["pull_request_target", "workflow_run"];

pub fn is_workflow(path: &str) -> bool {
    path.starts_with(".github/workflows/") && (path.ends_with(".yml") || path.ends_with(".yaml"))
}

/// The flags for a change, red first, then by file and text.
pub fn delta(changes: &[Change<'_>]) -> Vec<Flag> {
    let mut out = Vec::new();
    for c in changes {
        if c.old.is_none() && c.new.is_none() {
            out.push(flag(
                Level::Red,
                c.path,
                "cannot be read, so warte checked nothing in it",
            ));
        } else if is_workflow(c.path) {
            workflow(c, &mut out);
        } else if c.path.starts_with(".github/") {
            out.push(flag(
                Level::Amber,
                c.path,
                "changes a file under .github that is not a workflow",
            ));
        } else {
            out.push(flag(
                Level::Amber,
                c.path,
                "changes a file outside .github; a required job may run it",
            ));
        }
    }
    out.sort_by(|a, b| (a.level, &a.file, &a.what).cmp(&(b.level, &b.file, &b.what)));
    out.dedup();
    out
}

fn flag(level: Level, file: &str, what: impl Into<String>) -> Flag {
    Flag {
        level,
        file: file.to_string(),
        what: what.into(),
    }
}

fn parse(text: Option<&str>) -> Result<Option<Value>, String> {
    match text {
        None => Ok(None),
        Some(t) => serde_yaml::from_str::<Value>(t)
            .map(Some)
            .map_err(|_| "does not parse as YAML".to_string()),
    }
}

fn workflow(c: &Change<'_>, out: &mut Vec<Flag>) {
    let f = c.path;
    let (old, new) = match (parse(c.old), parse(c.new)) {
        (Ok(o), Ok(n)) => (o, n),
        (_, Err(e)) => {
            out.push(flag(Level::Red, f, format!("the new file {e}")));
            return;
        }
        (Err(_), Ok(n)) => (None, n),
    };
    match (&old, &new) {
        (None, Some(_)) => out.push(flag(Level::Amber, f, "adds a workflow")),
        (Some(_), None) => {
            out.push(flag(
                Level::Red,
                f,
                "removes a workflow; a required check it reported will no longer run",
            ));
            return;
        }
        _ => {}
    }
    let Some(new) = new else { return };
    let empty = Value::Null;
    let old = old.unwrap_or(empty);

    triggers(f, &old, &new, out);
    permissions(f, &old, &new, out);
    jobs(f, &old, &new, out);
    text_flags(f, c.old.unwrap_or(""), c.new.unwrap_or(""), out);
}

fn get<'v>(v: &'v Value, key: &str) -> Option<&'v Value> {
    v.as_mapping()?.get(Value::String(key.to_string()))
}

fn on(v: &Value) -> Option<&Value> {
    // YAML 1.1 readers turn a bare `on` into true; serde_yaml keeps the string.
    get(v, "on").or_else(|| v.as_mapping()?.get(Value::Bool(true)))
}

/// Trigger name to its configuration (Null when given as a bare name).
fn trigger_map(v: &Value) -> BTreeMap<String, Value> {
    let mut m = BTreeMap::new();
    match on(v) {
        Some(Value::String(s)) => {
            m.insert(s.clone(), Value::Null);
        }
        Some(Value::Sequence(seq)) => {
            for s in seq.iter().filter_map(Value::as_str) {
                m.insert(s.to_string(), Value::Null);
            }
        }
        Some(Value::Mapping(map)) => {
            for (k, val) in map {
                if let Some(k) = k.as_str() {
                    m.insert(k.to_string(), val.clone());
                }
            }
        }
        _ => {}
    }
    m
}

fn triggers(f: &str, old: &Value, new: &Value, out: &mut Vec<Flag>) {
    let (o, n) = (trigger_map(old), trigger_map(new));
    for (t, cfg) in &n {
        let privileged = PRIVILEGED_TRIGGERS.contains(&t.as_str());
        match o.get(t) {
            None if privileged => out.push(flag(
                Level::Red,
                f,
                format!("adds the {t} trigger, which runs with the base repository's rights"),
            )),
            None => out.push(flag(Level::Amber, f, format!("adds the {t} trigger"))),
            Some(was) => {
                for key in [
                    "paths",
                    "paths-ignore",
                    "branches",
                    "branches-ignore",
                    "types",
                ] {
                    if get(was, key) != get(cfg, key) {
                        out.push(flag(
                            Level::Red,
                            f,
                            format!("changes the {key} filter of the {t} trigger; a required check can stop running"),
                        ));
                    }
                }
            }
        }
    }
    for t in o.keys().filter(|t| !n.contains_key(*t)) {
        out.push(flag(
            Level::Red,
            f,
            format!("removes the {t} trigger; a required check can stop running"),
        ));
    }
}

/// The permissions a block grants for writing, as "scope" strings, or "all".
fn writes(p: Option<&Value>) -> BTreeSet<String> {
    let mut s = BTreeSet::new();
    match p {
        Some(Value::String(x)) if x == "write-all" => {
            s.insert("all".to_string());
        }
        Some(Value::Mapping(m)) => {
            for (k, v) in m {
                if let (Some(k), Some("write")) = (k.as_str(), v.as_str()) {
                    s.insert(k.to_string());
                }
            }
        }
        _ => {}
    }
    s
}

fn permissions(f: &str, old: &Value, new: &Value, out: &mut Vec<Flag>) {
    let mut check = |scope: &str, o: Option<&Value>, n: Option<&Value>, existed: bool| {
        if existed && o.is_some() && n.is_none() {
            out.push(flag(
                Level::Red,
                f,
                format!("drops the permissions block of {scope}; the token falls back to the repository default"),
            ));
        }
        for w in writes(n).difference(&writes(o)) {
            out.push(flag(Level::Red, f, format!("grants {w} write to {scope}")));
        }
    };
    check(
        "the workflow",
        get(old, "permissions"),
        get(new, "permissions"),
        true,
    );
    let oj = jobs_of(old);
    for (id, job) in jobs_of(new) {
        let was = oj.get(&id);
        check(
            &format!("job {id}"),
            was.and_then(|j| get(j, "permissions")),
            get(&job, "permissions"),
            was.is_some(),
        );
    }
}

fn jobs_of(v: &Value) -> BTreeMap<String, Value> {
    get(v, "jobs")
        .and_then(Value::as_mapping)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.as_str()?.to_string(), v.clone())))
                .collect()
        })
        .unwrap_or_default()
}

fn self_hosted(job: &Value) -> bool {
    match get(job, "runs-on") {
        Some(Value::String(s)) => s.contains("self-hosted"),
        Some(Value::Sequence(seq)) => seq
            .iter()
            .filter_map(Value::as_str)
            .any(|s| s.contains("self-hosted")),
        Some(Value::Mapping(m)) => m.contains_key(Value::String("group".into())),
        _ => false,
    }
}

fn jobs(f: &str, old: &Value, new: &Value, out: &mut Vec<Flag>) {
    let (oj, nj) = (jobs_of(old), jobs_of(new));
    for (id, job) in &nj {
        let was = oj.get(id);
        if self_hosted(job) && !was.is_some_and(self_hosted) {
            out.push(flag(
                Level::Red,
                f,
                format!("job {id} runs on a self-hosted runner"),
            ));
        }
        if let Some(was) = was {
            if get(was, "if") != get(job, "if") {
                out.push(flag(
                    Level::Red,
                    f,
                    format!("changes the condition of job {id}; a job skipped by its condition counts as passed"),
                ));
            }
            if get(was, "name") != get(job, "name") {
                out.push(flag(
                    Level::Red,
                    f,
                    format!("renames job {id}; required checks match by name"),
                ));
            }
            if get(was, "continue-on-error") != get(job, "continue-on-error") {
                out.push(flag(
                    Level::Red,
                    f,
                    format!("changes continue-on-error of job {id}"),
                ));
            }
        } else if get(job, "if").is_some() {
            out.push(flag(
                Level::Amber,
                f,
                format!("adds job {id} with a condition"),
            ));
        }
    }
    for id in oj.keys().filter(|k| !nj.contains_key(*k)) {
        out.push(flag(
            Level::Red,
            f,
            format!("removes job {id}; a required check it reported will no longer run"),
        ));
    }
}

/// Values of `uses:` lines in a file, as written.
fn uses(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim_start().trim_start_matches("- ").trim_start();
            let rest = l.strip_prefix("uses:")?;
            let v = rest.split('#').next()?.trim().trim_matches(['"', '\'']);
            (!v.is_empty()).then(|| v.to_string())
        })
        .collect()
}

fn pinned(u: &str) -> bool {
    if u.starts_with("./") || u.starts_with("docker://") {
        return u.starts_with("./") || u.contains("@sha256:");
    }
    match u.rsplit_once('@') {
        Some((_, r)) => r.len() == 40 && r.bytes().all(|b| b.is_ascii_hexdigit()),
        None => false,
    }
}

fn count(text: &str, needle: &str) -> usize {
    text.matches(needle).count()
}

fn fetch_and_run(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    (l.contains("curl ") || l.contains("wget "))
        && ["| sh", "|sh", "| bash", "|bash", "| sudo", "| python"]
            .iter()
            .any(|p| l.contains(p))
}

fn text_flags(f: &str, old: &str, new: &str, out: &mut Vec<Flag>) {
    let ou = uses(old);
    for u in uses(new).difference(&ou) {
        if !pinned(u) {
            out.push(flag(
                Level::Red,
                f,
                format!("uses {u}, not pinned to a commit SHA"),
            ));
        } else {
            out.push(flag(Level::Info, f, format!("uses {u}")));
        }
    }
    let secrets = |t: &str| -> BTreeSet<String> {
        t.split("secrets.")
            .skip(1)
            .map(|s| {
                s.chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty())
            .collect()
    };
    for s in secrets(new).difference(&secrets(old)) {
        out.push(flag(Level::Red, f, format!("reads the secret {s}")));
    }
    if count(new, "${{ github.event.") > count(old, "${{ github.event.") {
        out.push(flag(
            Level::Red,
            f,
            "expands event data (${{ github.event.* }}) into the file; inside run: that is shell injection",
        ));
    }
    let fo = old.lines().filter(|l| fetch_and_run(l)).count();
    if new.lines().filter(|l| fetch_and_run(l)).count() > fo {
        out.push(flag(Level::Red, f, "downloads a script and runs it"));
    }
}
