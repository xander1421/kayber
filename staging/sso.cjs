const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const origin = "http://localhost:18793";
const app = origin + "/kayber/";
const plans = require("./values.json");

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || "/usr/bin/chromium",
    args: ["--enable-unsafe-swiftshader", "--use-angle=swiftshader"],
  });
  try {
    const blocked = [];
    async function login(provider) {
      const context = await browser.newContext({ serviceWorkers: "block" });
      const page = await context.newPage();
      page.setDefaultTimeout(13000);
      const name = provider === "google" ? "Google" : "GitHub";
      const authorize =
        provider === "google"
          ? "https://accounts.google.com/o/oauth2/v2/auth"
          : "https://github.com/login/oauth/authorize";
      await context.route("**/*", async (route) => {
        const url = new URL(route.request().url());
        if (url.origin === origin) return route.continue();
        const p = url.searchParams;
        if (
          url.origin + url.pathname !== authorize ||
          p.get("client_id") !== "fixture-" + provider ||
          p.get("redirect_uri") !== app + "api/callback/" + provider ||
          p.get("code_challenge_method") !== "S256"
        ) {
          blocked.push(url.origin);
          return route.abort();
        }
        const callback = new URL(p.get("redirect_uri"));
        callback.searchParams.set("state", p.get("state"));
        callback.searchParams.set("code", p.get("code_challenge"));
        return route.fulfill({
          status: 302,
          headers: { location: callback.href },
        });
      });
      await page.goto(app + "#account");
      await page.getByText("Continue with " + name, { exact: true }).click();
      await page.waitForSelector("#account[open] #sync");
      await page.waitForFunction(() =>
        document
          .querySelector("#accountStatus")
          .textContent.startsWith("Synced"),
      );
      const identity = await page.innerText("#identity");
      assert(identity.startsWith(name + " · "));
      return { page, identity };
    }
    const first = await login("google");
    const p = first.page;
    await p.keyboard.press("Escape");
    await p.click("#historyButton");
    const result = {
      layout: "QwertyUs",
      text_kind: "Natural",
      timestamp_ms: Date.now(),
      length: 65,
      time_ms: 18000,
      errors: 0,
      complexity: 10,
      speed_cpm: 216,
      accuracy: 1,
      score: 281,
      histogram: { samples: [] },
    };
    const synced = p.waitForResponse(
      (r) =>
        r.url() === app + "api/sync" &&
        r.ok() &&
        JSON.parse(r.request().postData()).rows.length === 1,
    );
    await p.setInputFiles("#historyFile", {
      name: "test.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify([result])),
    });
    await synced;
    await p.click("#closeHistory");
    await p.click("#pro");
    await p.waitForSelector("#plans button");
    await p.waitForFunction(() =>
      document.querySelector("#notice").textContent.includes("activates"),
    );
    assert.deepEqual(
      await p
        .locator("#plans button span")
        .evaluateAll((nodes) =>
          nodes.map((n) =>
            Math.round(parseFloat(n.textContent.slice(1)) * 100),
          ),
        ),
      Object.values(plans).map((x) => x.cents),
    );
    await p.click("#plans button:first-child");
    await p.waitForURL(origin + "/checkout/*");
    assert.match(await p.innerText("body"), /USD 2.99/);
    await p.click('button[value="pay"]');
    await p.click("a");
    await p.waitForSelector("#support[open] #backup");
    await p.keyboard.press("Escape");
    await p.click("#accountButton");
    await p.click("#logout");
    await p.waitForSelector('#accountButton:text("Sign in")');
    const second = await login("google");
    assert.equal(second.identity, first.identity);
    await second.page.keyboard.press("Escape");
    await second.page.click("#historyButton");
    assert.match(await second.page.innerText("#historySummary"), /^1 result/);
    await second.page.click("#closeHistory");
    await second.page.click("#pro");
    await second.page.waitForSelector("#support[open] #backup");
    const github = await login("github");
    assert.notEqual(
      github.identity.split(" · ")[1],
      first.identity.split(" · ")[1],
    );
    await github.page.keyboard.press("Escape");
    await github.page.click("#pro");
    await github.page.waitForSelector("#plans button");
    assert.equal(await github.page.isVisible("#backup"), false);
    assert.deepEqual(blocked, []);
    console.log(
      "Isolated OAuth redirects, PKCE exchange, plan prices, logout, second browser restore and provider separation passed",
    );
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
