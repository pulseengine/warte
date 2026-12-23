//! "trace missing" (REQ-QUEUE-006, owner decision trace-fix 2026-12-12).
//!
//! A branch changes code when it touches a source file; it is traced when it
//! changes a rivet artifact or cites a requirement in a commit message or
//! the diff. `warte admit --trace` decides this locally from git and sends
//! warte only `trace=ok|missing` and the branch name; warte counts them per
//! repository and day, and holds the admission of a repository the owner
//! listed in `[admission] trace_blocking`.

use std::collections::BTreeMap;
use std::sync::Mutex;

/// Days of counts warte keeps.
pub const KEEP_DAYS: i64 = 30;
/// Branches remembered per repository, to list flagged-then-fixed ones.
pub const MAX_BRANCHES: usize = 500;

const CODE_EXT: [&str; 10] = [
    ".rs", ".py", ".ts", ".js", ".c", ".h", ".go", ".bzl", ".wit", ".aadl",
];
const ARTIFACT_DIRS: [&str; 6] = [
    "artifacts/",
    "requirements/",
    "safety/",
    "decisions/",
    "verification/",
    "rivet/",
];

/// Whether a changed path is code.
pub fn is_code(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    CODE_EXT.iter().any(|e| name.ends_with(e)) || name == "BUILD" || name == "BUILD.bazel"
}

/// Whether a changed path is a rivet artifact file.
pub fn is_artifact(path: &str) -> bool {
    (path.ends_with(".yaml") || path.ends_with(".yml"))
        && ARTIFACT_DIRS
            .iter()
            .any(|d| path.starts_with(d) || path.contains(&format!("/{d}")))
}

/// Whether text cites a requirement: REQ-, FEAT-, SWREQ- followed by a
/// letter or digit, or a rivet verifies marker.
pub fn cites(text: &str) -> bool {
    let prefixed = |p: &str| {
        text.match_indices(p).any(|(i, _)| {
            let before_ok = i == 0
                || !text.as_bytes()[i - 1].is_ascii_alphanumeric()
                    && text.as_bytes()[i - 1] != b'-';
            let next = text.as_bytes().get(i + p.len());
            before_ok && next.is_some_and(|b| b.is_ascii_alphanumeric())
        })
    };
    prefixed("REQ-")
        || prefixed("FEAT-")
        || prefixed("SWREQ-")
        || text.contains("rivet: verifies")
        || text.contains("rivet: partially-verifies")
}

/// One branch's verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    /// The changed code files.
    pub code: Vec<String>,
    pub traced: bool,
}

impl Trace {
    pub fn missing(&self) -> bool {
        !self.code.is_empty() && !self.traced
    }
}

/// The verdict for changed files and the branch's commit messages and diff.
pub fn check(files: &[String], text: &str) -> Trace {
    let code: Vec<String> = files.iter().filter(|f| is_code(f)).cloned().collect();
    let traced = files.iter().any(|f| is_artifact(f)) || cites(text);
    Trace { code, traced }
}

fn git(dir: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The current branch's verdict against the remote's default branch, read
/// from the repository at `dir`, and the branch name.
pub fn local(dir: &std::path::Path) -> Result<(Trace, String), String> {
    let default = git(
        dir,
        &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"],
    )
    .map(|s| s.trim().to_string())
    .unwrap_or_else(|_| "origin/main".into());
    let base = git(dir, &["merge-base", "HEAD", &default])?;
    let base = base.trim();
    let range = format!("{base}..HEAD");
    let files: Vec<String> = git(
        dir,
        &["diff", "--no-renames", "--name-only", "-z", base, "HEAD"],
    )?
    .split('\0')
    .filter(|s| !s.is_empty())
    .map(str::to_string)
    .collect();
    let mut text = git(dir, &["log", "--format=%B", &range])?;
    text.push_str(&git(dir, &["diff", base, "HEAD"])?);
    let branch = git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])?
        .trim()
        .to_string();
    Ok((check(&files, &text), branch))
}

/// A branch name warte accepts in a query: git's safe subset, at most 200.
pub fn valid_branch(b: &str) -> bool {
    !b.is_empty()
        && b.len() <= 200
        && b.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-/".contains(&c))
}

/// Repositories the book holds; a new name past this is not counted.
pub const MAX_REPOS: usize = 200;

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Book {
    /// (repo, day) -> (ok, missing)
    #[serde(with = "pairs")]
    days: BTreeMap<(String, i64), (u32, u32)>,
    /// repo -> branch -> (first flagged at, fixed at)
    branches: BTreeMap<String, BTreeMap<String, (i64, Option<i64>)>>,
}

/// JSON object keys must be strings: the day map is kept as a list.
mod pairs {
    use super::BTreeMap;
    type M = BTreeMap<(String, i64), (u32, u32)>;
    pub fn serialize<S: serde::Serializer>(m: &M, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(m.iter())
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<M, D::Error> {
        let v: Vec<((String, i64), (u32, u32))> = serde::Deserialize::deserialize(d)?;
        Ok(v.into_iter().collect())
    }
}

/// The per-repository trace counts, kept in `admission-trace.json` beside
/// the database: at most [`KEEP_DAYS`] day rows per repository and
/// [`MAX_BRANCHES`] branches, for at most [`MAX_REPOS`] repositories.
pub struct TraceBook {
    path: Option<std::path::PathBuf>,
    book: Mutex<Book>,
}

impl TraceBook {
    /// Load the book from `path`, or start empty. `None` keeps it in memory.
    pub fn open(path: Option<std::path::PathBuf>) -> TraceBook {
        let book = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        TraceBook {
            path,
            book: Mutex::new(book),
        }
    }

    /// Record one admission's trace verdict at `now` (unix seconds). GitHub
    /// takes a name in any case, so each repository has one row.
    pub fn record(&self, repo: &str, branch: Option<&str>, missing: bool, now: i64) {
        let repo = repo.to_ascii_lowercase();
        let Ok(mut b) = self.book.lock() else { return };
        let day = now.div_euclid(86_400);
        b.days.retain(|(_, d), _| *d > day - KEEP_DAYS);
        for m in b.branches.values_mut() {
            m.retain(|_, (at, _)| *at > now - KEEP_DAYS * 86_400);
        }
        let known: std::collections::BTreeSet<&String> = b
            .days
            .keys()
            .map(|(r, _)| r)
            .chain(b.branches.keys())
            .collect();
        if !known.contains(&repo) && known.len() >= MAX_REPOS {
            return;
        }
        let e = b.days.entry((repo.clone(), day)).or_default();
        if missing {
            e.1 += 1;
        } else {
            e.0 += 1;
        }
        if let Some(br) = branch {
            let m = b.branches.entry(repo).or_default();
            let room = m.len() < MAX_BRANCHES;
            match (m.get_mut(br), missing) {
                (Some(v), false) if v.1.is_none() => v.1 = Some(now),
                (None, true) if room => {
                    m.insert(br.to_string(), (now, None));
                }
                _ => {}
            }
        }
        b.branches.retain(|_, m| !m.is_empty());
        if let Some(p) = &self.path {
            if let Ok(json) = serde_json::to_vec(&*b) {
                let tmp = p.with_extension("json.tmp");
                if std::fs::write(&tmp, json).is_ok() {
                    let _ = std::fs::rename(&tmp, p);
                }
            }
        }
    }

    /// Per repository over the days kept at `now`: (ok, missing,
    /// flagged-then-fixed branches). A request that drops old rows from the
    /// book changes nothing here.
    pub fn summary(&self, now: i64) -> BTreeMap<String, (u32, u32, Vec<String>)> {
        let mut out: BTreeMap<String, (u32, u32, Vec<String>)> = BTreeMap::new();
        let Ok(b) = self.book.lock() else {
            return out;
        };
        let first = now.div_euclid(86_400) - KEEP_DAYS;
        for ((repo, _), (ok, miss)) in b.days.iter().filter(|((_, d), _)| *d > first) {
            let e = out.entry(repo.clone()).or_default();
            e.0 += ok;
            e.1 += miss;
        }
        for (repo, m) in &b.branches {
            let kept = |at: i64| at > now - KEEP_DAYS * 86_400;
            if !m.values().any(|(at, _)| kept(*at)) {
                continue;
            }
            let fixed: Vec<String> = m
                .iter()
                .filter(|(_, (at, f))| kept(*at) && f.is_some())
                .map(|(n, _)| n.clone())
                .collect();
            out.entry(repo.clone()).or_default().2 = fixed;
        }
        out
    }
}

/// The Health panel: each repository's untraced share over the kept days,
/// whether it holds, and its flagged-then-fixed branches (REQ-QUEUE-006).
/// `left` is how many repositories the name rule left out of `sum`.
pub fn view(
    sum: &BTreeMap<String, (u32, u32, Vec<String>)>,
    blocking: &[String],
    left: usize,
) -> String {
    use crate::dashboard::fleet::esc;
    let rows: String = sum
        .iter()
        .map(|(repo, (ok, missing, fixed))| {
            let total = ok + missing;
            let pct = f64::from(*missing) * 100.0 / f64::from(total.max(1));
            format!(
                r#"<tr class="{}"><td><code>{}</code></td><td class="n">{total}</td><td class="n">{missing}</td><td class="n">{pct:.0}%</td><td>{}</td><td>{}</td></tr>"#,
                if pct >= 10.0 { "warnrow" } else { "" },
                esc(repo),
                if blocking.iter().any(|b| b.eq_ignore_ascii_case(repo)) { "holds" } else { "advisory" },
                fixed.iter().map(|b| format!("<code>{}</code>", esc(b))).collect::<Vec<_>>().join(" "),
            )
        })
        .collect();
    let rows = if rows.is_empty() && left > 0 {
        r#"<tr><td colspan="6" class="dim">No public repository has asked with --trace yet.</td></tr>"#
            .to_string()
    } else if rows.is_empty() {
        r#"<tr><td colspan="6" class="dim">No admission has been asked with --trace yet.</td></tr>"#
            .to_string()
    } else {
        rows
    };
    format!(
        r#"<section class="panel"><h3>Admission · trace missing</h3><div class="scroll"><table class="data-table"><thead><tr><th>Repository</th><th class="n">Asked</th><th class="n">Missing</th><th class="n">Share</th><th>Mode</th><th>Flagged, then fixed</th></tr></thead><tbody>{rows}</tbody></table></div><div class="note">Last {KEEP_DAYS} days of <code>warte admit --trace</code>, kept across restarts. A repository holds once the owner lists it in <code>[admission] trace_blocking</code>; the aim is under 10%.</div>{}</section>"#,
        crate::names::left_out(left)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn code_without_a_requirement_or_artifact_is_missing_and_each_trace_clears_it() {
        let files = s(&["src/lib.rs", "README.md"]);
        assert!(check(&files, "fix the parser").missing());
        assert!(!check(&files, "fix the parser (REQ-PARSE-003)").missing());
        assert!(!check(&files, "// rivet: verifies REQ-X\n").missing());
        let with_artifact = s(&["src/lib.rs", "artifacts/parser.yaml"]);
        assert!(!check(&with_artifact, "fix").missing());
        // docs only is not code
        assert!(!check(&s(&["docs/a.md"]), "typo").missing());
        assert!(check(&s(&["rules/BUILD.bazel"]), "bump").missing());
        // a word ending in REQ- or a bare prefix is no citation
        assert!(!cites("PREREQ-check"));
        assert!(!cites("REQ- and nothing"));
        assert!(cites("FEAT-7"));
    }
}
