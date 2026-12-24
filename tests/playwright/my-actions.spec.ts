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

const calls = (page: Page) =>
  page.evaluate(() => [(window as any).__calls, (window as any).__runaway] as [number, boolean]);

// rivet: verifies REQ-OWNERACT-017
// rivet: verifies REQ-OWNERACT-016
test.describe("My actions in a browser", () => {
  test("an answer, a Done with Undo and a Reopen leave the tab counter settled", async ({ page }) => {
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await page.locator(".decision button[data-option]").first().click();
    await expect(page.locator(".decision .d-answered")).toContainText("Answered");

    await page.locator('.oa-tab[data-tab="chores"]').click();
    await page.locator("li.owner-action button[data-done]").first().click();
    await page.locator("li.owner-action .oa-form .oa-ok").click();
    await expect(page.locator("li.owner-action .oa-undo")).toBeVisible();
    await page.locator("li.owner-action .oa-undo").click();
    await expect(page.locator("li.owner-action .status").first()).toHaveText("Not done.");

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

  test("with a fold open it only shows a bar, and Show updates", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.locator('.oa-tab[data-tab="decisions"]').click();
    await page.locator(".decision details.d-more summary").first().click();
    await page.clock.runFor(31_000);
    await expect(page.locator(".oa-new")).toContainText("New or changed items");
    expect(await swaps(page)).toBe(0);
    await page.locator(".oa-new button").click();
    await expect.poll(() => swaps(page)).toBe(1);
  });

  test("an Undo counting down is never replaced", async ({ page }) => {
    await live(page, () => CHANGED);
    await page.clock.runFor(25_000);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    await page.locator("li.owner-action button[data-done]").first().click();
    await page.locator("li.owner-action .oa-form .oa-ok").click();
    await expect(page.locator("li.owner-action .oa-undo")).toBeVisible();
    await page.clock.runFor(6_000);
    await expect(page.locator(".oa-new")).toBeVisible();
    expect(await swaps(page)).toBe(0);
    await expect(page.locator("li.owner-action .oa-undo")).toBeVisible();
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
    await first.locator("button[data-done]").click();
    await expect(first.locator(".oa-form textarea")).toBeFocused();
    await first.locator(".oa-form textarea").fill("error: stale info\nrejected");
    await first.locator(".oa-form .oa-failed").click();
    await expect(first.locator(".oa-undo")).toBeVisible();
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

  test("Cancel closes the form and sends nothing", async ({ page }) => {
    const sent: string[] = [];
    page.on("request", (r) => { if (r.url().endsWith("/api/owner-actions/done")) sent.push(r.url()); });
    await open(page, PAGE);
    await page.locator('.oa-tab[data-tab="chores"]').click();
    const first = page.locator("li.owner-action").first();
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
