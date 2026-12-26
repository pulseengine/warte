import { test, expect, Page } from "@playwright/test";
import { readFileSync } from "fs";
import { join } from "path";
import { collectErrors, waitForHtmx } from "./helpers";

// "The way" in the real dashboard page. The fixture's warte has no [auth], so
// its own route stays shut; the page is the one warte renders from invented
// results (tests/way_fixture.rs keeps it current), put in at the route.
const PARTIAL = readFileSync(join(__dirname, "fixture", "way-partial.html"), "utf8");
const CHECKS = readFileSync(join(__dirname, "way-checks.js"), "utf8");
// 16 x 9 grey points
const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAABAAAAAJCAAAAAAeQfPuAAAAD0lEQVR42mNoQAMMg0QAAIXUSAG1CN3UAAAAAElFTkSuQmCC",
  "base64",
);
type Step = { no: string; place: string; ring: string; line: string; proven: boolean };
type Seen = {
  colours: number;
  steps: Step[];
  overlaps: string[];
  wide: number;
  cut: string[];
  out: string[];
  moved: number;
  pictures: number[];
};

const look = (page: Page) => page.evaluate(CHECKS) as Promise<Seen>;

async function open(page: Page, partial = PARTIAL) {
  // an hour after the fixture was rendered: its results are of that week
  await page.clock.setFixedTime(new Date("2026-03-20T13:00:00Z"));
  await page.route("**/api/dashboard/way-partial", (r) =>
    r.fulfill({ contentType: "text/html", body: partial }),
  );
  await page.route("**/api/way/files/*", (r) => r.fulfill({ contentType: "image/png", body: PNG }));
  // the view is hidden where it is not configured
  await page.route("**/api/dashboard/nav-state", async (r) => {
    const s = await (await r.fetch()).json();
    s.closed = s.closed.filter((v: string) => v !== "the-way");
    return r.fulfill({ json: s });
  });
  await page.goto("/#the-way");
  await expect(page.locator("#way")).toBeVisible();
  await waitForHtmx(page);
  await page.locator("#way img").scrollIntoViewIfNeeded();
  await expect.poll(async () => (await look(page)).pictures).toEqual([16]);
}

for (const [name, width, height] of [
  ["wide", 1440, 900],
  ["laptop", 1100, 800],
  ["phone", 390, 844],
] as const) {
  // rivet: verifies REQ-WAY-001
  test(`the way fits a ${name} screen, and nothing covers anything`, async ({ page }) => {
    const errors = collectErrors(page);
    await page.setViewportSize({ width, height });
    await open(page);
    const s = await look(page);
    expect(s.overlaps).toEqual([]);
    expect(s.cut).toEqual([]);
    expect(s.out).toEqual([]);
    expect(s.wide).toBeLessThanOrEqual(0);
    expect(errors).toEqual([]);
    // negative control: a label moved onto its neighbour is found
    await page.evaluate(() => {
      const l = document.querySelectorAll<HTMLElement>("#way .wy-label");
      const [a, b] = [l[0].getBoundingClientRect(), l[1].getBoundingClientRect()];
      l[0].style.transform += ` translate(${b.left - a.left}px, ${b.top - a.top}px)`;
    });
    expect((await look(page)).overlaps.length).toBeGreaterThan(0);
  });
}

// rivet: verifies REQ-WAY-002
test("every colour names a recorded result with its place, date and version", async ({ page }) => {
  await open(page);
  const s = await look(page);
  expect(s.colours).toBe(4);
  expect(s.steps.map((x) => [x.no, x.place, x.ring])).toEqual([
    ["1", "real board", ""],
    ["2", "practice board", "failing"],
    ["3", "computer", ""],
    ["4", "", ""],
    ["5a", "", ""],
    ["5b", "", ""],
    ["6", "emulator", ""],
  ]);
  for (const x of s.steps.filter((x) => x.place)) expect(x.proven, x.line).toBe(true);
  // the failure names its own place, not the one the colour comes from
  expect(s.steps[1].line).toContain("failed · computer · 18 Mar");
  // never run and "version not recorded" read differently
  expect(s.steps[3].line).toContain("no evidence");
  expect(s.steps[4].line).toContain("commit not recorded");
  // negative control: a colour whose line names no version is found
  await page.evaluate(() => {
    const li = document.querySelectorAll("#way .wy-each li")[2];
    li.innerHTML = li.innerHTML.replace("01234567", "");
  });
  expect((await look(page)).steps[2].proven).toBe(false);
});

// rivet: verifies REQ-WAY-003
test("a file that is not here shows an empty frame that says so", async ({ page }) => {
  await open(page);
  const gone = page.locator("#way figure", { hasText: "A file that is gone" });
  await expect(gone.locator("video, img")).toHaveCount(0);
  await expect(gone.locator(".wy-empty")).toHaveText(/The file is missing/);
});

// rivet: verifies REQ-WAY-001
test("what moved covers seven days, marks what is new, and goes back to an older look", async ({ page }) => {
  const looked = (day: number) =>
    page.evaluate((at) => {
      localStorage.setItem("warte.way.look", JSON.stringify({ at, since: 0 }));
    }, Date.UTC(2026, 2, day, 6) / 1000);
  const fresh = page.locator("#way .wy-moved li:not([hidden]) .wy-new:not([hidden])");
  const since = page.locator("#way .wy-since");
  // the first look: nothing is called new
  await open(page);
  expect((await look(page)).moved).toBe(4);
  await expect(since).toHaveText("in the last 7 days");
  await expect(fresh).toHaveCount(0);
  // a look within the seven days; a reload keeps it
  await looked(16);
  for (let i = 0; i < 2; i++) {
    await open(page);
    expect((await look(page)).moved).toBe(4);
    await expect(fresh).toHaveCount(2);
  }
  // a look longer ago: the list goes back to it
  await looked(12);
  await open(page);
  expect((await look(page)).moved).toBe(6);
  await expect(since).toHaveText("since 12 March");
  await expect(fresh).toHaveCount(0);
});

// rivet: verifies REQ-WAY-001
test("on a phone the menu opens and closes", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await open(page);
  const header = page.locator(".header");
  await expect(header).toBeHidden();
  await page.locator("#way .wy-menu").click();
  await expect(header).toBeVisible();
  await page.locator("#way .wy-menu").click();
  await expect(header).toBeHidden();
});
