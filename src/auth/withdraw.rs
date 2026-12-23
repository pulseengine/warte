//! Withdrawing the tokens of one agent (REQ-TOKREVOKE-001).
//!
//! A withdrawal names an agent and a moment: every token of that agent issued
//! up to and including that second is refused. The list is a file beside the
//! database that only ever grows, read again whenever it changes, so
//! `warte token revoke` takes effect without a restart. A list that cannot be
//! read refuses every agent token.

use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The first line; a file without it (an empty one too) is not a list.
const HEAD: &str = "warte-withdrawn 1";
/// A database unused for this long may be an older copy.
pub const GAP_S: i64 = 900;
/// How often a running server notes that this database is in use.
const TICK_S: u64 = 300;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Withdrawal {
    pub agent: String,
    /// Unix second; tokens issued in it are refused too
    pub at: i64,
    pub by: String,
}

/// Where the list of `config` lives.
pub fn file(config: &crate::Config) -> PathBuf {
    config.db_path.with_file_name("token-withdrawn")
}

/// Every withdrawal in the list, oldest first.
pub fn read(path: &Path) -> anyhow::Result<Vec<Withdrawal>> {
    let text = std::fs::read_to_string(path).context("reading the withdrawal list")?;
    anyhow::ensure!(text.ends_with('\n'), "the withdrawal list is cut off");
    let mut lines = text.lines();
    anyhow::ensure!(
        lines.next() == Some(HEAD),
        "this is not a withdrawal list warte knows"
    );
    lines
        .map(|l| serde_json::from_str(l).context("a line of the withdrawal list is damaged"))
        .collect()
}

/// Add `new` to the list in one write; an unreadable list is left alone.
fn append(path: &Path, owner_of: &Path, new: &[Withdrawal]) -> anyhow::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.append(true);
    let mut text = String::new();
    if path.exists() {
        read(path)?;
    } else {
        opts.create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        text = format!("{HEAD}\n");
    }
    for w in new {
        text += &serde_json::to_string(w)?;
        text.push('\n');
    }
    let mut f = opts.open(path).context("opening the withdrawal list")?;
    plain(path, &f)?;
    same_owner(&f, owner_of)?;
    let before = f.metadata()?.len();
    let r = f.write_all(text.as_bytes()).and_then(|_| f.sync_all());
    if r.is_err() {
        // a full disk must not leave half a line, which would refuse everyone
        let _ = f.set_len(before);
    }
    r.context("writing the withdrawal list")
}

/// The file just opened is the list itself, no link to another file: root
/// may be the one writing and giving it away.
#[cfg(unix)]
fn plain(path: &Path, f: &std::fs::File) -> anyhow::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let (open, named) = (f.metadata()?, std::fs::symlink_metadata(path)?);
    anyhow::ensure!(
        open.is_file()
            && open.nlink() == 1
            && (open.dev(), open.ino()) == (named.dev(), named.ino()),
        "the withdrawal list is a link or no plain file"
    );
    Ok(())
}
#[cfg(not(unix))]
fn plain(_: &Path, _: &std::fs::File) -> anyhow::Result<()> {
    Ok(())
}

/// An operator running as root must not leave a list the server cannot read:
/// the list belongs to whoever owns the database.
#[cfg(unix)]
fn same_owner(f: &std::fs::File, owner_of: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::MetadataExt;
    // no database: the directory's owner, who runs the server
    let want = std::fs::metadata(owner_of)
        .or_else(|_| std::fs::metadata(owner_of.parent().unwrap_or(Path::new("/"))))?;
    let have = f.metadata()?;
    if have.uid() != want.uid() {
        std::os::unix::fs::fchown(f, Some(want.uid()), Some(want.gid()))
            .context("giving the withdrawal list to the server's user")?;
    }
    Ok(())
}
#[cfg(not(unix))]
fn same_owner(_: &std::fs::File, _: &Path) -> anyhow::Result<()> {
    Ok(())
}

/// The list as the server checks it.
pub struct Withdrawn {
    path: PathBuf,
    read: Mutex<Option<(Stamp, HashMap<String, i64>)>>,
}

type Stamp = (u64, std::time::SystemTime);

impl Withdrawn {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            read: Mutex::new(None),
        }
    }

    /// Is a token of `agent` issued at `issued_at` withdrawn? An error means
    /// the list cannot be read, and then no token counts.
    pub fn covers(&self, agent: &str, issued_at: i64) -> anyhow::Result<bool> {
        let mut g = self.read.lock().unwrap_or_else(|e| e.into_inner());
        let m = std::fs::metadata(&self.path).context("the withdrawal list is missing")?;
        let stamp = (m.len(), m.modified()?);
        if g.as_ref().is_none_or(|(s, _)| *s != stamp) {
            // what this server has seen withdrawn stays so, also when an older
            // list takes the place of the one it read
            let mut by_agent = g.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
            for w in read(&self.path)? {
                let at = by_agent.entry(w.agent).or_insert(w.at);
                *at = (*at).max(w.at);
            }
            *g = Some((stamp, by_agent));
        }
        Ok(g.as_ref()
            .and_then(|(_, l)| l.get(agent))
            .is_some_and(|at| issued_at <= *at))
    }
}

/// Withdraw every token of `agent` issued until now. This is all the server
/// needs, so it works with a damaged database too. The list must be there: a
/// server makes it at its start, and without one this is not its database.
pub fn list(config: &crate::Config, agent: &str, by: &str, now: i64) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(!agent.trim().is_empty(), "agent id is empty");
    let path = std::path::absolute(file(config))?;
    anyhow::ensure!(
        path.symlink_metadata().is_ok(),
        "nothing is withdrawn: no list at {}. Is this the server's config and directory, \
         and did it start with this version?",
        path.display()
    );
    let w = Withdrawal {
        agent: agent.into(),
        at: now,
        by: by.into(),
    };
    append(&path, &config.db_path, &[w])?;
    Ok(path)
}

/// The rest, after [`list`]: the record, and the GitHub tokens warte handed
/// out to that agent (REQ-GHTOKEN-012). `true` when the agent has
/// repositories, so that the server's next sweep ends them on GitHub.
pub async fn follow_up(
    db: &crate::db::Database,
    agent: &str,
    by: &str,
    now: i64,
) -> anyhow::Result<bool> {
    let w = Withdrawal {
        agent: agent.into(),
        at: now,
        by: by.into(),
    };
    record(db, &w).await?;
    // read after the list is written: a GitHub token issued later than this
    // is only handed out after another look at the list
    let dropped = chrono::Utc::now().timestamp_millis().max(now * 1000 + 999);
    crate::ghtoken::Store::new(db.pool().clone())
        .drop_tokens(agent, dropped)
        .await
        .map_err(anyhow::Error::msg)
}

/// What the operator should know about this database and this name.
pub async fn doubts(
    db: &crate::db::Database,
    agent: &str,
    now: i64,
) -> anyhow::Result<Vec<String>> {
    let mut said = vec![];
    let alive = alive_at(db).await?;
    if alive.is_none_or(|at| now - at > GAP_S) {
        said.push(
            "no server has used this database in the last 15 minutes: is it the running one's?"
                .into(),
        );
    }
    let names: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT name FROM agents WHERE lower(name) = lower(?)")
            .bind(agent.trim())
            .fetch_all(db.pool())
            .await?;
    if !names.iter().any(|n| n == agent) {
        said.push(match names.is_empty() {
            true => format!("no agent is registered as {agent}; a job's token may still name it"),
            false => format!(
                "no agent is registered as {agent}, but as {}: names must match exactly",
                names.join(", ")
            ),
        });
    }
    Ok(said)
}

async fn alive_at(db: &crate::db::Database) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar("SELECT alive_at FROM token_clock WHERE id = 1")
        .fetch_optional(db.pool())
        .await
}

async fn record(db: &crate::db::Database, w: &Withdrawal) -> sqlx::Result<()> {
    sqlx::query("INSERT OR IGNORE INTO token_withdrawals (agent, at, by_whom) VALUES (?, ?, ?)")
        .bind(&w.agent)
        .bind(w.at)
        .bind(&w.by)
        .execute(db.pool())
        .await
        .map(|_| ())
}

/// A server starts with a list, an empty one the first time: from then on a
/// missing list is one that was lost.
pub fn create(config: &crate::Config) -> anyhow::Result<()> {
    let path = file(config);
    if path.exists() {
        return Ok(());
    }
    append(&path, &config.db_path, &[])
}

/// At the start: compare the list with the database's record, put back what
/// either is missing, and say when one of them may be an older copy.
pub async fn check(
    config: &crate::Config,
    db: &crate::db::Database,
    now: i64,
) -> anyhow::Result<Vec<String>> {
    let path = file(config);
    let mut said = Vec::new();
    let recorded: Vec<Withdrawal> = sqlx::query_as::<_, (String, i64, String)>(
        "SELECT agent, at, by_whom FROM token_withdrawals ORDER BY at, agent",
    )
    .fetch_all(db.pool())
    .await?
    .into_iter()
    .map(|(agent, at, by)| Withdrawal { agent, at, by })
    .collect();
    let alive = alive_at(db).await?;
    if !path.exists() {
        create(config)?;
        if alive.is_some() {
            said.push(
                "the withdrawal list was gone: a new one holds what the database knows".into(),
            );
        }
    }
    match read(&path) {
        Err(e) => said.push(format!(
            "no agent token is accepted: {e:#}. Repair or restore the file token-withdrawn beside the database"
        )),
        Ok(listed) => {
            let has = |l: &[Withdrawal], w: &Withdrawal| {
                l.iter().any(|x| x.agent == w.agent && x.at == w.at)
            };
            let gone: Vec<_> = recorded.iter().filter(|w| !has(&listed, w)).cloned().collect();
            if !gone.is_empty() {
                append(&path, &config.db_path, &gone)?;
                said.push(format!(
                    "the withdrawal list was older than the database: {} put back",
                    gone.len()
                ));
            }
            let mut unrecorded = 0;
            for w in listed.iter().filter(|w| !has(&recorded, w)) {
                record(db, w).await?;
                unrecorded += 1;
            }
            if unrecorded > 0 {
                said.push(format!(
                    "the database was older than the withdrawal list: {unrecorded} recorded again"
                ));
            }
        }
    }
    if let Some(at) = alive.filter(|at| now - at > GAP_S) {
        said.push(format!(
            "the database was last in use at {}: if it is a restored copy, withdraw again what was withdrawn since (warte token revoke)",
            chrono::DateTime::from_timestamp(at, 0).unwrap_or_default().format("%Y-%m-%d %H:%M UTC")
        ));
    }
    alive_now(db, now).await?;
    for s in &said {
        tracing::warn!("tokens: {s}");
    }
    Ok(said)
}

async fn alive_now(db: &crate::db::Database, now: i64) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO token_clock (id, alive_at) VALUES (1, ?) \
         ON CONFLICT(id) DO UPDATE SET alive_at = excluded.alive_at",
    )
    .bind(now)
    .execute(db.pool())
    .await
    .map(|_| ())
}

/// Note every ten minutes that this database is the one in use.
pub fn spawn(db: crate::db::Database) {
    tokio::spawn(async move {
        let mut t = tokio::time::interval(std::time::Duration::from_secs(TICK_S));
        loop {
            t.tick().await;
            if let Err(e) = alive_now(&db, chrono::Utc::now().timestamp()).await {
                tracing::warn!("tokens: {e}");
            }
        }
    });
}

/// A token minted in the second of a withdrawal would be refused, so wait
/// that second out; a withdrawal further ahead means the clock went back.
pub(super) fn wait_past(path: &Path, agent: &str) -> anyhow::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let Some(at) = read(path)?
        .into_iter()
        .filter(|w| w.agent == agent)
        .map(|w| w.at)
        .max()
    else {
        return Ok(());
    };
    let now = chrono::Utc::now();
    anyhow::ensure!(
        at <= now.timestamp() + 2,
        "the last withdrawal for this agent lies in the future: check this machine's clock"
    );
    let left = (at + 1) * 1000 - now.timestamp_millis();
    if left > 0 {
        std::thread::sleep(std::time::Duration::from_millis(left as u64));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(agent: &str, at: i64) -> Withdrawal {
        Withdrawal {
            agent: agent.into(),
            at,
            by: "example-user".into(),
        }
    }

    // rivet: verifies REQ-TOKREVOKE-001
    #[test]
    fn a_withdrawal_covers_its_own_second_and_no_later_one_and_no_other_agent() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("token-withdrawn");
        append(&p, d.path(), &[w("a", 100), w("a", 50)]).unwrap();
        let l = Withdrawn::new(p.clone());
        assert!(l.covers("a", 99).unwrap());
        assert!(l.covers("a", 100).unwrap(), "the same second");
        assert!(!l.covers("a", 101).unwrap());
        assert!(!l.covers("b", 1).unwrap());
        // a later withdrawal is seen without a restart
        append(&p, d.path(), &[w("b", 7)]).unwrap();
        assert!(l.covers("b", 7).unwrap());
    }

    // rivet: verifies REQ-TOKREVOKE-001
    #[test]
    fn a_list_that_cannot_be_read_is_an_error_and_is_never_written_over() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("token-withdrawn");
        assert!(Withdrawn::new(p.clone()).covers("a", 1).is_err(), "missing");
        append(&p, d.path(), &[w("a", 100)]).unwrap();
        let l = Withdrawn::new(p.clone());
        assert!(!l.covers("b", 1).unwrap());
        let good = std::fs::read_to_string(&p).unwrap();
        for bad in ["", "x\n", good.trim_end(), &format!("{good}{{\"agent\":\n")] {
            std::fs::write(&p, bad).unwrap();
            assert!(l.covers("b", 1).is_err(), "{bad:?}");
            assert!(append(&p, d.path(), &[w("c", 1)]).is_err());
            assert_eq!(std::fs::read_to_string(&p).unwrap(), bad);
        }
        std::fs::write(&p, &good).unwrap();
        assert!(l.covers("a", 100).unwrap(), "repaired: works again");
        // planted: a link in its place, which root would write through
        #[cfg(unix)]
        for hard in [true, false] {
            let other = d.path().join(format!("other-{hard}"));
            std::fs::write(&other, &good).unwrap();
            std::fs::remove_file(&p).unwrap();
            match hard {
                true => std::fs::hard_link(&other, &p).unwrap(),
                false => std::os::unix::fs::symlink(&other, &p).unwrap(),
            }
            assert!(append(&p, d.path(), &[w("c", 1)]).is_err());
            assert_eq!(std::fs::read_to_string(&other).unwrap(), good);
        }
    }
}
