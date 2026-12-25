//! The calmer list and the focus page (REQ-DECIDE-012): one line per open
//! decision or chore, and one item at a time in large type. The focus page is
//! the card itself with everything around it hidden, never a second
//! rendering, so the note, the reading record, the result form and the
//! countdown stay one thing. Without the script every card shows in full.

/// The tick "I've read this" that unlocks the answers. `false` takes it away:
/// the answers are then open from the start.
const READ_TICK: bool = true;

/// `__ROOT__` is the id of the view's outermost element.
const JS: &str = r##"(function () {
  var root = document.getElementById("__ROOT__");
  if (!root) return;
  var TICK = __TICK__, CARD = ".decision, li.owner-action", KEY = "warte.focus.__ROOT__";
  function el(tag, cls, text) { var e = document.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; }
  function btn(text, cls, f) { var b = el("button", "btn-small " + cls, text); b.type = "button"; b.addEventListener("click", f); return b; }
  function decision(c) { return c.classList.contains("decision"); }
  function title(c) { return c.querySelector(".d-title, .oa-title"); }
  function id(c) { return c.dataset.notice || c.dataset.id || (title(c) || c).textContent; }
  function scope(c) { return c.closest(".decisions, .oa-panel") || root; }
  // what waits beside this one, in the order of the list
  function pile(c) { return within(scope(c)); }
  function within(s) {
    var phone = root.classList.contains("phone-only");
    return Array.prototype.filter.call(s.querySelectorAll(CARD), function (x) {
      return !x.matches(".done, .oa-stub") && !(phone && x.classList.contains("computer"));
    });
  }
  function minutes(s) { var m = Math.max(1, Math.round(s / 60)); return m === 1 ? "1 minute" : m + " minutes"; }
  var cur = null, at = 0, bar = null, folds = [];

  function clear() {
    root.querySelectorAll("[data-fx-off]").forEach(function (x) { x.removeAttribute("data-fx-off"); });
    if (bar) { bar.remove(); bar = null; }
    if (cur) {
      cur.removeAttribute("data-fx-on");
      cur.querySelectorAll("details.d-more").forEach(function (d) { d.open = false; });
    }
    folds.forEach(function (d) { d.open = false; });
    folds = [];
    cur = null;
  }
  function list() {
    var was = cur;
    clear();
    root.dataset.fx = "list";
    try { sessionStorage.removeItem(KEY); } catch (e) {}
    var b = was && root.contains(was) && was.querySelector(".fx-open");
    if (b) { b.focus({preventScroll: true}); (was.getClientRects().length ? was : was.closest("details") || was).scrollIntoView({block: "center"}); }
  }
  function step(n) {
    if (!cur) return;
    var p = pile(cur), i = p.indexOf(cur), to = i < 0 ? p[n > 0 ? Math.min(at, p.length - 1) : at - 1] : p[i + n];
    if (to) open(to); else list();
  }
  function labels() {
    var p = pile(cur), i = p.indexOf(cur);
    if (i >= 0) at = i;
    // only on a change: each write is a mutation, and the observer below
    // calls this again (REQ-OWNERACT-017)
    var n = bar.querySelector(".fx-n"), txt = i < 0 ? "" : (decision(cur) ? "Decision " : "Chore ") + (i + 1) + " of " + p.length;
    if (n.textContent !== txt) {
      n.textContent = "";
      var w = txt.split(" ")[0]; // a phone shows only the numbers
      if (txt) { n.appendChild(el("span", "fx-kind", w + " ")); n.appendChild(document.createTextNode(txt.slice(w.length + 1))); }
    }
    bar.querySelector(".fx-prev").hidden = i < 0 ? at < 1 : i < 1;
    bar.querySelector(".fx-next").hidden = i < 0 ? !p.length : i + 1 >= p.length;
    // an answer that did not go through, on a card left meanwhile
    var bad = failed(), f = bar.querySelector(".fx-failed"), t = bad ? (decision(bad) ? "Not answered: " : "Not sent: ") + title(bad).textContent : "";
    if (f.textContent !== t) f.textContent = t;
    f.hidden = !bad;
  }
  function failed() {
    return Array.prototype.filter.call(root.querySelectorAll(CARD), function (x) {
      return x !== cur && title(x) && x.querySelector(".decision-status.err:not(:empty), .status.err:not(:empty)");
    })[0];
  }
  function open(c, restored) {
    clear();
    // an answer that failed may wait under another tab
    var pn = c.closest(".oa-panel:not(.on)"), tab = pn && root.querySelector('.oa-tab[data-tab="' + pn.dataset.tab + '"]');
    if (tab) tab.click();
    cur = c;
    root.dataset.fx = "focus";
    c.dataset.fxOn = "1";
    // everything beside the way from the card up to the view steps aside
    for (var x = c; x !== root && x.parentElement; x = x.parentElement) {
      var d = x.parentElement;
      if (d.tagName === "DETAILS" && !d.open) { d.open = true; folds.push(d); }
      Array.prototype.forEach.call(x.parentElement.children, function (y) {
        if (y !== x && y.tagName !== "SCRIPT" && !y.classList.contains("oa-new")) y.dataset.fxOff = "1";
      });
    }
    c.querySelectorAll("details.d-more").forEach(function (d) { d.open = true; });
    bar = el("div", "fx-bar");
    bar.appendChild(el("b", "fx-brand", "warte"));
    bar.appendChild(btn("← Back to the list", "fx-back", list));
    bar.appendChild(el("span", "fx-n"));
    bar.appendChild(btn("Previous", "fx-prev", function () { step(-1); }));
    bar.appendChild(btn("Next", "fx-next", function () { step(1); }));
    bar.appendChild(btn("", "fx-failed", function () { var b = failed(); if (b) open(b); }));
    root.insertBefore(bar, root.firstChild);
    labels();
    try { sessionStorage.setItem(KEY, id(c)); } catch (e) {}
    if (restored) return;
    var W = window.__warteReading;
    if (decision(c) && W && W.visit) W.visit(c);
    window.scrollTo(0, 0);
    var t = title(c);
    if (t) { t.tabIndex = -1; t.focus({preventScroll: true}); }
  }

  root.querySelectorAll(CARD).forEach(function (c) {
    var line = c.querySelector(".d-head, .oa-line");
    if (!line) return;
    var t = title(c);
    if (t) { t.setAttribute("role", "heading"); t.setAttribute("aria-level", "3"); }
    var b = btn("Open", "fx-open", function () { open(c); });
    if (t) b.setAttribute("aria-label", "Open: " + t.textContent);
    if (c.dataset.readS) line.appendChild(el("span", "fx-read", minutes(Number(c.dataset.readS)) + " to read"));
    line.appendChild(b);
    var later = btn(decision(c) ? "Skip for now" : "Later", "fx-later", function () { step(1); });
    if (!decision(c)) {
      var d = c.querySelector("button[data-done]");
      if (d) {
        // the same form as Done, with the other answer in front
        d.parentNode.appendChild(btn("Didn't work", "fx-bad", function () { d.click(); var f = c.querySelector(".oa-form"); if (f) f.dataset.bad = "1"; }));
        d.parentNode.appendChild(later);
      }
      return;
    }
    // read, then decide: the tick sits after the text and unlocks the answers
    var more = c.querySelector("details.d-more"), opts = c.querySelector(".d-options"), st = c.querySelector(".decision-status");
    if (!more || !opts || !st) return;
    var tick = el("label", "fx-tick"), box = el("input");
    box.type = "checkbox";
    tick.appendChild(box);
    tick.appendChild(document.createTextNode(" I've read this"));
    var told = el("span", "d-small", "The time this page is open goes to the agent with your answer.");
    if (TICK) tick.appendChild(told);
    c.appendChild(TICK ? tick : told);
    c.appendChild(opts); c.appendChild(st);
    opts.appendChild(later);
    if (!TICK) return;
    var answers = opts.querySelectorAll("button[data-option]");
    // not `disabled`: a disabled button means an answer is on its way, and
    // holds the automatic refresh (REQ-OWNERACT-020)
    function lock() { answers.forEach(function (a) { a.setAttribute("aria-disabled", box.checked ? "false" : "true"); }); }
    lock();
    box.addEventListener("change", function () { lock(); st.textContent = ""; });
    opts.addEventListener("click", function (e) {
      if (box.checked || !e.target.closest("button[data-option]")) return;
      e.preventDefault(); e.stopPropagation();
      st.className = "decision-status"; st.textContent = "Tick “I've read this” first.";
    }, true);
  });

  // one button per pile: all of them, one after the other
  var seen = [], starts = [];
  root.querySelectorAll(CARD).forEach(function (c) {
    var s = scope(c), p = pile(c);
    if (seen.indexOf(s) >= 0 || !p.length) return;
    seen.push(s);
    var row = el("p", "fx-start"), say = el("span", "dim");
    row.appendChild(btn("Go through them one by one", "fx-go", function () { var q = within(s); if (q.length) open(q[0]); }));
    row.appendChild(say);
    starts.push(function () {
      var q = within(s), sum = q.reduce(function (n, x) { return n + Number(x.dataset.readS || 0); }, 0);
      var t = sum ? "about " + minutes(sum) + " to read" : "";
      // only on a change (REQ-OWNERACT-017)
      if (say.textContent !== t) say.textContent = t;
      if (row.hidden !== !q.length) row.hidden = !q.length;
    });
    var first = s.querySelector(CARD), group = first.closest("ul");
    var before = s.querySelector(".bd-board") || (group ? (group.previousElementSibling || group) : first);
    before.parentNode.insertBefore(row, before);
  });
  starts.forEach(function (f) { f(); });

  root.dataset.fx = "list";
  var saved = null;
  try { saved = sessionStorage.getItem(KEY); } catch (e) {}
  if (saved) {
    var back = Array.prototype.filter.call(root.querySelectorAll(CARD), function (c) { return id(c) === saved && !c.closest(".oa-panel:not(.on)"); })[0];
    if (back) open(back, true); else { try { sessionStorage.removeItem(KEY); } catch (e) {} }
  }
  function esc(e) {
    if (!root.isConnected) { document.removeEventListener("keydown", esc); return; }
    if (e.key === "Escape" && cur && !/^(INPUT|TEXTAREA)$/.test(e.target.tagName)) list();
  }
  document.addEventListener("keydown", esc);
  // an answered card leaves the list: the next one takes its place
  new MutationObserver(function () {
    starts.forEach(function (f) { f(); });
    if (!cur) return;
    if (root.contains(cur)) { labels(); return; }
    var p = Array.prototype.filter.call(root.querySelectorAll(".decision"), function (x) { return !x.classList.contains("done"); });
    if (p.length) open(p[Math.min(at, p.length - 1)]); else list();
  }).observe(root, {childList: true, subtree: true, attributes: true, attributeFilter: ["class"]});
})();"##;

/// The script for the view whose outermost element has this id.
pub fn js(root: &str) -> String {
    JS.replace("__ROOT__", root)
        .replace("__TICK__", if READ_TICK { "true" } else { "false" })
}
