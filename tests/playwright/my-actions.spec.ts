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
      return route.fulfill({ status: 201, contentType: "application/json", body: "{}" });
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
