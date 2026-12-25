//! The open decisions by project or by time (REQ-DECIDE-013). The cards are
//! the ones [`super::page`] renders; a script only moves them into groups,
//! before the focus script runs, so "2 of 5" follows the order on screen.
//! Without the script every card shows in one list, as before.

use super::{epoch, Board};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Projects one login may star.
pub const MAX_STARS: i64 = 100;
pub const PROJECT_MAX: usize = 200;

/// What the overview knows besides the decisions themselves.
#[derive(Debug, Clone, Default)]
pub struct Overview {
    /// The projects this login starred.
    pub stars: BTreeSet<String>,
    /// The shared goal; nothing shows until one is confirmed.
    pub goal: Option<String>,
    /// Project -> its next visible step.
    pub next: BTreeMap<String, String>,
}

/// The project a decision belongs to: its repository, else its agent.
pub fn project(n: &Value) -> &str {
    ["repo", "agent"]
        .iter()
        .find_map(|k| n[*k].as_str().filter(|s| !s.is_empty()))
        .unwrap_or("other")
}

pub fn valid_project(p: &str) -> bool {
    !p.is_empty() && p.len() <= PROJECT_MAX && !p.chars().any(char::is_control)
}

/// One finished decision, read-only.
fn past(n: &Value, at: &str, what: &str, rest: &[String], now_s: i64) -> String {
    let esc = crate::dashboard::fleet::esc;
    let rest: String = rest
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| format!("<p>{}</p>", esc(s)))
        .collect();
    format!(
        r#"<details class="bd-past" data-project="{}" data-t="{}"><summary><b>{}</b> <span class="dim">{} · {}</span></summary>{rest}</details>"#,
        esc(project(n)),
        epoch(at).unwrap_or(0),
        esc(n["title"].as_str().unwrap_or("")),
        esc(what),
        super::ago(at, now_s),
    )
}

/// The goal line, and what the script arranges besides the cards.
pub fn html(b: &Board) -> String {
    let esc = crate::dashboard::fleet::esc;
    let o = b.overview;
    let goal = o
        .goal
        .as_deref()
        .map(|g| format!(r#"<p class="bd-goal"><b>Shared goal</b> {}</p>"#, esc(g)))
        .unwrap_or_default();
    let names: BTreeSet<&str> = o
        .stars
        .iter()
        .chain(o.next.keys())
        .map(String::as_str)
        .collect();
    let projects: String = names
        .into_iter()
        .map(|p| {
            format!(
                r#"<i data-project="{}" data-star="{}" data-next="{}"></i>"#,
                esc(p),
                u8::from(o.stars.contains(p)),
                esc(o.next.get(p).map_or("", String::as_str)),
            )
        })
        .collect();
    let answered: String = b
        .answered
        .iter()
        .map(|a| {
            let (n, v) = (&a.notice, &a.answer);
            let id = v["option_id"].as_str().unwrap_or("");
            let label = n["options"]
                .as_array()
                .and_then(|o| o.iter().find(|x| x["id"] == id))
                .and_then(|x| x["label"].as_str())
                .unwrap_or(id);
            let note = v["note"].as_str().filter(|s| !s.is_empty());
            let r = &v["reading"];
            let read = match (r["active_s"].as_f64(), r["expected_s"].as_f64()) {
                (Some(a), Some(e)) => {
                    format!("Read in {a:.0} s; reading it takes about {e:.0} s.")
                }
                _ => String::new(),
            };
            past(
                n,
                v["answered_at"].as_str().unwrap_or(""),
                &format!("you answered: {label}"),
                &[
                    n["question"].as_str().unwrap_or("").to_string(),
                    note.map(|s| format!("Your note: {s}")).unwrap_or_default(),
                    read,
                ],
                b.now_s,
            )
        })
        .collect();
    let closed: String = b
        .closed
        .iter()
        .map(|c| {
            let q = c.notice["question"].as_str().unwrap_or("").to_string();
            past(&c.notice, &c.at, &c.why, &[q], b.now_s)
        })
        .collect();
    format!(r#"{goal}<div class="bd-data" hidden>{projects}{answered}{closed}</div>"#)
}

/// `__ROOT__` is the id of the Decisions view's own element.
const JS: &str = r##"(function () {
  var root = document.getElementById("__ROOT__"), data = root && root.querySelector(".bd-data");
  if (!data) return;
  var KEY = "warte.board.view", DAY = 86400, board = null;
  var pasts = Array.prototype.slice.call(data.querySelectorAll(".bd-past")), info = {};
  data.querySelectorAll("i[data-project]").forEach(function (i) {
    info["p:" + i.dataset.project] = {name: i.dataset.project, star: i.dataset.star === "1", next: i.dataset.next};
  });
  function cards() { return Array.prototype.slice.call(root.querySelectorAll(".decision")); }
  if (!cards().length && !pasts.length && !Object.keys(info).length) return;
  function el(tag, cls, text) { var e = document.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; }
  function of(p) { return info["p:" + p] || (info["p:" + p] = {name: p, star: false, next: ""}); }
  function colour(p) { var h = 0; for (var i = 0; i < p.length; i++) h = (h * 31 + p.charCodeAt(i)) % 360; return "hsl(" + h + " 70% 62%)"; }
  function urgent(c) { return c.classList.contains("urgent"); }
  // while one item is open nothing around it moves: `f` runs on the way back
  function inList(f) {
    var one = root.closest('[data-fx="focus"]');
    if (!one) { f(); return; }
    var o = new MutationObserver(function () { if (one.dataset.fx !== "focus") { o.disconnect(); f(); } });
    o.observe(one, {attributes: true, attributeFilter: ["data-fx"]});
  }
  var view = "projects";
  try { if (localStorage.getItem(KEY) === "timeline") view = "timeline"; } catch (e) {}

  function group(name, cls) {
    var g = el("section", "bd-group" + (cls ? " " + cls : "")), h = el("div", "bd-head");
    h.appendChild(el("h4", "", name));
    h.appendChild(el("span", "bd-n"));
    g.appendChild(h);
    return g;
  }
  function star(g, p) {
    var b = el("button", "bd-star", p.star ? "★" : "☆"), say = el("span", "dim");
    b.type = "button";
    b.setAttribute("aria-pressed", String(p.star));
    b.setAttribute("aria-label", "Star " + p.name);
    say.setAttribute("role", "status");
    b.addEventListener("click", function () {
      b.disabled = true;
      fetch("api/decisions/star", {method: "POST", headers: {"Content-Type": "application/json", "X-Warte-CSRF": root.dataset.csrf}, body: JSON.stringify({project: p.name, on: !p.star})})
        .then(function (r) { if (!r.ok) return r.text().then(function (t) { throw new Error(t); }); p.star = !p.star; inList(arrange); })
        .catch(function (e) { b.disabled = false; say.textContent = "not saved: " + e.message; });
    });
    g.firstChild.insertBefore(b, g.firstChild.firstChild);
    g.firstChild.appendChild(say);
  }
  function projects(open) {
    open.forEach(function (c) { of(c.dataset.project); });
    var all = Object.keys(info).map(function (k) {
      var p = info[k], mine = open.filter(function (c) { return c.dataset.project === p.name; });
      return {p: p, mine: mine, urgent: mine.some(urgent)};
    }).filter(function (x) { return x.mine.length || x.p.star || x.p.next; });
    all.sort(function (a, b) { return b.urgent - a.urgent || b.p.star - a.p.star || !!b.mine.length - !!a.mine.length || a.p.name.localeCompare(b.p.name); });
    all.forEach(function (x) {
      var g = group(x.p.name, x.p.star ? "starred" : "");
      g.style.setProperty("--bd", colour(x.p.name));
      star(g, x.p);
      if (x.p.next) g.appendChild(el("p", "bd-next", "Next step: " + x.p.next));
      x.mine.forEach(function (c) { g.appendChild(c); });
      var done = pasts.filter(function (d) { return d.dataset.project === x.p.name; });
      if (done.length) {
        var d = el("details", "bd-done");
        d.appendChild(el("summary", "", "done (" + done.length + ")"));
        done.forEach(function (y) { d.appendChild(y); });
        g.appendChild(d);
      }
      board.appendChild(g);
    });
  }
  function timeline(open) {
    var now = Date.now() / 1000, today = new Date(); today.setHours(0, 0, 0, 0); today = today / 1000;
    var bands = [["Urgent", "bd-urgent"], ["Today", ""], ["This week", ""], ["Older: check they still apply", "bd-old"]].map(function (b) { return {name: b[0], cls: b[1], items: []}; });
    function t(x) { return Number(x.dataset.asked || x.dataset.t) || 0; }
    open.concat(pasts).forEach(function (x) {
      bands[urgent(x) ? 0 : t(x) >= today ? 1 : now - t(x) <= 7 * DAY ? 2 : 3].items.push(x);
    });
    bands.forEach(function (b) {
      if (!b.items.length) return;
      var g = group(b.name, b.cls);
      b.items.sort(function (x, y) { return t(y) - t(x); }).forEach(function (x) {
        x.style.setProperty("--bd", colour(x.dataset.project));
        g.appendChild(x);
      });
      board.appendChild(g);
    });
  }
  // only on a change: each write is a mutation the observers see
  function counts() {
    if (!board) return;
    board.querySelectorAll(".bd-group").forEach(function (g) {
      var n = g.querySelectorAll(".decision:not(.done)").length, e = g.querySelector(".bd-n"), s = n ? n + " waiting" : "nothing waits";
      if (e.textContent !== s) e.textContent = s;
    });
  }
  function arrange() {
    var open = cards(), old = board;
    board = el("div", "bd-board");
    board.dataset.view = view;
    (view === "timeline" ? timeline : projects)(open);
    if (old) old.replaceWith(board); else bar.after(board);
    bar.querySelectorAll("button").forEach(function (b) { b.setAttribute("aria-pressed", String(b.dataset.view === view)); });
    counts();
  }
  var bar = el("div", "bd-bar");
  bar.setAttribute("role", "group");
  bar.setAttribute("aria-label", "Arrange decisions");
  [["projects", "Projects"], ["timeline", "Timeline"]].forEach(function (v) {
    var b = el("button", "btn-small", v[1]);
    b.type = "button"; b.dataset.view = v[0];
    b.addEventListener("click", function () {
      view = v[0];
      try { localStorage.setItem(KEY, view); } catch (e) {}
      arrange();
    });
    bar.appendChild(b);
  });
  data.after(bar);
  arrange();
  new MutationObserver(counts).observe(root, {childList: true, subtree: true, attributes: true, attributeFilter: ["class"]});
})();"##;

pub fn js(root: &str) -> String {
    JS.replace("__ROOT__", root)
}

/// The projects this login starred.
pub async fn stars(pool: &sqlx::SqlitePool, login: &str) -> Result<BTreeSet<String>, sqlx::Error> {
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT project FROM decision_stars WHERE login = ?")
            .bind(login)
            .fetch_all(pool)
            .await?;
    Ok(rows.into_iter().collect())
}

/// Star or unstar a project; false when the login is at [`MAX_STARS`].
pub async fn set_star(
    pool: &sqlx::SqlitePool,
    login: &str,
    project: &str,
    on: bool,
    now: i64,
) -> Result<bool, sqlx::Error> {
    if !on {
        sqlx::query("DELETE FROM decision_stars WHERE login = ? AND project = ?")
            .bind(login)
            .bind(project)
            .execute(pool)
            .await?;
        return Ok(true);
    }
    let r = sqlx::query(
        "INSERT INTO decision_stars (login, project, starred_at) SELECT ?1, ?2, ?3 \
         WHERE (SELECT COUNT(*) FROM decision_stars WHERE login = ?1 AND project <> ?2) < ?4 \
         ON CONFLICT(login, project) DO NOTHING",
    )
    .bind(login)
    .bind(project)
    .bind(now)
    .bind(MAX_STARS)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0 || stars(pool, login).await?.contains(project))
}
