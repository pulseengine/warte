import { test, expect, Page } from "@playwright/test";
import { readFileSync } from "fs";
import { join } from "path";

// REQ-OWNERACT-017: v1.6.79's My actions tab counter rewrote its counts on
// every change its MutationObserver saw, and each write was a change: the
// first Done or answer looped forever and froze the page. The fixture is the
// page warte renders today (tests/my_actions_fixture.rs keeps its scripts
// current); it is served on a fake origin with the API mocked.
const PAGE = readFileSync(join(__dirname, "fixture", "my-actions.html"), "utf8");
const ORIGIN = "http://my-actions.test";
// A runaway observer is stopped here, so a regression fails the test instead
// of hanging the browser.
const RUNAWAY = 500;

// v1.6.79's count(), every write unconditional: the negative control.
const OLD_COUNT = `function count() {
    tabs.forEach(function (t) {
      var k = t.dataset.tab, p = panel(k), q = sel[k];
      var n = p ? p.querySelectorAll(q[0]).length : 0;
      t.querySelector(".n").textContent = "(" + n + ")";
      t.dataset.n = n;
      t.querySelector(".p1").hidden = !(q[1] && p && p.querySelector(q[1]));
    });
  }`;

async function open(page: Page, html: string) {
  await page.addInitScript((limit) => {
    const w = window as any;
    const Real = window.MutationObserver;
    w.__calls = 0;
    w.__runaway = false;
    w.MutationObserver = class extends Real {
      constructor(cb: MutationCallback) {
        super((records, observer) => {
          w.__calls++;
          if (w.__calls > limit) {
            w.__runaway = true;
            observer.disconnect();
            return;
          }
          cb(records, observer);
        });
      }
    };
  }, RUNAWAY);
  await page.route(`${ORIGIN}/**`, (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === "/") return route.fulfill({ contentType: "text/html", body: html });
    if (path.startsWith("/api/")) {
      return route.fulfill({ status: 201, contentType: "application/json", body: '{"seq": 7}' });
    }
    return route.fulfill({ status: 404, body: "" });
  });
  await page.goto(`${ORIGIN}/`);
}

// REQ-DECIDE-012: the list has one line per item; its buttons are on the
// item's own page, and a decision's answers wait for the tick.
const openFirst = (page: Page, card: string) => page.locator(`${card} .fx-open`).first().click();
const back = (page: Page) => page.locator(".fx-bar .fx-back").click();

const calls = (page: Page) =>
  page.evaluate(() => [(window as any).__calls, (window as any).__runaway] as [number, boolean]);

// rivet: verifies REQ-OWNERACT-017
// rivet: verifies REQ-OWNERACT-016
test.describe("My actions in a browser", () => {
  test("an answer, a Done with Undo and a Reopen leave the tab counter settled", async ({ page }) => {
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await openFirst(page, ".decision");
    await page.locator(".decision .fx-tick input").check();
    await page.locator(".decision button[data-option]").first().click();
    await expect(page.locator(".decision .d-answered")).toContainText("Answered");
    await back(page);

    await page.locator('.oa-tab[data-tab="chores"]').click();
    await openFirst(page, "li.owner-action");
    await page.locator("li.owner-action button[data-done]").first().click();
    await page.locator("li.owner-action .oa-form .oa-ok").click();
    await expect(page.locator("li.owner-action .oa-undo")).toBeVisible();
    await page.locator("li.owner-action .oa-undo").click();
    await expect(page.locator("li.owner-action .status").first()).toHaveText("Not done.");
    await back(page);

    await page.locator('.oa-tab[data-tab="closed"]').click();
    await page.locator("li.owner-action-closed button[data-reopen]").click();
    await expect(page.locator("li.owner-action-closed .status")).toContainText("Reopened");

    // the answered card moves to its fold after 2 s; then nothing changes
    await page.waitForTimeout(2500);
    const [settled, runaway] = await calls(page);
    expect(runaway).toBe(false);
    expect(settled).toBeLessThan(60);
    await page.waitForTimeout(500);
    expect((await calls(page))[0]).toBe(settled);
  });

  test("negative control: v1.6.79's counter runs away on the first change", async ({ page }) => {
    const guarded = PAGE.match(/function count\(\) \{[\s\S]*?\n  \}/);
    expect(guarded, "the fixture has a count()").not.toBeNull();
    const old = PAGE.replace(guarded![0], OLD_COUNT);
    expect(old).not.toBe(PAGE);
    await open(page, old);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await expect.poll(async () => (await calls(page))[1]).toBe(true);
  });
});

// REQ-OWNERACT-020: My actions shows new items without a reload. The page
// polls itself every 30 s and compares data-rev; the clock is Playwright's,
// htmx is a stub that counts swaps, and the partial is mocked.
async function live(page: Page, partial: () => string) {
  await page.clock.install();
  await page.addInitScript(() => {
    const w = window as any;
    w.__swaps = 0;
    w.htmx = {
      ajax: (_m: string, url: string, target: string) => {
        w.__swaps++;
        return fetch(url).then((r) => r.text()).then((h) => {
          (document.querySelector(target) as HTMLElement).innerHTML = h;
        });
      },
    };
  });
  await open(page, PAGE);
  await page.route(`${ORIGIN}/api/dashboard/owner-actions-partial`, (route) =>
    route.fulfill({ contentType: "text/html", body: partial() }),
  );
}

const swaps = (page: Page) => page.evaluate(() => (window as any).__swaps as number);
const REV = PAGE.match(/data-rev="([0-9a-f]+)"/)![1];
const CHANGED = PAGE.replace(`data-rev="${REV}"`, 'data-rev="00000000000000ff"').replace(
  "</main>",
  '<p id="new-item">gh pr merge 99</p></main>',
);

// rivet: verifies REQ-OWNERACT-020
test.describe("My actions stays current while open", () => {
  test("an unchanged list changes nothing", async ({ page }) => {
    await live(page, () => PAGE);
    await page.clock.runFor(31_000);
    await page.waitForTimeout(200);
    expect(await swaps(page)).toBe(0);
    await expect(page.locator(".oa-new")).toHaveCount(0);
  });

  test("a new item shows within 30 s without a reload when the owner is idle", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.clock.runFor(31_000);
    await expect.poll(() => swaps(page)).toBe(1);
    await expect(page.locator("#new-item")).toHaveText("gh pr merge 99");
  });

  test("with a decision open it only shows a bar, and Show updates", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await openFirst(page, ".decision");
    await page.clock.runFor(31_000);
    await expect(page.locator(".oa-new")).toContainText("New or changed items");
    expect(await swaps(page)).toBe(0);
    await page.locator(".oa-new button").click();
    await expect.poll(() => swaps(page)).toBe(1);
  });

  test("an answer that did not go through is never replaced", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.route(`${ORIGIN}/api/decisions/answer`, (route) =>
      route.fulfill({ status: 500, body: "database error" }));
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await openFirst(page, ".decision");
    const card = page.locator(".decision");
    await card.locator(".fx-tick input").check();
    await card.locator("button[data-option]").first().click();
    await expect(card.locator(".decision-status")).toHaveClass(/err/);
    await page.locator(".fx-back").click();
    await page.clock.runFor(31_000);
    await expect(page.locator(".oa-new")).toContainText("New or changed items");
    expect(await swaps(page)).toBe(0);
    await expect(card.locator(".decision-status")).toBeVisible();
  });

  test("an Undo counting down is never replaced", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.clock.runFor(25_000);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await openFirst(page, "li.owner-action");
    await page.locator("li.owner-action button[data-done]").first().click();
    await page.locator("li.owner-action .oa-form .oa-ok").click();
    await expect(page.locator("li.owner-action .oa-undo")).toBeVisible();
    await page.clock.runFor(6_000);
    await expect(page.locator(".oa-new")).toBeVisible();
    expect(await swaps(page)).toBe(0);
    await expect(page.locator("li.owner-action .oa-undo")).toBeVisible();
  });

  test("a note typed on an open decision holds the update, seen or not", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await openFirst(page, ".decision");
    const note = page.locator(".decision input[name=note]");
    await note.fill("only after Monday");
    await back(page);
    await page.clock.runFor(31_000);
    await expect(page.locator(".oa-new")).toContainText("New or changed items");
    expect(await swaps(page)).toBe(0);
    await expect(note).toHaveValue("only after Monday");
  });

  test("a Done that was refused stays said, on the next item and in the list", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.route(`${ORIGIN}/api/owner-actions/done`, (route) =>
      JSON.parse(route.request().postData() || "{}").held
        ? route.fulfill({ status: 409, body: "this is still open" })
        : route.fulfill({ status: 202, contentType: "application/json", body: '{"hold_s": 10}' }),
    );
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await openFirst(page, "li.owner-action");
    const card = page.locator("li.owner-action").first();
    await card.locator("button[data-done]").click();
    await card.locator(".oa-form .oa-ok").click();
    await expect(card.locator(".oa-undo")).toBeVisible();
    await page.locator(".fx-next").click();
    await expect(page.locator(".fx-failed")).toBeHidden();
    await page.clock.runFor(11_000);
    await expect(page.locator(".fx-failed")).toContainText("Not sent");
    await back(page);
    await page.clock.runFor(31_000);
    await expect(page.locator(".oa-new")).toBeVisible();
    expect(await swaps(page)).toBe(0);
    await expect(card.locator(".status")).toContainText("still open");
  });

  test("a fold opened on the way to a chore closes again, and the page updates", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.locator("li.owner-action").nth(1).evaluate((li) => {
      const fold = document.createElement("details");
      fold.id = "older";
      li.replaceWith(fold);
      fold.append(li);
    });
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await page.locator('.oa-panel[data-tab="chores"] .fx-go').click();
    await page.locator(".fx-next").click();
    await expect(page.locator("#older")).toHaveAttribute("open", "");
    await back(page);
    await expect(page.locator("#older")).not.toHaveAttribute("open", "");
    await page.clock.runFor(31_000);
    await expect.poll(() => swaps(page)).toBe(1);
  });

  test("the phone filter is kept for the next update", async ({ page }) => {
    await live(page, () => PAGE);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const phone = page.locator("input[data-phone-only]");
    await phone.check();
    const stored = await page.evaluate(() => localStorage.getItem("warte.myactions.phone"));
    expect(stored).toBe("1");
  });
});

// REQ-OWNERACT-021/022: Done asks how it went; a finished card stays where it
// was as a stub, and a changed list then only offers the bar.
// rivet: verifies REQ-OWNERACT-021
// rivet: verifies REQ-OWNERACT-022
test.describe("A finished chore keeps its place", () => {
  test("Didn't work with a note is sent, and nothing below moves", async ({ page }) => {
    const sent: any[] = [];
    page.on("request", (r) => {
      if (r.url().endsWith("/api/owner-actions/done")) sent.push(JSON.parse(r.postData() || "{}"));
    });
    await live(page, () => CHANGED);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const cards = page.locator("li.owner-action");
    await expect(cards).toHaveCount(2);
    const first = cards.nth(0);
    const id = await first.getAttribute("data-id");
    await openFirst(page, "li.owner-action");
    await first.locator("button[data-done]").click();
    await expect(first.locator(".oa-form textarea")).toBeFocused();
    await first.locator(".oa-form textarea").fill("error: stale info\nrejected");
    await first.locator(".oa-form .oa-failed").click();
    await expect(first.locator(".oa-undo")).toBeVisible();
    await back(page);
    const below = (await cards.nth(1).boundingBox())!.y;
    const height = (await first.boundingBox())!.height;
    await page.clock.runFor(11_000);
    await expect(first.locator(".oa-stub-text")).toContainText("Didn't work");
    // held at once, then passed on when the countdown ends (REQ-OWNERACT-027)
    expect(sent).toEqual([{ id, outcome: "failed", note: "error: stale info\nrejected", hold: true }, { id, held: true, seq: 7 }]);
    // the poll lands with a changed list: only the bar, the stub stays
    await page.clock.runFor(51_000);
    await expect(page.locator(".oa-new")).toBeVisible();
    expect(await swaps(page)).toBe(0);
    await expect(cards).toHaveCount(2);
    await expect(cards.nth(0)).toHaveClass(/oa-stub/);
    expect(Math.abs((await cards.nth(0).boundingBox())!.height - height)).toBeLessThan(1);
    expect(Math.abs((await cards.nth(1).boundingBox())!.y - below)).toBeLessThan(1);
  });

  for (const next of [false, true]) {
    test(`finished on its own page, then ${next ? "Next" : "back"}: a normal line in the list`, async ({ page }) => {
      await page.clock.install();
      await open(page, PAGE);
      await page.locator('.oa-tab[data-tab="chores"]').click();
      await openFirst(page, "li.owner-action");
      const card = page.locator("li.owner-action").first();
      await card.locator("button[data-done]").click();
      await card.locator(".oa-form .oa-ok").click();
      await expect(card.locator(".oa-undo")).toBeVisible();
      if (next) await page.locator(".fx-next").click();
      await page.clock.runFor(11_000);
      await expect(card.locator(".oa-stub-text")).toHaveCount(1);
      await back(page);
      const [high, hidden] = await card.evaluate((e) => [e.clientHeight, e.scrollHeight - e.clientHeight]);
      expect(high).toBeLessThan(100);
      expect(hidden).toBeLessThanOrEqual(1);
    });
  }

  test("Didn't work stands first in the form it opened", async ({ page }) => {
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await openFirst(page, "li.owner-action");
    const card = page.locator("li.owner-action").first();
    await card.locator(".fx-bad").click();
    const bad = (await card.locator(".oa-failed").boundingBox())!;
    const ok = (await card.locator(".oa-ok").boundingBox())!;
    expect(bad.x + bad.width + 8).toBeLessThanOrEqual(ok.x);
  });

  test("Cancel closes the form and sends nothing", async ({ page }) => {
    const sent: string[] = [];
    page.on("request", (r) => { if (r.url().endsWith("/api/owner-actions/done")) sent.push(r.url()); });
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const first = page.locator("li.owner-action").first();
    await openFirst(page, "li.owner-action");
    await first.locator("button[data-done]").click();
    await first.locator(".oa-form .oa-cancel").click();
    await expect(first.locator(".oa-form")).toHaveCount(0);
    await expect(first.locator("button[data-done]")).toBeEnabled();
    await page.waitForTimeout(300);
    expect(sent).toEqual([]);
  });
});

// REQ-OWNERACT-026: the stub above only sets innerHTML. These run the htmx
// warte serves, because the bugs were in what htmx does around a swap: it puts
// back the class an element with the same id arrived with, and a refresh that
// finishes late replaces whatever view is open by then.
const VENDOR = join(__dirname, "..", "..", "templates");
const HTMX = readFileSync(join(VENDOR, "vendor", "htmx-2.0.4.min.js"), "utf8");
const CSS = readFileSync(join(VENDOR, "dashboard.css"), "utf8");
const BODY = PAGE.slice(PAGE.indexOf('<div class="overview" id="owner-actions"'), PAGE.lastIndexOf("</main>"));
const PARTIAL = "api/dashboard/owner-actions-partial";

// Serves the dashboard's frame; every partial has a new data-rev, and
// `hold` can keep back the n-th request for it until released.
async function real(page: Page, hold: (n: number) => Promise<void> = async () => {}) {
  let n = 0;
  await page.route(`${ORIGIN}/**`, async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === "/") {
      return route.fulfill({
        contentType: "text/html",
        body: `<!doctype html><style>${CSS}</style><body><button id="other-btn" hx-get="other" hx-target="#content">Other</button><button id="mine-btn" hx-get="${PARTIAL}" hx-target="#content">My actions</button><main id="content"></main></body>`,
      });
    }
    if (path === "/other") return route.fulfill({ contentType: "text/html", body: '<p id="other">other view</p>' });
    if (path === `/${PARTIAL}`) {
      const mine = ++n;
      await hold(mine);
      const rev = mine.toString(16).padStart(16, "0");
      return route.fulfill({ contentType: "text/html", body: BODY.replace(/data-rev="[0-9a-f]+"/, `data-rev="${rev}"`) });
    }
    return route.fulfill({ status: 404, body: "" });
  });
  await page.goto(`${ORIGIN}/`);
  await page.addScriptTag({ content: HTMX });
  await page.evaluate(() => (window as any).htmx.process(document.body));
  await page.locator("#mine-btn").click();
  await expect(page.locator("#owner-actions")).toBeVisible();
}

const visible = (page: Page) =>
  page.locator(".oa-panel:visible").evaluateAll((ps) => ps.map((p) => (p as HTMLElement).dataset.tab));
const poll = (page: Page) => page.evaluate(() => { document.dispatchEvent(new Event("visibilitychange")); });
const settled = (page: Page) =>
  page.evaluate(() => new Promise<void>((r) => document.body.addEventListener("htmx:afterSettle", () => setTimeout(r, 50), { once: true })));

// rivet: verifies REQ-OWNERACT-026
test.describe("My actions with the htmx warte serves", () => {
  test("after a refresh one tab shows and the tabs still switch", async ({ page }) => {
    await real(page);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const done = settled(page);
    await poll(page);
    await done;
    await expect(page.locator("#owner-actions")).not.toHaveAttribute("data-rev", "0000000000000001");
    expect(await visible(page)).toEqual(["chores"]);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    expect(await visible(page)).toEqual(["decisions"]);
  });

  // request 1 opens the view, 2 is the check, 3 the refresh
  for (const [held, what] of [[2, "check"], [3, "refresh"]] as [number, string][]) {
    test(`a view opened while the ${what} is loading stays open`, async ({ page }) => {
      let reached!: () => void, release!: () => void;
      const out = new Promise<void>((r) => (reached = r));
      const go = new Promise<void>((r) => (release = r));
      await real(page, async (n) => {
        if (n === held) {
          reached();
          await go;
        }
      });
      await poll(page);
      await out;
      await page.locator("#other-btn").click();
      await expect(page.locator("#other")).toBeVisible();
      const answered = page.waitForResponse((r) => r.url().endsWith(PARTIAL));
      release();
      await (await answered).finished();
      await page.waitForTimeout(500);
      await expect(page.locator("#other")).toBeVisible();
      await expect(page.locator("#owner-actions")).toHaveCount(0);
      await page.locator("#mine-btn").click();
      await expect(page.locator("#owner-actions")).toBeVisible();
    });
  }
});

// REQ-OWNERACT-027: warte holds a Done for 10 s, so the page can be reloaded
// meanwhile: it comes back marked data-held and carries on the countdown.
// rivet: verifies REQ-OWNERACT-027
test.describe("A Done that warte still holds", () => {
  const id = BODY.match(/<li class="owner-action[^"]*" data-id="([^"]+)"/)![1];
  const held = (left: number, outcome: string) =>
    PAGE.replace(` data-id="${id}"`, ` data-id="${id}" data-held="${left}" data-seq="7" data-outcome="${outcome}"`).replace(
      "</head>",
      `<style>${CSS}</style></head>`,
    );
  const posts = (page: Page) => {
    const sent: any[] = [];
    page.on("request", (r) => {
      if (r.method() === "POST") sent.push([new URL(r.url()).pathname, JSON.parse(r.postData() || "{}")]);
    });
    return sent;
  };

  test("after a reload the countdown goes on and the card keeps its colour", async ({ page }) => {
    const sent = posts(page);
    await page.clock.install();
    await open(page, held(4, "done"));
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const card = page.locator(`li.owner-action[data-id="${id}"]`);
    await expect(card).toHaveClass(/\bheld\b/);
    await expect(card.locator(".status")).toContainText("the agent is told in 4 s");
    await expect(card.locator(".oa-undo")).toBeVisible();
    const bg = (l: ReturnType<Page["locator"]>) => l.evaluate((e) => getComputedStyle(e).backgroundColor);
    expect(await bg(card)).not.toBe(await bg(page.locator("li.owner-action").nth(1)));
    expect(sent).toEqual([]);
    await page.clock.runFor(5_000);
    await expect(card.locator(".oa-stub-text")).toContainText("✓ Done");
    expect(sent).toEqual([["/api/owner-actions/done", { id, held: true, seq: 7 }]]);
  });

  test("when warte restarted meanwhile the card is open again and keeps the note", async ({ page }) => {
    await page.clock.install();
    await open(page, PAGE);
    await page.route(`${ORIGIN}/api/owner-actions/done`, (route) =>
      JSON.parse(route.request().postData() || "{}").held
        ? route.fulfill({ status: 409, body: "warte restarted: this is still open" })
        : route.fulfill({ status: 202, contentType: "application/json", body: '{"hold_s": 10}' }),
    );
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const card = page.locator("li.owner-action").first();
    await openFirst(page, "li.owner-action");
    await card.locator("button[data-done]").click();
    await card.locator(".oa-form textarea").fill("stale info");
    await card.locator(".oa-form .oa-failed").click();
    await expect(card).toHaveClass(/\bfailed\b/);
    await page.clock.runFor(11_000);
    await expect(card.locator(".status")).toContainText("still open");
    await expect(card).not.toHaveClass(/\b(held|failed|done)\b/);
    await card.locator("button[data-done]").click();
    await expect(card.locator(".oa-form textarea")).toHaveValue("stale info");
  });

  test("an answer that was not saved says so after a reload and keeps the note", async ({ page }) => {
    const sent = posts(page);
    const mark = ` data-id="${id}" data-unsaved="Not saved. Press Done again." data-note="stale info"`;
    await open(page, PAGE.replace(` data-id="${id}"`, mark));
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const card = page.locator(`li.owner-action[data-id="${id}"]`);
    await expect(card.locator(".status.err")).toHaveText("Not saved. Press Done again.");
    // the list says it, the button is on the item's own page
    await expect(card.locator(".status.err")).toBeVisible();
    await card.locator(".fx-open").click();
    await card.locator("button[data-done]").click();
    await expect(card.locator(".oa-form textarea")).toHaveValue("stale info");
    expect(sent).toEqual([]);
  });

  test("a countdown whose card left the page sends nothing", async ({ page }) => {
    const sent = posts(page);
    await page.clock.install();
    await open(page, held(4, "done"));
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const card = page.locator(`li.owner-action[data-id="${id}"]`);
    await expect(card).toHaveClass(/\bheld\b/);
    await card.evaluate((li) => li.remove());
    await page.clock.runFor(12_000);
    expect(sent).toEqual([]);
  });

  test("Undo after a reload takes it back", async ({ page }) => {
    const sent = posts(page);
    await page.clock.install();
    await open(page, held(8, "failed"));
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const card = page.locator(`li.owner-action[data-id="${id}"]`);
    await expect(card).toHaveClass(/\bfailed\b/);
    await card.locator(".oa-undo").click();
    await expect(card.locator(".status")).toHaveText("Not done.");
    await expect(card).not.toHaveClass(/\bheld\b/);
    await page.clock.runFor(12_000);
    expect(sent).toEqual([["/api/owner-actions/undo", { id, seq: 7 }]]);
  });
});

// rivet: verifies REQ-DECIDE-012
test.describe("The list and the focus page", () => {
  test("the list has one line per item; Open shows one item and nothing else", async ({ page }) => {
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    const card = page.locator(".decision");
    await expect(card.locator(".d-title")).toBeVisible();
    await expect(card.locator(".fx-read")).toContainText("to read");
    await expect(card.locator(".question")).toBeHidden();
    await expect(card.locator("button[data-option]").first()).toBeHidden();
    await openFirst(page, ".decision");
    await expect(card.locator(".question")).toBeVisible();
    await expect(card.locator("ul.options")).toBeVisible();
    await expect(page.locator(".fx-n")).toHaveText("Decision 1 of 1");
    await expect(page.locator(".oa-tabs")).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(page.locator(".oa-tabs")).toBeVisible();
    await expect(card.locator(".question")).toBeHidden();
  });

  test("the answers wait for the tick", async ({ page }) => {
    const sent: any[] = [];
    page.on("request", (r) => {
      if (r.url().endsWith("/api/decisions/answer")) sent.push(JSON.parse(r.postData() || "{}"));
    });
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await openFirst(page, ".decision");
    const answer = page.locator(".decision button[data-option]").first();
    await expect(answer).toHaveAttribute("aria-disabled", "true");
    await answer.click({ force: true });
    await expect(page.locator(".decision .decision-status")).toContainText("first");
    expect(sent).toEqual([]);
    await page.locator(".decision .fx-tick input").check();
    await answer.click();
    await expect(page.locator(".decision .d-answered")).toContainText("Answered");
    expect(sent.length).toBe(1);
    expect(sent[0].reading.visits).toBe(1);
  });

  test("one by one: Next, Previous and Later walk the chores, a reload stays on the item", async ({ page }) => {
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await page.locator('.oa-panel[data-tab="chores"] .fx-go').click();
    const n = page.locator(".fx-n");
    await expect(n).toHaveText("Chore 1 of 2");
    await expect(page.locator(".fx-prev")).toBeHidden();
    await expect(page.locator("li.owner-action:visible .oa-steps li")).toHaveCount(3);
    await page.locator(".fx-next").click();
    await expect(n).toHaveText("Chore 2 of 2");
    await page.reload();
    await expect(n).toHaveText("Chore 2 of 2");
    await page.locator(".fx-prev").click();
    await expect(n).toHaveText("Chore 1 of 2");
    await page.locator("li.owner-action:visible .fx-later").click();
    await expect(n).toHaveText("Chore 2 of 2");
    await page.locator("li.owner-action:visible .fx-later").click();
    await expect(page.locator(".oa-tabs")).toBeVisible();
    expect((await calls(page))[1]).toBe(false);
  });

  test("a chore whose form is open can be opened again from the list", async ({ page }) => {
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await openFirst(page, "li.owner-action");
    const card = page.locator("li.owner-action").first();
    await card.locator("button[data-done]").click();
    await card.locator(".oa-form textarea").fill("half a note");
    await page.locator(".fx-back").click();
    await card.locator(".fx-open").click();
    await expect(card.locator(".oa-form textarea")).toBeVisible();
    await expect(card.locator(".oa-form textarea")).toHaveValue("half a note");
  });

  test("an answer that did not go through is said on the next item and in the list", async ({ page }) => {
    const two = PAGE.replace(/<div class="decision".*?<\/details><\/div>/s, (c) =>
      c + c.replace(/data-notice="[^"]*"/, 'data-notice="second"'));
    await open(page, two);
    let answer = () => {};
    const held = new Promise<void>((r) => (answer = r));
    await page.route(`${ORIGIN}/api/decisions/answer`, async (route) => {
      await held;
      await route.fulfill({ status: 500, body: "database error" });
    });
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await openFirst(page, ".decision");
    const first = page.locator(".decision:visible");
    const id = await first.getAttribute("data-notice");
    await first.locator(".fx-tick input").check();
    await first.locator("button[data-option]").first().click();
    await page.locator(".fx-next").click();
    await expect(page.locator(".fx-failed")).toBeHidden();
    answer();
    await expect(page.locator(".fx-failed")).toContainText("Not answered");
    await page.locator(".fx-back").click();
    const card = page.locator(`.decision[data-notice="${id}"]`);
    await expect(card.locator(".decision-status")).toBeVisible();
    // from a chore the button leads to the decision, under its own tab
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await openFirst(page, "li.owner-action");
    await page.locator(".fx-failed").click();
    await expect(card.locator(".question")).toBeVisible();
    await page.locator(".fx-back").click();
    await expect(page.locator('.oa-tab[data-tab="decisions"]')).toHaveAttribute("aria-selected", "true");
    expect((await calls(page))[1]).toBe(false);
  });
});

// rivet: verifies REQ-DECIDE-013
test.describe("The overview", () => {
  // the fixture's one decision, and copies of it in other projects
  const CARD = /<div class="decision".*?<\/details><\/div>/s;
  const card = (id: string, project: string, asked: number, urgent = false) =>
    PAGE.match(CARD)![0]
      .replace('class="decision"', `class="decision${urgent ? " urgent" : ""}"`)
      .replace(/data-notice="[^"]*"/, `data-notice="${id}"`)
      .replace(/data-project="[^"]*"/, `data-project="${project}"`)
      .replace(/data-asked="[^"]*"/, `data-asked="${asked}"`);
  const now = Math.floor(Date.now() / 1000);
  const many = PAGE.replace(CARD, () =>
    card("n1", "example-org/tool", now) +
    card("n2", "example-org/app", now - 20 * 86400) +
    card("n3", "example-org/zoo", now - 30 * 86400, true));
  const heads = (page: Page) => page.locator(".bd-head h4");

  test("projects: urgent first, then starred, then waiting; one by one follows that order", async ({ page }) => {
    await open(page, many);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await expect(heads(page)).toHaveText(["example-org/zoo", "example-org/site", "example-org/app", "example-org/tool"]);
    await expect(page.locator(".bd-n")).toHaveText(["1 waiting", "nothing waits", "1 waiting", "1 waiting"]);
    await expect(page.locator('.oa-tab[data-tab="decisions"] .n')).toHaveText("(3)");
    await expect(page.locator(".bd-goal")).toContainText("Shared goal");
    await expect(page.locator(".bd-next")).toHaveText(["Next step: v0.2 next week"]);
    await page.locator('.oa-panel[data-tab="decisions"] .fx-go').click();
    await expect(page.locator(".fx-n")).toHaveText("Decision 1 of 3");
    await expect(page.locator(".decision:visible")).toHaveAttribute("data-notice", "n3");
    await expect(page.locator(".bd-bar")).toBeHidden();
    await page.locator(".fx-next").click();
    await expect(page.locator(".decision:visible")).toHaveAttribute("data-notice", "n2");
    expect((await calls(page))[1]).toBe(false);
  });

  test("timeline: sorted by age, and kept over a reload", async ({ page }) => {
    await open(page, many);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await page.locator('.bd-bar [data-view="timeline"]').click();
    const bands = ["Urgent", "Today", "Older: check they still apply"];
    await expect(heads(page)).toHaveText(bands);
    await page.reload();
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await expect(heads(page)).toHaveText(bands);
    await expect(page.locator('.bd-bar [data-view="timeline"]')).toHaveAttribute("aria-pressed", "true");
  });

  test("a star answered late leaves the open decision alone", async ({ page }) => {
    let answer = () => {};
    const held = new Promise<void>((r) => (answer = r));
    await open(page, many);
    await page.route(`${ORIGIN}/api/decisions/star`, async (route) => {
      await held;
      await route.fulfill({ status: 204, body: "" });
    });
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await page.getByRole("button", { name: "Star example-org/tool" }).click();
    await openFirst(page, ".decision");
    const sent = page.waitForResponse(/decisions\/star/);
    answer();
    await sent;
    await page.waitForTimeout(200);
    await expect(page.locator(".decision:visible")).toHaveCount(1);
    await expect(page.locator(".bd-head:visible")).toHaveCount(0);
    await back(page);
    await expect(page.getByRole("button", { name: "Star example-org/tool" })).toHaveAttribute("aria-pressed", "true");
  });

  test("without a waiting decision there is no button to go through them", async ({ page }) => {
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    const go = page.locator('.oa-panel[data-tab="decisions"] .fx-go');
    await expect(go).toBeVisible();
    await openFirst(page, ".decision");
    await page.locator(".decision .fx-tick input").check();
    await page.locator(".decision button[data-option]").first().click();
    // the answered card leaves after 2 s
    await expect(go).toHaveCount(1);
    await expect(page.locator(".oa-tabs")).toBeVisible({ timeout: 5000 });
    await expect(go).toBeHidden();
  });

  test("a star is sent once; a refused one stays off and says so", async ({ page }) => {
    const sent: any[] = [];
    let status = 204;
    await open(page, many);
    await page.route(`${ORIGIN}/api/decisions/star`, (route) => {
      sent.push(JSON.parse(route.request().postData() || "{}"));
      return route.fulfill({ status, body: status === 204 ? "" : "too many starred projects" });
    });
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await page.getByRole("button", { name: "Star example-org/tool" }).click();
    // starred projects come after the urgent one, those with a decision first
    await expect(heads(page)).toHaveText(["example-org/zoo", "example-org/tool", "example-org/site", "example-org/app"]);
    expect(sent).toEqual([{ project: "example-org/tool", on: true }]);
    status = 409;
    const app = page.getByRole("button", { name: "Star example-org/app" });
    await app.click();
    await expect(page.locator(".bd-head").filter({ hasText: "example-org/app" })).toContainText("not saved: too many starred projects");
    await expect(app).toHaveAttribute("aria-pressed", "false");
  });
});

// rivet: verifies REQ-DECIDE-014
test("background: the list names it, the opened decision draws the steps and folds the page", async ({ page }) => {
  await open(page, PAGE);
  await page.locator('.oa-tab[data-tab="decisions"]').click();
  await expect(page.locator(".decision .at-chip")).toHaveText("Background, 1 minute");
  await expect(page.locator(".at-steps")).toBeHidden();
  await openFirst(page, ".decision");
  await expect(page.locator(".at-steps > li")).toHaveCount(3);
  // the opened card stands in the middle, also when it sits in a project column
  const box = (await page.locator(".decision").boundingBox())!;
  const left = box.x, right = page.viewportSize()!.width - box.x - box.width;
  expect(Math.abs(left - right)).toBeLessThan(30);
  await expect(page.locator(".at-steps")).toBeVisible();
  await expect(page.locator(".at-text")).toBeHidden();
  await page.locator(".at-page > summary").click();
  await expect(page.locator(".at-text")).toContainText("stops");
  await expect(page.locator(".at-text a")).toHaveAttribute("rel", "noopener noreferrer");
});
