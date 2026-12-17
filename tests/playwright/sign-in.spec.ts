import { test, expect } from "@playwright/test";
import { waitForHtmx } from "./helpers";

// rivet: verifies REQ-AUTH-005
// The header's Sign in link sends the view shown at the click as back. The
// fixture has no [auth], so /api/me is answered here as "auth on, nobody
// signed in", and /auth/login is caught before it would leave for a provider.

test("Sign in sends the current view as back", async ({ page }) => {
  await page.route("**/api/me", (r) => r.fulfill({ json: { auth: true, user: null } }));
  let asked = "";
  await page.route("**/auth/login**", (r) => {
    asked = r.request().url();
    return r.fulfill({ status: 200, body: "caught" });
  });
  await page.goto("/#machines");
  await waitForHtmx(page);
  const link = page.locator("#who a", { hasText: "Sign in" });
  await expect(link).toBeVisible();
  await link.click();
  await expect.poll(() => asked).toContain("auth/login?back=");
  expect(new URL(asked).searchParams.get("back")).toBe("/#machines");
});

// rivet: verifies REQ-AUTH-005
// A fragment is the attacker's to choose (a crafted link, or a view after
// sign-in). The router only compares it with the views' fixed names, and a
// machine name from it is only a membership test on the server: markup in it
// never runs and never reaches the page.
for (const hash of [
  "#<img src=x onerror=window.__pwned=1>",
  "#machines/%3Cimg%20src%3Dx%20onerror%3Dwindow.__pwned%3D1%3E",
  "#machines/x%22%3E%3Cimg%20src%3Dx%20onerror%3Dwindow.__pwned%3D1%3E?range=7d",
]) {
  test(`markup in the fragment does not run: ${hash.slice(0, 24)}`, async ({ page }) => {
    await page.goto("/" + hash);
    await waitForHtmx(page);
    await page.waitForTimeout(500);
    expect(await page.evaluate(() => (window as any).__pwned)).toBeUndefined();
    expect(await page.locator("img[onerror]").count()).toBe(0);
    // an unknown view opens a known one
    await expect(page.locator(".nav-btn.active")).toHaveCount(1);
  });
}
