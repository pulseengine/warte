//! Done is held on the server for 10 s (REQ-OWNERACT-027): the press is sent
//! at once and waits here, so a reload shows the countdown again and closing
//! the page loses nothing. It is passed on exactly once, by the page when its
//! countdown ends or by warte's own timer shortly after. In memory only: a
//! restart within those seconds leaves the item open.

use super::Done;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// How long the owner can undo.
pub const HOLD_S: i64 = 10;
/// warte passes it on by itself this long after the hold ends.
pub const GRACE_S: i64 = 2;
/// How long a passed-on Done is remembered, so a late page is told it worked.
const KEEP_S: i64 = 3600;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Held,
    Sent,
}

struct Entry {
    agent_row: String,
    done: Done,
    due: i64,
    seq: u64,
    state: State,
}

/// What asking to pass one on comes to.
pub enum Take {
    /// Store it now; the caller is the only one told so.
    Store(String, Done),
    /// Already passed on.
    Sent(Done),
    /// Another press than the one named counts.
    Other,
    /// Nothing is held for this id.
    None,
}

#[derive(Default)]
pub struct Book {
    inner: Mutex<(u64, BTreeMap<String, Entry>)>,
    /// Taken while one is taken and stored, so a second caller hears "passed
    /// on" only once it is stored.
    pub storing: tokio::sync::Mutex<()>,
}

impl Book {
    fn lock(&self) -> std::sync::MutexGuard<'_, (u64, BTreeMap<String, Entry>)> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hold this Done. The returned number names this press: the timer of an
    /// earlier, undone press must not pass on a later one. It starts from the
    /// clock, so a number from before a restart never names a press after it.
    /// None when it was already passed on.
    pub fn hold(&self, agent_row: String, done: Done, now: i64) -> Option<u64> {
        let mut g = self.lock();
        g.1.retain(|_, e| now - e.due < KEEP_S);
        if g.1.get(&done.id).is_some_and(|e| e.state == State::Sent) {
            return None;
        }
        g.0 = (g.0 + 1).max(now.max(0) as u64 * 1000);
        let seq = g.0;
        let id = done.id.clone();
        g.1.insert(
            id,
            Entry {
                agent_row,
                done,
                due: now + HOLD_S,
                seq,
                state: State::Held,
            },
        );
        Some(seq)
    }

    /// Take it to store; `seq` limits it to one press.
    pub fn take(&self, id: &str, seq: Option<u64>) -> Take {
        let mut g = self.lock();
        match g.1.get_mut(id) {
            Some(e) if seq.is_some_and(|s| s != e.seq) => Take::Other,
            Some(e) if e.state == State::Held => {
                e.state = State::Sent;
                Take::Store(e.agent_row.clone(), e.done.clone())
            }
            Some(e) => Take::Sent(e.done.clone()),
            None => Take::None,
        }
    }

    /// Storing failed, or the item was no longer open: nothing is held.
    pub fn forget(&self, id: &str) {
        self.lock().1.remove(id);
    }

    /// Undo this press: true when it was still held, and now is not. None when
    /// a later press counts, which an old page must not take back.
    pub fn undo(&self, id: &str, seq: Option<u64>) -> Option<bool> {
        let mut g = self.lock();
        match g.1.get(id) {
            Some(e) if seq.is_some_and(|s| s != e.seq) => None,
            Some(e) if e.state == State::Held => {
                g.1.remove(id);
                Some(true)
            }
            _ => Some(false),
        }
    }

    /// What the page shows: id, seconds left, whether it did not work, and the
    /// press.
    pub fn held(&self, now: i64) -> Vec<(String, i64, bool, u64)> {
        self.lock()
            .1
            .iter()
            .filter(|(_, e)| e.state == State::Held)
            .map(|(id, e)| {
                (
                    id.clone(),
                    (e.due - now).clamp(0, HOLD_S),
                    e.done.outcome.is_some(),
                    e.seq,
                )
            })
            .collect()
    }
}

/// The My actions page with each held item marked on its card, so its script
/// carries on the countdown after a reload.
pub fn mark(html: &str, held: &[(String, i64, bool, u64)]) -> String {
    held.iter()
        .fold(html.to_string(), |h, (id, left, failed, seq)| {
            let at = format!(r#" data-id="{}""#, crate::dashboard::fleet::esc(id));
            let outcome = if *failed { "failed" } else { "done" };
            h.replacen(
                &at,
                &format!(r#"{at} data-held="{left}" data-seq="{seq}" data-outcome="{outcome}""#),
                1,
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owneractions::{Outcome, ResolvedBy};

    fn done(id: &str, failed: bool) -> Done {
        Done {
            schema_version: 1,
            id: id.into(),
            resolved_by: ResolvedBy::Owner,
            at: "2026-12-19T08:00:00Z".into(),
            reason: None,
            outcome: failed.then_some(Outcome::Failed),
            note: Some("what happened".into()),
        }
    }

    // rivet: verifies REQ-OWNERACT-027
    #[test]
    fn a_held_done_is_passed_on_once_and_an_undone_press_never() {
        let b = Book::default();
        let first = b.hold("r1".into(), done("i1", false), 100).unwrap();
        assert_eq!(b.held(104), vec![("i1".to_string(), 6, false, first)]);
        assert_eq!(b.undo("i1", Some(first)), Some(true));
        assert!(b.held(104).is_empty());
        assert_eq!(
            b.undo("i1", Some(first)),
            Some(false),
            "nothing left to undo"
        );
        // pressed again: the first press's timer passes nothing on
        let second = b.hold("r1".into(), done("i1", true), 105).unwrap();
        assert!(matches!(b.take("i1", Some(first)), Take::Other));
        assert_eq!(b.undo("i1", Some(first)), None, "an old page's Undo");
        assert_eq!(b.held(105), vec![("i1".to_string(), 10, true, second)]);
        let Take::Store(row, d) = b.take("i1", None) else {
            panic!("the page passes it on");
        };
        assert_eq!(
            (row.as_str(), d.note.as_deref()),
            ("r1", Some("what happened"))
        );
        // warte's own timer, an Undo and a second press come too late
        assert!(matches!(b.take("i1", Some(second)), Take::Sent(_)));
        assert_eq!(b.undo("i1", Some(second)), Some(false));
        assert!(b.hold("r1".into(), done("i1", false), 116).is_none());
        // storing failed: it can be pressed again
        b.forget("i1");
        assert!(b.hold("r1".into(), done("i1", false), 117).is_some());
        // after a restart no new press gets an old number
        let after = Book::default().hold("r1".into(), done("i1", false), 118);
        assert!(after.unwrap() > second);
    }

    // rivet: verifies REQ-OWNERACT-027
    #[test]
    fn the_page_marks_only_the_held_card() {
        let html = r#"<li class="owner-action p4" data-id="i1"></li><li class="owner-action p4" data-id="i2"></li>"#;
        assert_eq!(
            mark(html, &[("i2".into(), 7, true, 42)]),
            r#"<li class="owner-action p4" data-id="i1"></li><li class="owner-action p4" data-id="i2" data-held="7" data-seq="42" data-outcome="failed"></li>"#
        );
        assert_eq!(mark(html, &[]), html);
    }
}
