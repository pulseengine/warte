//! Which repository names a reader may see (REQ-NAMES-001). The owner role
//! sees every name. Anybody else sees a name only when it is on the current
//! list of the organisation's public repositories; every other name, known to
//! warte or not, is [`OTHER`]. This is the only place that decides it.

mod redact;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What stands in for a name the reader may not see.
pub const OTHER: &str = "other repositories";
/// The list is read this often.
pub const READ_EVERY_S: i64 = 3600;
/// A list this old shows no name: a repository may have changed since.
pub const MAX_AGE_S: i64 = 24 * 3600;
/// Listing pages followed; a longer listing is an error, never a part of one.
const MAX_PAGES: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamesConfig {
    /// The organisation whose public repositories may be named.
    pub org: String,
    #[serde(default = "default_api_url")]
    pub api_url: String,
}

fn default_api_url() -> String {
    "https://api.github.com".into()
}

/// The public repositories of one organisation, as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct List {
    pub org: String,
    /// Bare names in lower case, as GitHub compares them.
    pub repos: BTreeSet<String>,
    /// When it was read, Unix seconds.
    pub at: i64,
}

/// The names one reader may see.
#[derive(Debug, Clone)]
pub enum Names {
    All,
    Only {
        list: Arc<List>,
        /// The repository of the agent whose token came with the request.
        own: Option<String>,
    },
}

impl Names {
    /// No list: no name of `org` is shown. The organisation still counts,
    /// since an agent's own repository is one of its repositories.
    pub fn none_of(org: &str) -> Names {
        Names::Only {
            list: Arc::new(List {
                org: org.into(),
                ..Default::default()
            }),
            own: None,
        }
    }

    /// No list and no organisation: no name is shown.
    pub fn none() -> Names {
        Names::none_of("")
    }

    /// The same names and the agent's own repository, bare. `agent` comes
    /// from a verified token, never from what an agent says about itself.
    pub fn and_own(self, agent: &str) -> Names {
        match self {
            Names::All => Names::All,
            Names::Only { list, .. } => Names::Only {
                list,
                own: Some(agent.to_ascii_lowercase()),
            },
        }
    }

    /// Whether `repo` (`name` or `org/name`) may be shown. A bare name is
    /// one of the organisation's; another owner's repository is never listed.
    pub fn shows(&self, repo: &str) -> bool {
        let (list, own) = match self {
            Names::All => return true,
            Names::Only { list, own } => (list, own),
        };
        let name = match repo.split_once('/') {
            Some((org, name)) if org.eq_ignore_ascii_case(&list.org) => name,
            Some(_) => return false,
            None => repo,
        };
        let name = name.to_ascii_lowercase();
        list.repos.contains(&name) || own.as_ref() == Some(&name)
    }

    /// Whether an agent's row may be shown: its own, or one whose name and
    /// repository are both on the list.
    pub fn shows_agent(&self, name: &str, repo: Option<&str>) -> bool {
        let own = match self {
            Names::All => return true,
            Names::Only { own, .. } => own.as_deref(),
        };
        own == Some(name.to_ascii_lowercase().as_str())
            || (self.shows(name) && repo.is_none_or(|r| self.shows(r)))
    }

    /// The name itself, or [`OTHER`].
    pub fn label<'a>(&self, repo: &'a str) -> &'a str {
        if self.shows(repo) {
            repo
        } else {
            OTHER
        }
    }
}

/// The line under a list that leaves rows out for this reader: how many,
/// never which (REQ-NAMES-002). Empty for a whole list.
pub fn left_out(n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    format!(r#"<p class="dim">Public repositories only. Rows left out: {n}.</p>"#)
}

/// The names of one page of `GET /orgs/{org}/repos`, and whether another page
/// may follow. An entry that does not say it is public is left out.
fn page(v: &Value) -> Result<(Vec<String>, bool), String> {
    let list = v.as_array().ok_or("GitHub sent no list")?;
    let names = list
        .iter()
        .filter(|r| r["private"].as_bool() == Some(false))
        .filter(|r| r["visibility"].as_str().is_none_or(|v| v == "public"))
        .filter_map(|r| r["name"].as_str())
        .map(str::to_ascii_lowercase)
        .collect();
    Ok((names, list.len() >= 100))
}

/// The current list, kept in a file so a restart does not lose it.
pub struct Public {
    cfg: NamesConfig,
    file: Option<PathBuf>,
    http: reqwest::Client,
    list: Mutex<Arc<List>>,
}

impl Public {
    pub fn new(cfg: NamesConfig, file: Option<PathBuf>) -> Public {
        let kept = file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice::<List>(&b).ok())
            .filter(|l| l.org == cfg.org)
            .unwrap_or_else(|| List {
                org: cfg.org.clone(),
                ..Default::default()
            });
        Public {
            http: crate::tls::http()
                .timeout(Duration::from_secs(30))
                .user_agent(concat!("warte/", env!("CARGO_PKG_VERSION"), " names"))
                .build()
                .unwrap_or_default(),
            cfg,
            file,
            list: Mutex::new(Arc::new(kept)),
        }
    }

    /// What a reader without the owner role may see now.
    pub fn names(&self, now: i64) -> Names {
        let l = self.list.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // a list from the future (a clock set back) is no better than an old one
        let list = if (0..MAX_AGE_S).contains(&(now - l.at)) {
            l
        } else {
            Arc::new(List {
                org: l.org.clone(),
                ..Default::default()
            })
        };
        Names::Only { list, own: None }
    }

    /// Reads the list without a token, so GitHub itself leaves out every
    /// repository that is not public. A failed read keeps the last good list.
    pub async fn refresh(&self, now: i64) -> Result<usize, String> {
        let mut repos = BTreeSet::new();
        for n in 1.. {
            if n > MAX_PAGES {
                return Err("the listing is longer than warte reads".into());
            }
            let url = format!(
                "{}/orgs/{}/repos?type=public&per_page=100&page={n}",
                self.cfg.api_url.trim_end_matches('/'),
                self.cfg.org
            );
            let r = self
                .http
                .get(url)
                .header("Accept", "application/vnd.github+json")
                .send()
                .await
                .map_err(|e| format!("GitHub not reached: {}", e.without_url()))?;
            if r.status() != reqwest::StatusCode::OK {
                return Err(format!("GitHub answered {}", r.status().as_u16()));
            }
            let v: Value = r.json().await.map_err(|_| "GitHub sent no JSON")?;
            let (names, more) = page(&v)?;
            repos.extend(names);
            if !more {
                break;
            }
        }
        let l = List {
            org: self.cfg.org.clone(),
            repos,
            at: now,
        };
        if let Some(f) = &self.file {
            let tmp = f.with_extension("tmp");
            let kept = serde_json::to_vec(&l)
                .map_err(|e| e.to_string())
                .and_then(|b| std::fs::write(&tmp, b).map_err(|e| e.to_string()))
                .and_then(|()| std::fs::rename(&tmp, f).map_err(|e| e.to_string()));
            if let Err(e) = kept {
                tracing::warn!("names: the list was not kept on disk: {e}");
            }
        }
        let n = l.repos.len();
        *self.list.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(l);
        Ok(n)
    }
}

/// Reads the list at start and then every [`READ_EVERY_S`]; after a failed
/// read again in five minutes.
pub fn spawn(p: Arc<Public>) {
    tokio::spawn(async move {
        loop {
            let wait = match p.refresh(crate::hub::now()).await {
                Ok(_) => READ_EVERY_S,
                Err(e) => {
                    tracing::warn!("names: the public list was not read: {e}");
                    300
                }
            };
            tokio::time::sleep(Duration::from_secs(wait as u64)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000;

    fn only(repos: &[&str]) -> Names {
        Names::Only {
            list: Arc::new(List {
                org: "Example-Org".into(),
                repos: repos.iter().map(|r| r.to_string()).collect(),
                at: NOW,
            }),
            own: None,
        }
    }

    // rivet: verifies REQ-NAMES-001
    #[test]
    fn a_name_off_the_list_reads_like_an_unknown_one() {
        let n = only(&["app"]);
        for shown in ["app", "App", "example-org/app", "EXAMPLE-ORG/APP"] {
            assert_eq!(n.label(shown), shown);
        }
        // private, unknown, another owner's, and shapes that are no name
        for hidden in [
            "secret",
            "example-org/secret",
            "nope",
            "someone/app",
            "example-org/app/x",
            "/app",
            "",
            " app",
        ] {
            assert_eq!(n.label(hidden), OTHER, "{hidden:?}");
        }
        assert_eq!(Names::All.label("secret"), "secret");
        assert_eq!(Names::none().label("app"), OTHER);
        assert_eq!(Names::none().label("/"), OTHER);
    }

    // rivet: verifies REQ-NAMES-001
    #[test]
    fn a_missing_or_old_list_shows_no_name() {
        let cfg = NamesConfig {
            org: "example-org".into(),
            api_url: default_api_url(),
        };
        let p = Public::new(cfg, None);
        assert!(!p.names(NOW).shows("app"), "never read");
        // an agent knows its own repository by either form, list or no list
        for n in [p.names(NOW), Names::none_of("Example-Org")] {
            let own = n.and_own("app");
            assert!(own.shows("app") && own.shows("example-org/app"));
            assert!(!own.shows("someone/app") && !own.shows("other"));
        }
        *p.list.lock().unwrap() = Arc::new(List {
            org: "example-org".into(),
            repos: ["app".to_string()].into(),
            at: NOW,
        });
        assert!(p.names(NOW).shows("app"));
        assert!(p.names(NOW + MAX_AGE_S - 1).shows("app"));
        assert!(!p.names(NOW + MAX_AGE_S).shows("app"), "a day old");
        assert!(!p.names(NOW - 1).shows("app"), "read in the future");
    }

    // rivet: verifies REQ-NAMES-001
    #[test]
    fn only_an_entry_that_says_public_is_listed() {
        let v = json!([
            {"name": "App", "private": false, "visibility": "public"},
            {"name": "old", "private": false, "archived": true},
            {"name": "secret", "private": true},
            {"name": "inner", "private": false, "visibility": "internal"},
            {"name": "silent"},
            {"private": false}
        ]);
        let (names, more) = page(&v).unwrap();
        assert_eq!(names, ["app", "old"]);
        assert!(!more);
        assert!(page(&json!({"message": "Not Found"})).is_err());
    }
}
