import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { chromium, webkit } from "playwright";
import axe from "axe-core";

const origin = "https://sideporch.app";
const live = process.argv.includes("--live");

async function open(browser, options = {}, mode = "automated") {
  const page = await browser.newPage({ reducedMotion: "reduce", ...options });
  page.setDefaultTimeout(7500);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  // Intercept the production address locally. Never send events during a test,
  // even if the page regresses and starts counting browser automation.
  await page.route("**/*", async route => {
    const url = new URL(route.request().url());
    if (url.pathname.startsWith("/_events/") || url.origin !== origin) {
      errors.push("Unexpected request to " + url);
      return route.abort();
    }
    if (live) return route.continue();
    let path = url.pathname;
    if (path.endsWith("/")) path += "index.html";
    const file = new URL("../public" + path, import.meta.url);
    return route.fulfill({ path: file.pathname });
  });
  if (mode !== "automated") {
    assert.ok(!live);
    await page.addInitScript(mode => {
      Object.defineProperties(navigator, {
        webdriver: { value: false },
        doNotTrack: { value: mode === "dnt" ? "1" : null },
        globalPrivacyControl: { value: mode === "gpc" },
      });
      const fetch = window.fetch;
      window.counts = [];
      window.fetch = (input, init) => {
        if (typeof input === "string" && input.startsWith("/_events/")) {
          window.counts.push([input, init]);
          return Promise.reject(Error("Offline"));
        }
        return fetch(input, init);
      };
      // Exercise homepage link tracking without leaving the example.
      document.addEventListener("click", e => {
        if (e.target.closest("a")) e.preventDefault();
      });
    }, mode);
  }
  await page.goto(origin + "/#try");
  await page.evaluate(() => document.fonts.ready);
  return { page, finish: async () => { await page.close(); assert.deepEqual(errors, []); } };
}

async function accessibility(page) {
  await page.evaluate(axe.source);
  const failures = await page.evaluate(async () => (await axe.run(document)).violations
    .map(v => [v.id, v.nodes.map(n => [n.target, n.failureSummary])]));
  assert.deepEqual(failures, []);
}

async function keyboard(browser) {
  const { page, finish } = await open(browser, { viewport: { width: 1440, height: 900 } });
  assert.equal(await page.locator("link[rel=canonical]").getAttribute("href"), origin + "/");
  for (const href of ["https://nheer.io/?v=1", "https://sideporch-demo.fly.dev",
    "https://github.com/niklas-heer/sideporch", origin + "/docs/", origin + "/docs/get-started/install/"]) {
    assert.ok(await page.locator(`a[href="${href}"]`).count(), href);
  }
  await accessibility(page);
  await page.locator("#reset-chat").focus();
  const keys = async (...keys) => { for (const key of keys) await page.keyboard.press(key); };
  await keys("Tab", "Enter", "Tab");
  assert.equal(await page.locator(":focus").getAttribute("aria-label"), "Reply to Mara");
  await page.keyboard.type("    ");
  assert.ok(await page.locator(".composer button").first().isDisabled());
  await page.keyboard.type("<b>/yes</b>");
  await keys("Enter");
  const thread = page.locator(".thread").first();
  assert.equal(await thread.locator("li").last().innerText(), "You <b>/yes</b>");
  assert.equal(await thread.locator("li").last().locator("b").count(), 1);
  assert.match(await thread.locator("summary").innerText(), /3 replies/);
  assert.ok(!await page.locator("#search").isVisible());
  await keys("Tab", "Tab", "Tab", "Space", "Shift+Tab", "Space", "Tab", "Tab", "Enter");
  assert.match(await page.locator(".verdict").innerText(), /Pizza Nonna wins/);
  assert.match(await page.locator("#transfer").innerText(), /Yours went to Pizza Nonna/);
  await keys("Tab", "Enter");
  assert.equal(await page.locator(":focus").innerText(), "Ramen Ichi");
  await page.locator("#reset-chat").click();
  assert.ok(!await thread.locator("textarea").isVisible());
  assert.equal(await thread.locator("li").count(), 2);
  assert.ok(await page.locator("#vote").isDisabled());
  await page.keyboard.press("/");
  const input = page.locator("#search-input");
  await keys("ArrowDown");
  assert.equal(await page.locator(":focus").innerText(), "Install Sideporch");
  await keys("ArrowUp");
  assert.ok(await input.evaluate(el => el === document.activeElement));
  await input.fill("polls");
  await page.locator("#search-results a strong").first().waitFor();
  assert.match(await page.locator("#search-results a").first().innerText(), /polls/i);
  await accessibility(page);
  await input.fill("");
  assert.equal(await page.locator("#search-results a").first().innerText(), "Install Sideporch");
  await keys("Escape");
  await finish();
}

async function touch(browser) {
  const { page, finish } = await open(browser, {
    viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme: "dark",
  });
  const thread = page.locator(".thread").last();
  await thread.locator("summary").tap();
  await thread.locator("textarea").fill("See you at six!");
  await thread.locator("button").tap();
  assert.equal(await thread.locator("li").last().innerText(), "You See you at six!");
  const options = page.locator(".option");
  await options.nth(2).tap();
  await page.locator("#vote").tap();
  assert.match(await page.locator(".verdict").innerText(), /tie/);
  await page.locator("#change").tap();
  await options.nth(0).tap();
  await options.nth(2).tap();
  assert.equal(await options.nth(0).getAttribute("aria-label"), "Ramen Ichi, rank 1");
  await page.locator("#vote").tap();
  assert.match(await page.locator(".verdict").innerText(), /Ramen Ichi wins/);
  if (browser.browserType() === chromium) await accessibility(page);
  await page.reload();
  assert.equal(await thread.locator("li").count(), 1);
  await finish();
}

async function layouts(browser) {
  const { page, finish } = await open(browser);
  await page.locator(".thread summary").first().click();
  await page.locator(".composer textarea").first().fill("X".repeat(500));
  await page.locator(".composer button").first().click();
  for (const width of [320, 360, 390, 412, 480, 513, 641, 768, 960, 961, 1024, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    const overflow = await page.evaluate(() => [...document.querySelectorAll("body,.bar,#try,.msg,.composer,.poll,.thread,.option")]
      .filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.id || el.tagName));
    assert.deepEqual(overflow, [], `${width}px`);
  }
  await finish();
  // 1280 pixels at 200% zoom, and the docs with their menu, tables and code.
  for (const path of ["/", "/changelog/", "/docs/", "/docs/using/polls/", "/docs/integrations/automations/api/", "/404.html"]) {
    for (const [width, colorScheme] of [[320, "light"], [640, "light"], [390, "dark"], [1440, "light"]]) {
      const { page, finish } = await open(browser, { viewport: { width, height: 450 }, colorScheme });
      await page.goto(origin + path);
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${path} at ${width}px`);
      if (browser.browserType() === chromium) await accessibility(page);
      await finish();
    }
  }
  const fallback = await open(browser, { javaScriptEnabled: false });
  assert.ok(await fallback.page.locator("noscript").isVisible());
  assert.ok(await fallback.page.locator(".cta a").last().isVisible());
  assert.ok(await fallback.page.locator("#install code").first().isVisible());
  assert.ok(!await fallback.page.locator("[data-copy]").first().isVisible());
  await fallback.page.goto(origin + "/docs/using/polls/");
  assert.ok(await fallback.page.locator(".prose h1").isVisible());
  await fallback.page.goto(origin + "/changelog/");
  await fallback.page.locator(".release-index summary").click();
  await fallback.page.locator('.release-index a[href="#v0.8.0"]').click();
  assert.equal(await fallback.page.locator(":target").getAttribute("id"), "v0.8.0");
  assert.ok(await fallback.page.getByRole("heading", { name: "Before you upgrade" }).first().isVisible());
  await fallback.finish();
}

async function changelog(browser) {
  const { page, finish } = await open(browser);
  await page.locator('.bar a[href$="/changelog/"]').click();
  assert.equal(page.url(), origin + "/changelog/");
  if (!live) {
    // The app can show a draft. The website must only list dated releases.
    const source = await readFile(new URL("../data/changelog.toml", import.meta.url), "utf8");
    const published = source.split(/^\[\[release\]\]/m).slice(1)
      .filter(entry => /^date\s*=/m.test(entry))
      .map(entry => "v" + entry.match(/^version\s*=\s*"([^"]+)"/m)[1]);
    assert.deepEqual(await page.locator("article h2").evaluateAll(nodes => nodes.map(n => n.id)), published);
    assert.deepEqual(await page.locator(".release-index a").evaluateAll(nodes => nodes.map(n => n.hash.slice(1))), published);
    assert.equal(await page.locator("article:has(.latest) h2").innerText(), published[0]);
    assert.equal(await page.locator("article:not(:first-child) .shot").count(), 0);
  }
  await page.locator('h2 a[href="#v0.7.8"]').press("Enter");
  await page.waitForURL(origin + "/changelog/#v0.7.8");
  assert.equal(await page.locator(":target").innerText(), "v0.7.8");
  await page.keyboard.press("/");
  await page.locator("#search-input").fill("changelog");
  await page.locator('#search-results a[href*="/changelog/"]').first().waitFor();
  await finish();
}

async function privacy(browser) {
  for (const mode of ["normal", "dnt", "gpc"]) {
    const { page, finish } = await open(browser, {}, mode);
    await page.locator(".thread summary").first().click();
    for (let i = 0; i < 2; i++) {
      await page.locator("textarea").first().fill("This stays in my tab");
      await page.locator(".composer button").first().click();
      await page.locator(".option").nth(i).click();
      await page.locator("#vote").click();
      await page.locator("#change").click();
    }
    for (const selector of [".pitch .cta a[href*=fly]", ".pitch .cta a[href*=install]", ".bar a[href$='docs/']", ".bar a[href*=github]"]) {
      await page.locator(selector).click();
    }
    const names = mode === "normal" ? ["view", "reply", "vote", "demo", "install", "docs", "github"] : [];
    assert.deepEqual(await page.evaluate(() => window.counts), names.map(name => [`/_events/${name}/`, {
      method: "POST", headers: { "X-Site-Event": "1" }, credentials: "omit",
      referrerPolicy: "no-referrer", redirect: "error", keepalive: true,
    }]));
    await finish();
  }
}

if (live) {
  // The UI can still work when the deployed middleware fails to start.
  // Check routing without incrementing the daily totals.
  const endpoint = origin + "/_events/view/";
  for (const [source, expected] of [[origin, 204], ["https://example.org", 403]]) {
    const response = await fetch(endpoint, {
      method: "POST",
      headers: { Origin: source, "Sec-Fetch-Site": "same-origin", "X-Site-Event": "1", DNT: "1" },
      redirect: "error",
      signal: AbortSignal.timeout(10000),
    });
    assert.equal(response.status, expected, "Live counter endpoint");
  }
}

for (const engine of [chromium, webkit]) {
  const browser = await engine.launch();
  try {
    if (engine === chromium) {
      await keyboard(browser);
      await layouts(browser);
      await changelog(browser);
      if (!live) await privacy(browser);
    }
    await touch(browser);
    console.log(engine.name(), live ? "live" : "local", "passed");
  } finally { await browser.close(); }
}
