//! What warte read from a project for the way page, and the folder it keeps
//! that in. No route writes here: a report comes from the project's default
//! branch ([`super::fetch`]), and only the owner's page reads the folder.

use super::Record;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// `[way]` in warte.toml.
#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WayConfig {
    /// The folder with `reports/<project>.json` and `files/<sha256>`.
    pub dir: std::path::PathBuf,
    /// A sentence that always stands on top, e.g. who starts recording, and
    /// when.
    #[serde(default)]
    pub note: String,
    /// The account on GitHub the projects belong to.
    #[serde(default)]
    pub org: String,
    /// The projects read, by repository name; none: nothing is read.
    #[serde(default)]
    pub projects: Vec<String>,
    /// The one of them that defines the goal and its steps.
    #[serde(default)]
    pub steps_from: String,
    /// Seconds between two passes.
    #[serde(default = "interval")]
    pub interval_s: u64,
    /// Whether The way shows the owner what was read. Without it warte only
    /// reads, so that a first reading can be checked before (REQ-WAY-006).
    #[serde(default)]
    pub open: bool,
    /// The same for Releases, which draws on the same reading.
    #[serde(default)]
    pub releases_open: bool,
}

fn interval() -> u64 {
    600
}

impl WayConfig {
    /// Names go into a path on GitHub and a file name here.
    pub fn check(&self, has_app: bool) -> Result<(), String> {
        let plain = |s: &str| {
            let ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
            !s.is_empty() && s.len() <= 100 && !s.starts_with('.') && s.bytes().all(ok)
        };
        if self.projects.is_empty() {
            return Ok(());
        }
        if !has_app {
            return Err("[way] projects needs [github_app]: warte reads with the App".into());
        }
        if self.projects.len() > PROJECTS_MAX {
            return Err(format!("[way] projects: at most {PROJECTS_MAX}"));
        }
        if !plain(&self.org) || !self.projects.iter().all(|p| plain(p)) {
            return Err("[way] org and projects are names as on GitHub".into());
        }
        if !self.projects.contains(&self.steps_from) {
            return Err("[way] steps_from must be one of the projects".into());
        }
        Ok(())
    }
}

/// A report larger than this is not read.
pub const REPORT_MAX: u64 = 4 * 1024 * 1024;
/// A picture or video larger than this is not shown.
pub const FILE_MAX: u64 = 32 * 1024 * 1024;
/// Projects read at most.
pub const PROJECTS_MAX: usize = 64;

/// One project's last report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub schema_version: u64,
    pub project: String,
    pub sent_at: DateTime<Utc>,
    /// How the data came here, shown under the page when it is not rivet.
    #[serde(default)]
    pub source: String,
    /// The release being worked on now.
    #[serde(default)]
    pub release: Option<Release>,
    /// The goal and its steps; from the project that defines them.
    #[serde(default)]
    pub way: Option<Way>,
    #[serde(default)]
    pub results: Vec<Entry>,
    #[serde(default)]
    pub files: Vec<File>,
    #[serde(default)]
    pub effort: Vec<Week>,
    /// What it plans next; missing in a report from before warte read that.
    #[serde(default)]
    pub plan: Option<super::plan::Plan>,
    /// The commit of the default branch everything here was read from.
    #[serde(default)]
    pub commit: String,
    /// Recorded results that belong to no step and are not shown.
    #[serde(default)]
    pub elsewhere: usize,
    /// How many of those failed.
    #[serde(default)]
    pub elsewhere_failed: usize,
    /// Older results of a test in the same place with the same end, left out.
    #[serde(default)]
    pub older: usize,
    /// What was not understood.
    #[serde(default)]
    pub problems: Vec<String>,
    /// Files and results that could not be read. One of them may be a failure,
    /// so the page says so.
    #[serde(default)]
    pub unread: usize,
    /// The steps the project's entries name, so a result of it that could not
    /// be read can only belong to one of these. `None`: an entry itself could
    /// not be read, so it may be any step.
    #[serde(default)]
    pub feeds: Option<Vec<String>>,
    /// Why the passes since `sent_at` could not read the project.
    #[serde(default)]
    pub trouble: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub version: String,
    /// What it is for, in a few words.
    pub goal: String,
    /// The steps it feeds, by the id of their requirement.
    #[serde(default)]
    pub steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Way {
    pub goal: String,
    #[serde(default)]
    pub first_proof: String,
    /// What the steps lead to, e.g. `the robot`.
    pub to: String,
    pub steps: Vec<Step>,
    /// What comes after the steps and has no plan yet.
    #[serde(default)]
    pub later: Vec<String>,
    #[serde(default)]
    pub hold: Option<Hold>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// The requirement that defines the step.
    pub id: String,
    /// Its number on the way, e.g. `5a`.
    pub no: String,
    pub title: String,
    /// The requirement is verified in rivet.
    #[serde(default)]
    pub verified: bool,
}

/// What holds up the rest: always with who said so and when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    pub step: String,
    pub why: String,
    #[serde(default)]
    pub points: Vec<String>,
    pub said_by: String,
    pub said_at: DateTime<Utc>,
    /// Only the day of the statement is recorded, not its time.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub day_only: bool,
}

/// One recorded result, with what the page needs around it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The step it belongs to; empty when it feeds none.
    #[serde(default)]
    pub step: String,
    /// What was shown, in one sentence.
    pub title: String,
    /// The run's own message: what it counted.
    #[serde(default)]
    pub figures: String,
    #[serde(flatten)]
    pub record: Record,
    /// Whether the commit is in the project's newest release; none when the
    /// agent cannot tell.
    #[serde(default)]
    pub in_newest: Option<bool>,
    /// Whether the commit is in the project's default branch, where anybody
    /// who sees the project can look it up; none when it was not asked.
    #[serde(default)]
    pub on_main: Option<bool>,
    /// What the result does not show, in the agent's words.
    #[serde(default)]
    pub limits: String,
    /// The run file it stands in, as a page on GitHub.
    #[serde(default)]
    pub link: String,
    /// The CI run that confirms it: same repository, same commit, succeeded.
    #[serde(default)]
    pub seen_run: Option<u64>,
    /// It names a CI run that GitHub does not know here.
    #[serde(default)]
    pub run_unknown: bool,
    /// When warte first read it, if that was after the first reading of all.
    #[serde(default)]
    pub came: Option<DateTime<Utc>>,
}

/// A recorded file: the cited source of a verification artifact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub title: String,
    /// The artifact that cites it; its result gives date, place and commit.
    pub artifact: String,
    /// `image` or `video`; anything else is not shown.
    pub kind: String,
    pub sha256: String,
    /// The last reading found it in the repository with this checksum.
    #[serde(default)]
    pub here: bool,
    /// The artifact's own limits: what the file does not show.
    pub limits: String,
}

/// Merged changes in the week from this Monday, by their label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Week {
    pub monday: chrono::NaiveDate,
    #[serde(default)]
    pub product: u32,
    #[serde(default)]
    pub safety: u32,
    #[serde(default)]
    pub upkeep: u32,
    /// Without a label: never guessed from the title.
    #[serde(default)]
    pub unsorted: u32,
}

/// The reports in the folder by project name, and those that did not parse:
/// a report left out silently would look like "nothing ran".
pub fn read(dir: &Path) -> (Vec<Report>, Vec<String>) {
    let mut names: Vec<_> = std::fs::read_dir(dir.join("reports"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for (i, p) in names.iter().enumerate() {
        let name = p.file_stem().unwrap_or_default().to_string_lossy();
        let small = std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= REPORT_MAX);
        let report = (small && i < PROJECTS_MAX)
            .then(|| std::fs::read(p).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice::<Report>(&b).ok())
            .filter(|r| r.schema_version == 1 && r.project == name);
        match report {
            Some(r) => good.push(r),
            None => bad.push(name.into_owned()),
        }
    }
    (good, bad)
}

/// A file's bytes and type, only when its content has the checksum it is
/// asked for by. The type comes from the bytes, never from the report.
pub fn file(dir: &Path, sha256: &str) -> Option<(Vec<u8>, &'static str)> {
    use sha2::{Digest, Sha256};
    if sha256.len() != 64
        || !sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let p = dir.join("files").join(sha256);
    let ok = std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() <= FILE_MAX);
    let bytes = ok.then(|| std::fs::read(&p).ok()).flatten()?;
    if hex::encode(Sha256::digest(&bytes)) != sha256 {
        return None;
    }
    let kind = match bytes.as_slice() {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => "video/mp4",
        _ => return None,
    };
    Some((bytes, kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    // rivet: verifies REQ-WAY-003
    #[test]
    fn a_file_comes_out_only_with_the_content_it_was_recorded_with() {
        let d = tempfile::tempdir().unwrap();
        let files = d.path().join("files");
        std::fs::create_dir(&files).unwrap();
        let put = |b: &[u8]| {
            let sha = hex::encode(Sha256::digest(b));
            std::fs::write(files.join(&sha), b).unwrap();
            sha
        };
        let png = put(b"\x89PNG and more");
        assert_eq!(file(d.path(), &png).unwrap().1, "image/png");
        // a page is never served, whatever the report calls it
        let page = put(b"<script>1</script>");
        assert!(file(d.path(), &page).is_none());
        std::fs::write(files.join(&png), b"\x89PNG changed").unwrap();
        assert!(file(d.path(), &png).is_none());
        for bad in ["", "../reports/app.json", &"A".repeat(64), &"0".repeat(64)] {
            assert!(file(d.path(), bad).is_none(), "{bad}");
        }
    }

    // rivet: verifies REQ-WAY-002
    #[test]
    fn a_report_that_does_not_parse_is_named_and_not_left_out() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("reports");
        std::fs::create_dir(&dir).unwrap();
        let ok = r#"{"schema_version":1,"project":"app","sent_at":"2026-12-23T10:00:00Z"}"#;
        std::fs::write(dir.join("app.json"), ok).unwrap();
        // another project's name, a later version, a wrong status, and no JSON
        std::fs::write(dir.join("other.json"), ok).unwrap();
        std::fs::write(
            dir.join("new.json"),
            ok.replace(":1,", ":2,").replace("app", "new"),
        )
        .unwrap();
        let odd = ok.replace("app", "odd").replace('}', r#","results":[{"title":"t","artifact":"a","run":"r","at":"2026-12-23T10:00:00Z","status":"fine"}]}"#);
        std::fs::write(dir.join("odd.json"), odd).unwrap();
        std::fs::write(dir.join("text.json"), "hello").unwrap();
        let (good, bad) = read(d.path());
        assert_eq!(good.len(), 1);
        assert_eq!(good[0].project, "app");
        assert_eq!(bad, ["new", "odd", "other", "text"]);
        assert_eq!(read(&d.path().join("none")), (vec![], vec![]));
    }
}
