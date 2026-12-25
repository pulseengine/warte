//! What a project recorded in rivet, read from the files of its default branch
//! (DD-WAY-001): the way and its steps, the release it works on, and the runs
//! in `results/*.yaml`. Tags carry the meaning, so rivet needs no field of its
//! own for this. Nothing here uses the network; [`super::fetch`] brings the
//! files.

use super::report::{Entry, File, Hold, Release, Report, Step, Way};
use super::{Outcome, Record, NOT_YET};
use chrono::{DateTime, Utc};
use serde_yaml::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Path in the repository to its content.
pub type Files = BTreeMap<String, Vec<u8>>;

/// An artifact with what this page needs of it.
#[derive(Debug, Default, Clone)]
pub struct Artifact {
    pub id: String,
    pub(super) title: String,
    description: String,
    pub(super) status: String,
    pub(super) release: String,
    /// rivet's type.
    pub(super) kind: String,
    pub(super) tags: Vec<String>,
    verifies: Vec<String>,
    /// Every link, as its type and its target.
    pub(super) links: Vec<(String, String)>,
    /// Path and sha256 of the file it cites.
    pub cited: Option<(String, String)>,
    /// Two entries have this id.
    twice: bool,
}

impl Artifact {
    /// The rest of its first tag that begins so.
    fn tag<'a>(&'a self, start: &'a str) -> Option<&'a str> {
        self.tagged(start).next()
    }
    fn tagged<'a>(&'a self, start: &'a str) -> impl Iterator<Item = &'a str> {
        self.tags.iter().filter_map(move |t| t.strip_prefix(start))
    }
    pub(super) fn verified(&self) -> bool {
        matches!(self.status.as_str(), "verified" | "accepted")
    }
}

/// One result of a run file.
#[derive(Debug, Clone)]
pub struct Run {
    pub path: String,
    pub record: Record,
    message: String,
    /// The CI run it names, of this very repository.
    pub ci: Option<u64>,
    /// It names a CI run of any repository.
    names_run: bool,
}

/// The files of one project, parsed.
#[derive(Debug, Default)]
pub struct Parsed {
    pub artifacts: BTreeMap<String, Artifact>,
    pub runs: Vec<Run>,
    /// What was not understood, for the page.
    pub problems: Vec<String>,
    /// How many of them may hide a result.
    pub unread: usize,
    /// One of them is a file that may hold entries, not only results.
    pub unread_entries: bool,
}

/// What only GitHub or the file itself can say.
#[derive(Debug, Default, Clone)]
pub struct Facts {
    /// The sha256 of each cited file that is in the repository.
    pub files: BTreeMap<String, String>,
    /// By commit of a run: whether it contains the newest release.
    pub in_newest: BTreeMap<String, bool>,
    /// By commit of a run: whether the default branch contains it.
    pub on_main: BTreeMap<String, bool>,
    /// By CI run: its commit and whether it succeeded.
    pub ci: BTreeMap<u64, (String, bool)>,
    /// CI runs that have not finished.
    pub running: BTreeSet<u64>,
    /// The newest release that is out; empty when there is none.
    pub newest: String,
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().into(),
        Value::Number(n) if !n.is_f64() => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn list(v: &Value) -> &[Value] {
    v.as_sequence().map_or(&[], |s| s)
}

/// The folders with artifacts and the one with run files, from `rivet.yaml`.
pub fn folders(rivet_yaml: &[u8]) -> Result<(Vec<String>, String), String> {
    let v: Value =
        serde_yaml::from_slice(rivet_yaml).map_err(|_| "rivet.yaml is not valid YAML")?;
    let clean = |s: String| s.trim_start_matches("./").trim_end_matches('/').to_string();
    // a source without a path, or the whole repository, matches no file, and
    // the page says so
    let source = |s: String| if s.is_empty() { ".".into() } else { s };
    let sources = list(&v["sources"])
        .iter()
        .map(|s| source(clean(text(&s["path"]))));
    let results = Some(clean(text(&v["results"]))).filter(|r| !r.is_empty());
    Ok((sources.collect(), results.unwrap_or("results".into())))
}

/// What the project counts as ready, from `rivet.yaml`.
pub fn rule(rivet_yaml: &[u8]) -> super::plan::Rule {
    let v: Value = serde_yaml::from_slice(rivet_yaml).unwrap_or_default();
    let r = &v["release"];
    super::plan::Rule {
        ready_when: list(&r["ready-when"]).iter().map(text).collect(),
        coverage: text(&r["require"]) == "coverage",
    }
}

/// Whether `path` is a YAML file in `folder`, or that file itself.
pub fn yaml_in(path: &str, folder: &str) -> bool {
    let yaml = path.ends_with(".yaml") || path.ends_with(".yml");
    let rest = path.strip_prefix(folder);
    yaml && rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// Whether `path` is a run file: directly in the folder, as rivet reads them.
pub fn run_file(path: &str, folder: &str) -> bool {
    let name = path.strip_prefix(folder).and_then(|r| r.strip_prefix('/'));
    yaml_in(path, folder) && name.is_some_and(|n| !n.contains('/'))
}

/// The number of the CI run at `url`, if it is one of `repo` (`owner/name`).
fn ci_run(url: &str, repo: &str) -> Option<u64> {
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    let (owner_name, run) = path.split_once("/actions/runs/")?;
    let id = run.split(['/', '?', '#']).next()?;
    (!host.is_empty() && owner_name.eq_ignore_ascii_case(repo)).then(|| id.parse().ok())?
}

/// `files` by path; `results` is the folder of the run files, every other file
/// may hold artifacts.
pub fn parse(repo: &str, files: &Files, results: &str) -> Parsed {
    let mut p = Parsed::default();
    for (path, bytes) in files {
        let Ok(v) = serde_yaml::from_slice::<Value>(bytes) else {
            p.unread(format!("{path} is not valid YAML"));
            p.unread_entries |= !run_file(path, results);
            continue;
        };
        if run_file(path, results) {
            runs(&mut p, repo, path, &v);
            continue;
        }
        for a in list(&v["artifacts"]) {
            let id = text(&a["id"]);
            if id.is_empty() {
                continue;
            }
            let all = |k: &str| list(&a[k]).iter();
            // rivet takes a field also from beside `fields`
            let cited = match &a["fields"]["cited-source"] {
                Value::Null => &a["cited-source"],
                c => c,
            };
            let mut art = Artifact {
                title: text(&a["title"]),
                description: text(&a["description"]),
                status: text(&a["status"]),
                release: text(&a["release"]),
                kind: text(&a["type"]),
                links: all("links")
                    .map(|l| (text(&l["type"]), text(&l["target"])))
                    .collect(),
                tags: all("tags").map(text).collect(),
                verifies: all("links")
                    .filter(|l| text(&l["type"]) == "verifies")
                    .map(|l| text(&l["target"]))
                    .collect(),
                // one without a path stays a citation: of a file not checked
                cited: (!cited.is_null()).then(|| (text(&cited["uri"]), text(&cited["sha256"]))),
                twice: false,
                id: id.clone(),
            };
            // which of the two is meant is not known: neither makes it better
            if let Some(old) = p.artifacts.remove(&id) {
                p.problems.push(format!("{id} exists twice"));
                art.twice = true;
                art.tags.extend(old.tags.iter().cloned());
                art.verifies.extend(old.verifies.iter().cloned());
                art.links.extend(old.links.iter().cloned());
                if !old.verified() {
                    art.status = old.status;
                }
            }
            p.artifacts.insert(id, art);
        }
    }
    p
}

impl Parsed {
    /// Something that could not be read and may have been a result.
    pub fn unread(&mut self, what: String) {
        self.problems.push(what);
        self.unread += 1;
    }
}

/// The commit without a note in brackets behind it, as in "35cb905 (not
/// public)"; anything else stays as it is, and is no commit.
fn commit(said: &str) -> String {
    match said.split_once(' ') {
        Some((c, note)) if note.starts_with('(') && note.ends_with(')') => c.into(),
        _ => said.into(),
    }
}

fn runs(p: &mut Parsed, repo: &str, path: &str, v: &Value) {
    let run = &v["run"];
    let at = DateTime::parse_from_rfc3339(&text(&run["timestamp"]));
    let Ok(at) = at else {
        p.unread(format!("{path} names no time of the run"));
        return;
    };
    if !v["results"].is_sequence() {
        p.unread(format!("{path} has no list of results"));
    }
    // 1234567 and 12e4567 without quotes are numbers to YAML
    if matches!(&run["commit"], Value::Number(n) if n.is_f64()) {
        p.problems.push(format!(
            "{path}: the commit needs quotes, it reads as a number"
        ));
    }
    for r in list(&v["results"]) {
        let status = match text(&r["status"]).as_str() {
            "pass" => Outcome::Pass,
            "fail" => Outcome::Fail,
            "error" => Outcome::Error,
            "skip" => Outcome::Skip,
            "blocked" => Outcome::Blocked,
            other => {
                p.unread(format!("{path}: {other:?} is no result rivet knows"));
                continue;
            }
        };
        p.runs.push(Run {
            path: path.into(),
            record: Record {
                artifact: text(&r["artifact"]),
                run: text(&run["id"]),
                at: at.with_timezone(&Utc),
                environment: text(&run["environment"]),
                commit: commit(&text(&run["commit"])),
                status,
                doubt: String::new(),
            },
            message: text(&r["message"]),
            ci: ci_run(&text(&run["source"]), repo),
            names_run: text(&run["source"]).contains("/actions/runs/"),
        });
    }
}

/// How many results stay of one test, step and place with the same end.
const SAME_MAX: usize = 5;

/// Leave out older results that say the same as newer ones, so that a report
/// does not grow with every run; how many went.
fn keep_newest(results: &mut Vec<Entry>, now: DateTime<Utc>) -> usize {
    results.sort_by_key(|e| std::cmp::Reverse(e.record.at));
    let before = results.len();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    results.retain(|e| {
        let r = &e.record;
        let proven = r.proven_place().is_some();
        // one dated in the future counts for nothing and pushes out nothing
        let later = r.at > now;
        let n = seen
            .entry(format!(
                "{:?}",
                (
                    &e.step,
                    &r.artifact,
                    &r.environment,
                    r.status,
                    proven,
                    later
                )
            ))
            .or_default();
        *n += 1;
        *n <= SAME_MAX
    });
    before - results.len()
}

impl Parsed {
    /// The steps a result of this artifact belongs to. `home` is the project
    /// that defines the way; in it, a step's own id and a `verifies` link to a
    /// step count too.
    fn steps(&self, a: &Artifact, project: &str, home: &str) -> BTreeSet<String> {
        let tag = format!("step:{home}:");
        let mut out: BTreeSet<String> = a.tagged(&tag).map(String::from).collect();
        if project == home {
            let own = std::iter::once(&a.id).chain(&a.verifies);
            let step = |id: &&String| {
                let a = self.artifacts.get(*id);
                a.is_some_and(|a| a.tag("way:step:").is_some())
            };
            out.extend(own.filter(step).cloned());
        }
        out
    }

    /// The results this page shows, each with its artifact and steps: those of
    /// a step, and those tagged `way:show`.
    pub fn shown<'a>(
        &'a self,
        project: &'a str,
        home: &'a str,
    ) -> impl Iterator<Item = (&'a Run, &'a Artifact, BTreeSet<String>)> + 'a {
        self.runs.iter().filter_map(move |r| {
            let a = self.artifacts.get(&r.record.artifact)?;
            let steps = self.steps(a, project, home);
            let show = !steps.is_empty() || a.tags.iter().any(|t| t == "way:show");
            show.then_some((r, a, steps))
        })
    }

    fn way(&self, problems: &mut Vec<String>) -> Option<Way> {
        let one = |t: &str| {
            let mut all = self.artifacts.values().filter(|a| a.tag(t).is_some());
            (all.next(), all.next().is_some())
        };
        let (goal, more) = one("way:goal");
        let goal = goal?;
        if more {
            problems.push("more than one goal (way:goal)".into());
        }
        // "5a" stands after "5" and before "10"
        let order = |no: &str| {
            let n: String = no.chars().take_while(char::is_ascii_digit).collect();
            (n.parse::<u32>().unwrap_or(u32::MAX), no.to_string())
        };
        let sorted = |t: &'static str| {
            let of = self.artifacts.values();
            let mut v: Vec<(&str, &Artifact)> = of.filter_map(|a| Some((a.tag(t)?, a))).collect();
            v.sort_by_key(|(no, a)| (order(no), a.id.clone()));
            v
        };
        let steps = sorted("way:step:").into_iter().map(|(no, a)| Step {
            id: a.id.clone(),
            no: no.into(),
            title: a.title.clone(),
            verified: a.verified(),
        });
        let (hold, more) = one("way:hold:");
        if more {
            problems.push("more than one hold (way:hold)".into());
        }
        let hold = hold.and_then(|a| {
            let by: Vec<&str> = a.tagged("said-by:").collect();
            let said = a.tag("said-at:").unwrap_or_default();
            let time = chrono::DateTime::parse_from_rfc3339(said).ok();
            let day = said.parse::<chrono::NaiveDate>().ok();
            let day = day.and_then(|d| d.and_hms_opt(12, 0, 0));
            let at = time.map(|t| t.to_utc()).or(day.map(|d| d.and_utc()));
            let (Some(at), false) = (at, by.is_empty()) else {
                problems.push(format!("{} does not say who said it and when", a.id));
                return None;
            };
            let points = a
                .description
                .lines()
                .filter_map(|l| l.trim().strip_prefix("- "));
            Some(Hold {
                step: a.tag("way:hold:").unwrap_or_default().into(),
                why: a.title.clone(),
                points: points.map(String::from).collect(),
                said_by: by.join(", "),
                said_at: at,
                day_only: time.is_none(),
            })
        });
        Some(Way {
            goal: goal.title.clone(),
            first_proof: goal.description.clone(),
            to: goal.tag("way:to:").unwrap_or("the goal").into(),
            steps: steps.collect(),
            later: sorted("way:later:")
                .into_iter()
                .map(|(_, a)| a.title.clone())
                .collect(),
            hold,
        })
    }

    /// The release being worked on: the lowest one after the newest that is
    /// out, as on Releases, whose goal is not reached.
    fn release(&self, home: &str, newest: &str) -> Option<Release> {
        let out = super::plan::number(newest);
        let is_out = |a: &Artifact| {
            let n = super::plan::number(&a.release);
            matches!((&n, &out), (Some((n, v)), Some((name, last))) if n == name && v <= last)
        };
        let tag = format!("step:{home}:");
        let open = self.artifacts.values().filter(|a| {
            a.tags.iter().any(|t| t == "release-goal")
                && !a.verified()
                && !a.release.is_empty()
                && !is_out(a)
        });
        let at = |a: &Artifact| super::plan::number(&a.release).map(|(name, v)| (v, name.len()));
        // one whose name has no number comes last
        let a = open.min_by_key(|a| (at(a).is_none(), at(a), a.id.clone()))?;
        Some(Release {
            version: a.release.clone(),
            goal: a.title.clone(),
            steps: a.tagged(&tag).map(String::from).collect(),
        })
    }

    /// The project's report. Only the project `home` may define the way.
    pub fn report(self, project: &str, home: &str, facts: &Facts, at: DateTime<Utc>) -> Report {
        let mut problems = self.problems.clone();
        let mut results = Vec::new();
        let mut files: BTreeMap<String, File> = BTreeMap::new();
        for (r, a, steps) in self.shown(project, home) {
            let mut record = r.record.clone();
            let same = a.cited.as_ref().map(|(uri, sha)| {
                let there = facts.files.get(uri);
                (uri, sha, there.map(|s| s.eq_ignore_ascii_case(sha)))
            });
            let ci = r.ci.and_then(|id| facts.ci.get(&id));
            let ran = |(head, ok): &(String, bool)| {
                let c = record.commit.to_ascii_lowercase();
                c.len() >= 7
                    && head.to_ascii_lowercase().starts_with(&c)
                    && (*ok || record.status != Outcome::Pass)
            };
            let seen = ci.is_some_and(ran);
            let not_yet = a.tags.iter().any(|t| t == "way:not-evidence");
            let running = r.ci.is_some_and(|id| facts.running.contains(&id));
            record.doubt = match (&same, ci) {
                _ if not_yet => NOT_YET,
                _ if a.twice => "two entries have its id",
                (Some((_, _, None)), _) => "its file is private or missing, not checked",
                (Some((_, _, Some(false))), _) => "its file is not the one that was recorded",
                (_, Some(_)) if !seen => "the CI run it names does not confirm it",
                _ if running => "the CI run it names has not finished",
                _ => "",
            }
            .into();
            if let Some((uri, sha, there)) = same {
                let ext = uri
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                files.insert(
                    a.id.clone(),
                    File {
                        title: a.title.clone(),
                        artifact: a.id.clone(),
                        kind: match ext.as_str() {
                            "png" | "jpg" | "jpeg" => "image".into(),
                            "mp4" => "video".into(),
                            _ => ext,
                        },
                        sha256: sha.to_ascii_lowercase(),
                        here: there == Some(true),
                        limits: a.description.clone(),
                    },
                );
            }
            // a step's own description says what it asks for, not a limit
            let limits = match a.tag("way:step:") {
                Some(_) => String::new(),
                None => a.description.clone(),
            };
            let none = steps.is_empty().then(String::new);
            for step in steps.into_iter().chain(none) {
                results.push(Entry {
                    step,
                    title: a.title.clone(),
                    figures: r.message.clone(),
                    in_newest: facts.in_newest.get(&record.commit).copied(),
                    on_main: facts.on_main.get(&record.commit).copied(),
                    record: record.clone(),
                    limits: limits.clone(),
                    link: r.path.clone(),
                    seen_run: r.ci.filter(|_| seen),
                    run_unknown: r.names_run && ci.is_none() && !running,
                    came: None,
                });
            }
        }
        let older = keep_newest(&mut results, at);
        let mut lost: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for r in &self.runs {
            if !self.artifacts.contains_key(&r.record.artifact) {
                let n = lost.entry(&r.path).or_default();
                n.0 += 1;
                n.1 += usize::from(r.record.status.bad());
            }
        }
        problems.extend(lost.iter().map(|(path, (n, bad))| {
            let bad = match bad {
                0 => String::new(),
                b => format!(", {b} of them failed"),
            };
            match n {
                1 => format!("{path}: one result names an entry that does not exist{bad}"),
                n => format!("{path}: {n} results name entries that do not exist{bad}"),
            }
        }));
        let known = self.runs.len() - lost.values().map(|n| n.0).sum::<usize>();
        let elsewhere = known - self.shown(project, home).count();
        let failed = |r: &&Run| r.record.status.bad();
        let lost_bad: usize = lost.values().map(|n| n.1).sum();
        let shown_bad = self.shown(project, home).filter(|(r, ..)| failed(r));
        let elsewhere_failed =
            self.runs.iter().filter(failed).count() - lost_bad - shown_bad.count();
        let feeds = (!self.unread_entries).then(|| {
            let all = self.artifacts.values();
            let steps: BTreeSet<String> = all.flat_map(|a| self.steps(a, project, home)).collect();
            steps.into_iter().collect()
        });
        let way = if project == home {
            self.way(&mut problems)
        } else {
            None
        };
        Report {
            schema_version: 1,
            project: project.into(),
            sent_at: at,
            source: String::new(),
            release: self.release(home, &facts.newest),
            way,
            results,
            files: files.into_values().collect(),
            effort: vec![],
            plan: None,
            commit: String::new(),
            elsewhere,
            elsewhere_failed,
            older,
            problems,
            unread: self.unread,
            feeds,
            trouble: String::new(),
        }
    }
}
