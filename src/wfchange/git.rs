//! Reading a submitted bundle with git, in a scratch bare repository warte
//! owns, never in an agent's tree. Every call runs with no system or global
//! config, no hooks, no fsmonitor, no credential helper and only https
//! allowed, so nothing the bundle or the submitter planted changes what git
//! does.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What warte computed from a bundle.
#[derive(Debug, Clone)]
pub struct Analysis {
    pub head_sha: String,
    /// (path, content before, content after), each side None when absent;
    /// both None when the file cannot be read.
    pub files: Vec<(String, Option<String>, Option<String>)>,
    pub diff: String,
    /// Lines added plus removed under .github/workflows.
    pub workflow_lines: usize,
}

/// Where the base commit comes from. Production fetches from GitHub over
/// https; tests use a local path and say so.
pub enum Base<'a> {
    Https(&'a str),
    #[doc(hidden)]
    LocalForTests(&'a Path),
}

const DIFF_MAX: usize = 400_000;

pub struct Scratch {
    dir: PathBuf,
    allow_file: bool,
}

impl Scratch {
    /// A fresh bare repository at `dir` (removed first if present).
    pub fn new(dir: &Path) -> Result<Scratch, String> {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir)
            .map_err(|_| "cannot create the scratch directory".to_string())?;
        let s = Scratch {
            dir: dir.to_path_buf(),
            allow_file: false,
        };
        s.git(&["init", "-q", "--bare", "."])?;
        Ok(s)
    }

    fn git_raw(&self, args: &[&str]) -> Result<std::process::Output, String> {
        let mut c = Command::new("git");
        c.env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/local/bin")
            .env("HOME", &self.dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_DIR", &self.dir)
            .current_dir(&self.dir)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "credential.helper=",
                "-c",
                "protocol.allow=never",
                "-c",
                "protocol.https.allow=always",
            ]);
        if self.allow_file {
            c.args(["-c", "protocol.file.allow=always"]);
        }
        c.args(args)
            .output()
            .map_err(|_| "git could not be started".to_string())
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let o = self.git_raw(args)?;
        if !o.status.success() {
            return Err(format!("git {} failed", args.first().unwrap_or(&"")));
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    }

    fn show(&self, rev: &str, path: &str) -> Option<String> {
        let o = self.git_raw(&["show", &format!("{rev}:{path}")]).ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    }

    /// Fetch the base commit, read the bundle, and check it: one head, one
    /// commit whose parent is `base_sha`, signed by a key in `allowed_signers`.
    pub fn analyse(
        mut self,
        base: Base<'_>,
        base_sha: &str,
        bundle: &[u8],
        allowed_signers: &Path,
    ) -> Result<Analysis, String> {
        let head = self.verified_head(base, base_sha, bundle, allowed_signers)?;
        self.analysis(base_sha, head)
    }

    /// The checks shared by warte and the push helper: the base fetched over
    /// https, the bundle applying on it, exactly one head, one commit on the
    /// base, signed by an allowed signer. The head SHA.
    pub fn verified_head(
        &mut self,
        base: Base<'_>,
        base_sha: &str,
        bundle: &[u8],
        allowed_signers: &Path,
    ) -> Result<String, String> {
        if !is_sha(base_sha) {
            return Err("the base is not a full commit SHA".into());
        }
        let url = match base {
            Base::Https(u) => {
                if !u.starts_with("https://") {
                    return Err("the base must come over https".into());
                }
                u.to_string()
            }
            Base::LocalForTests(p) => {
                self.allow_file = true;
                p.display().to_string()
            }
        };
        self.git(&["fetch", "-q", "--depth=1", &url, base_sha])
            .map_err(|_| "the base commit could not be fetched".to_string())?;
        self.allow_file = false;
        let file = self.dir.join("submitted.bundle");
        std::fs::write(&file, bundle).map_err(|_| "cannot store the bundle".to_string())?;
        let f = file.display().to_string();
        self.git(&["bundle", "verify", "-q", &f])
            .map_err(|_| "the bundle does not apply on the base".to_string())?;
        let heads = self.git(&["bundle", "unbundle", &f])?;
        let shas: Vec<&str> = heads
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        let head = match shas.as_slice() {
            [one] if is_sha(one) => one.to_string(),
            _ => return Err("the bundle must carry exactly one head".into()),
        };
        let parents = self.git(&["rev-list", "--parents", "-n", "1", &head])?;
        let p: Vec<&str> = parents.split_whitespace().collect();
        if p.len() != 2 || p[1] != base_sha {
            return Err("the bundle must be one commit on top of the base".into());
        }
        let signers = format!("gpg.ssh.allowedSignersFile={}", allowed_signers.display());
        let v = self.git_raw(&[
            "-c",
            "gpg.format=ssh",
            "-c",
            &signers,
            "verify-commit",
            &head,
        ])?;
        if !v.status.success() {
            return Err("the commit is not signed by an allowed signer".into());
        }
        Ok(head)
    }

    /// Pushes exactly `sha` to a new branch `refs/heads/<branch>` at
    /// `remote` over https, never forced, with `token` in a header passed
    /// through the environment (never on the command line).
    pub fn push(&self, remote: &str, sha: &str, branch: &str, token: &str) -> Result<(), String> {
        if !remote.starts_with("https://") || !is_sha(sha) || !branch.starts_with("agent-wf/") {
            return Err("refused: only a SHA to an agent-wf/ branch over https".into());
        }
        use base64::Engine as _;
        let basic =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
        let mut c = std::process::Command::new("git");
        c.env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/local/bin")
            .env("HOME", &self.dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_DIR", &self.dir)
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "http.extraHeader")
            .env(
                "GIT_CONFIG_VALUE_0",
                format!("Authorization: Basic {basic}"),
            )
            .current_dir(&self.dir)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "credential.helper=",
                "-c",
                "protocol.allow=never",
                "-c",
                "protocol.https.allow=always",
                "push",
                "--porcelain",
                remote,
                &format!("{sha}:refs/heads/{branch}"),
            ]);
        let o = c
            .output()
            .map_err(|_| "git could not be started".to_string())?;
        if !o.status.success() {
            return Err("GitHub refused the push".into());
        }
        Ok(())
    }

    fn analysis(self, base_sha: &str, head: String) -> Result<Analysis, String> {
        let names =
            self.git_raw(&["diff", "--no-renames", "--name-only", "-z", base_sha, &head])?;
        if !names.status.success() {
            return Err("git diff failed".into());
        }
        let mut files = Vec::new();
        for raw in names.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            // a name that is not UTF-8 cannot be read
            files.push(match std::str::from_utf8(raw) {
                Ok(path) => (
                    path.to_string(),
                    self.show(base_sha, path),
                    self.show(&head, path),
                ),
                Err(_) => (String::from_utf8_lossy(raw).into_owned(), None, None),
            });
        }
        let num = self.git(&[
            "diff",
            "--no-renames",
            "--numstat",
            base_sha,
            &head,
            "--",
            ".github/workflows",
        ])?;
        let workflow_lines = num
            .lines()
            .map(|l| {
                let mut it = l.split('\t');
                let a: usize = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                let d: usize = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                a + d
            })
            .sum();
        let mut diff = self.git(&[
            "diff",
            "--no-renames",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            base_sha,
            &head,
        ])?;
        if diff.len() > DIFF_MAX {
            let mut cut = DIFF_MAX;
            while !diff.is_char_boundary(cut) {
                cut -= 1;
            }
            diff.truncate(cut);
            diff.push_str("\n[diff cut at 400 kB]\n");
        }
        let _ = std::fs::remove_dir_all(&self.dir);
        Ok(Analysis {
            head_sha: head,
            files,
            diff,
            workflow_lines,
        })
    }
}

pub fn is_sha(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// The trust delta of an analysis.
pub fn delta_of(a: &Analysis) -> Vec<super::delta::Flag> {
    let changes: Vec<super::delta::Change<'_>> = a
        .files
        .iter()
        .map(|(p, o, n)| super::delta::Change {
            path: p,
            old: o.as_deref(),
            new: n.as_deref(),
        })
        .collect();
    super::delta::delta(&changes)
}

/// Paths by whether they are workflow files, for the approve page.
pub fn paths(a: &Analysis) -> BTreeMap<bool, Vec<String>> {
    let mut m: BTreeMap<bool, Vec<String>> = BTreeMap::new();
    for (p, _, _) in &a.files {
        m.entry(!super::delta::is_workflow(p))
            .or_default()
            .push(p.clone());
    }
    m
}
