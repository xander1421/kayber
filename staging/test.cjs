const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const origin = "http://localhost:18793";
(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || "/usr/bin/chromium",
    args: ["--enable-unsafe-swiftshader", "--use-angle=swiftshader"],
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(13000);
    const external = [];
    await page
      .context()
      .route("**/*", (route) =>
        new URL(route.request().url()).origin === origin
          ? route.continue()
          : route.abort(),
      );
    page.on("request", (r) => {
      if (/^https?:/.test(r.url()) && new URL(r.url()).origin !== origin)
        external.push(r.url());
    });
    page.on("pageerror", (e) => console.log(e.message));
    page.on("dialog", (d) => d.accept());
    const c = await page.context().newCDPSession(page);
    await c.send("WebAuthn.enable");
    await c.send("WebAuthn.addVirtualAuthenticator", {
      options: {
        protocol: "ctap2",
        transport: "internal",
        hasResidentKey: true,
        hasUserVerification: true,
        isUserVerified: true,
        automaticPresenceSimulation: true,
      },
    });
    await page.goto(origin + "/kayber/#support");
    await page.waitForSelector("#support[open]");
    assert.equal(new URL(page.url()).hash, "");
    await page.reload();
    await page.waitForSelector("#boot-overlay", { state: "detached" });
    assert.equal(await page.isVisible("#support"), false);
    await page.click("#pro");
    await page.check("#hideSupport");
    await page.click("#close");
    await page.reload();
    await page.waitForSelector("#boot-overlay", { state: "detached" });
    await page.evaluate(() => (location.hash = "support"));
    await page.waitForFunction(() => location.hash === "");
    assert.equal(await page.isVisible("#support"), false);
    await page.click("#pro");
    assert(await page.isChecked("#hideSupport"));
    await page.uncheck("#hideSupport");
    console.log(
      "Support link consumed, reload stayed closed and opt-out persisted",
    );
    await page.click("#plans button:first-child");
    await page.click('button[value="cancel"]');
    await page.waitForSelector("#boot-overlay", { state: "detached" });
    await page.click("#pro");
    await page.waitForSelector("#plans button:first-child");
    assert.equal(await page.isVisible("#backup"), false);
    await page.keyboard.press("Escape");
    console.log("Canceled guest checkout stayed locked");
    await page.click("#accountButton");
    await page.getByText("Create a passkey account", { exact: true }).click();
    await page.waitForSelector("#account[open] #sync");
    try {
      await page.keyboard.press("Escape");
      await page.click("#pro");
      await page.waitForFunction(() =>
        document.querySelector("#notice").textContent.includes("activates"),
      );
      await page.click("#plans button:first-child");
      await page.click('button[value="pay"]');
      await page.click("a");
      await page.waitForSelector("#support[open] #backup");
      console.log("Activated", await page.innerText("#notice"));
      await page.fill("#password", "test-only-staging-passphrase");
      await page.click("#save");
      await page.waitForFunction(() =>
        document.querySelector("#notice").textContent.includes("backup saved"),
      );
      await page.reload();
      await page.waitForSelector("#boot-overlay", { state: "detached" });
      assert.equal(await page.isVisible("#support"), false);
      await page.click("#pro");
      await page.waitForSelector("#support[open] #backup");
      await page.fill("#password", "wrong-passphrase");
      await page.click("#load");
      await page.waitForFunction(() =>
        document
          .querySelector("#notice")
          .textContent.includes("Cannot unlock backup"),
      );
      await page.fill("#password", "test-only-staging-passphrase");
      await page.click("#load");
      await page.waitForFunction(() =>
        document
          .querySelector("#notice")
          .textContent.includes("results merged"),
      );
      console.log("Restored", await page.innerText("#notice"));
      await page.click("#remove");
      await page.waitForFunction(() =>
        document
          .querySelector("#notice")
          .textContent.includes("backup deleted"),
      );
      assert.deepEqual(external, []);
    } finally {
      await page.goto(origin + "/kayber/#account");
      await page.click("#account details summary");
      await page.click("#deleteAccount");
      await page.waitForSelector('#accountButton:text("Sign in")');
    }
    console.log("OK");
  } catch (e) {
    console.error(e);
    process.exitCode = 1;
  } finally {
    await browser.close();
  }
})();
