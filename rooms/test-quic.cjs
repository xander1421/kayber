const { chromium } = require("playwright");
const assert = require("node:assert/strict");
// Run from the repository root against the local HTTP/3 server.
(async () => {
  const b = await chromium.launch({
    executablePath: process.env.CHROMIUM,
    args: ["--enable-quic"],
  });
  try {
    const pin = process.env.KAYBER_PIN;
    assert(pin, "Set KAYBER_PIN to the JSON array printed by the local server");
    const root = process.env.KAYBER_STAGING
      ? "http://localhost:18793/kayber/"
      : "http://127.0.0.1:8080/";
    async function page(id) {
      const p = await b.newPage();
      p.on("pageerror", (e) => console.error(e));
      await p.goto(root + "keybr-rs.svg" + (id || ""));
      if (pin)
        await p.evaluate(
          (pin) => sessionStorage.setItem("kayber-local-pin", pin),
          pin,
        );
      await p.evaluate(require("fs").readFileSync("web/rooms.js", "utf8"));
      await p.evaluate(() => {
        window.progress = (action, n = 0) => kayberRoom(action, n);
        window.last = () => {
          let m = progress("poll");
          if (m) window.state = JSON.parse(m);
          return window.state || {};
        };
      });
      return p;
    }
    const send = (p, action, n) =>
      p.evaluate(([a, n]) => progress(a, n), [action, n]);
    const wait = (p, predicate) =>
      p.waitForFunction(predicate, null, { timeout: 7000 });
    const racers = [await page()];
    const host = racers[0];
    await send(host, "create");
    await wait(host, () => last().players?.length === 1);
    const hash = new URL(host.url()).hash;
    assert.match(hash, /^#room=[a-f0-9]{32}$/);
    racers.push(
      ...(await Promise.all(Array.from({ length: 9 }, () => page(hash)))),
    );
    await wait(host, () => last().players?.length === 10);
    console.log("10 connected");
    assert.equal(await send(host, "link"), host.url());
    assert.equal(await send(racers[1], "stream"), "Stream tools unavailable.");
    const popup = host.waitForEvent("popup");
    assert.equal(await send(host, "stream"), "");
    const board = await popup;
    await board.locator("input").fill("<Fast & Free>");
    await board.locator("#rounds").selectOption("3");
    await board.locator("select").first().selectOption({ label: "Orange" });
    assert.equal(await board.locator("main > svg > g[transform]").count(), 10);
    await board.locator("#capture").click();
    assert.equal(await board.locator("section").isVisible(), false);
    await board.keyboard.press("Escape");
    assert.equal(await board.locator("section").isVisible(), true);
    assert.equal(await board.locator("#save").isEnabled(), false);
    const extra = await page(hash);
    await wait(extra, () => /full|closed|lost/.test(last().status));
    await extra.close();
    console.log("11th refused");
    await send(racers[1], "start");
    await host.waitForTimeout(450);
    assert.equal(await host.evaluate(() => last().round), 0);
    await send(host, "start");
    await wait(host, () => last().round === 1);
    const len = await host.evaluate(() => last().text.length);
    await send(racers[1], "progress", 3);
    await host.waitForTimeout(400);
    assert.equal(
      await host.evaluate(() => last().players.reduce((a, p) => a + p.pos, 0)),
      0,
    );
    await host.waitForTimeout(3700);
    await send(host, "progress", 8);
    await wait(racers[1], () => last().players[0].pos === 8);
    console.log("guest start and early input ignored, live progress received");
    await host.waitForTimeout(3400);
    await Promise.all(racers.map((p) => send(p, "progress", len)));
    await wait(host, () => last().ended);
    assert(
      await host.evaluate(() => last().players.every((p) => p.finish > 0)),
    );
    console.log("10 finished");
    assert.match(
      await board.locator("main").textContent(),
      /Standings · 1 \/ 3/,
    );
    async function download(id) {
      const file = board.waitForEvent("download");
      await board.locator(id).click();
      return require("fs").readFileSync(await (await file).path(), "utf8");
    }
    const csv = await download("#results");
    assert.equal(csv.split("\r\n").length, 11);
    assert.match(csv, /^1,\d+,\d+,\d+,10$/m);
    const svg = await download("#save");
    assert.match(svg, /&lt;Fast &amp; Free&gt;/);
    assert.equal(svg.includes(hash), false);
    assert.equal(svg.includes("<script"), false);
    const replay = await b.newPage();
    await replay.goto(
      "data:image/svg+xml;charset=utf-8," + encodeURIComponent(svg),
    );
    assert.equal(await replay.locator("parsererror").count(), 0);
    assert.equal(await replay.locator("animate").count(), 10);
    assert.equal(
      await replay.evaluate(() => {
        const root = document.documentElement;
        const bar = document.querySelector("animate").parentElement;
        root.pauseAnimations();
        root.setCurrentTime(0);
        const start = bar.width.animVal.value;
        root.setCurrentTime(180);
        return start === 0 && bar.width.animVal.value === 212;
      }),
      true,
    );
    await replay.close();
    console.log("OBS capture, branding, standings, CSV and animated replay OK");
    for (const round of [2, 3]) {
      await send(host, "start");
      await host.waitForFunction((round) => last().round === round, round, {
        timeout: 7000,
      });
      const length = await host.evaluate(() => last().text.length);
      await host.waitForTimeout(3700 + length * 30);
      await Promise.all(racers.map((p) => send(p, "progress", length)));
      await wait(host, () => last().ended);
    }
    assert.match(await board.locator("main").textContent(), /Final standings/);
    const results = (await download("#results")).trim().split("\r\n").slice(1);
    assert.equal(results.length, 30);
    const totals = new Map();
    for (const row of results) {
      const [, id, , , points] = row.split(",").map(Number);
      totals.set(id, (totals.get(id) || 0) + points);
    }
    const first = board.locator("main > svg > g[transform]").first();
    assert.equal(
      Number(await first.locator("text").last().textContent()),
      Math.max(...totals.values()),
    );
    console.log("Three-round series scores verified");
    const next = await host.evaluate(() => last().players[1].id);
    await host.close();
    await Promise.all(
      racers.slice(1).map((p) => wait(p, () => last().players?.length === 9)),
    );
    const ids = await Promise.all(
      racers.slice(1).map((p) => p.evaluate(() => last().me)),
    );
    await send(racers[ids.indexOf(next) + 1], "start");
    await wait(racers[1], () => last().round === 4);
    console.log("host transfer and rematch OK");
    await Promise.all(racers.slice(1).map((p) => send(p, "leave")));
    const pair = racers.slice(1, 3);
    await Promise.all(pair.map((p) => send(p, "match")));
    await Promise.all(
      pair.map((p) => wait(p, () => last().players?.length === 2)),
    );
    console.log("match OK");
    // Live Streamer-vs-Crowd PvP (v4): host, viewer joins, OBS Crowd Wave, start, progress, finish, rematch.
    await Promise.all(pair.map((p) => send(p, "leave")));
    const streamer = pair[0];
    await send(streamer, "hostStream");
    await wait(streamer, () => last().crowd >= 1 && last().me === 3);
    const streamLink = await send(streamer, "link");
    assert.match(streamLink, /#stream=[a-f0-9]{16}$/);
    const streamHash = new URL(streamLink).hash;
    const streamPopup = streamer.waitForEvent("popup");
    assert.equal(await send(streamer, "stream"), "");
    const crowdBoard = await streamPopup;
    const viewer = await page(streamHash);
    await wait(viewer, () => last().crowd >= 2 && last().players?.length === 3);
    await send(streamer, "start");
    await Promise.all([
      wait(streamer, () => last().round === 1),
      wait(viewer, () => last().round === 1),
    ]);
    const slen = await viewer.evaluate(() => last().text.length);
    await streamer.waitForTimeout(3700);
    await send(streamer, "progress", 5);
    await wait(streamer, () => last().players.find((p) => p.id === 3)?.pos === 5);
    await send(viewer, "progress", 8);
    await wait(viewer, () => last().players.find((p) => p.id === 3)?.pos === 5);
    await wait(crowdBoard, () =>
      document.querySelector("main")?.textContent?.includes("BEATING STREAMER"),
    );
    await streamer.waitForTimeout(slen * 30);
    await Promise.all([
      send(viewer, "progress", slen),
      send(streamer, "progress", slen),
    ]);
    await Promise.all([
      wait(viewer, () => last().ended),
      wait(streamer, () => last().ended),
    ]);
    // Multi-round rematch on the same live stream connections without reconnecting!
    await send(streamer, "start");
    await Promise.all([
      wait(streamer, () => last().round === 2),
      wait(viewer, () => last().round === 2),
    ]);
    await viewer.close();
    await send(streamer, "leave");
    console.log("live stream PvP + 100k OBS Crowd Wave + rematch OK");

    // Password-protected private room: link, wrong/right password, kick, ban, unban, unlock.
    const modHost = await page();
    await send(modHost, "create", "s3cr3t!");
    await wait(modHost, () => last().players?.length === 1 && last().locked === true);
    const modLink = await send(modHost, "link");
    assert.match(modLink, /#room=[a-f0-9]{32}$/);
    assert.equal(modLink.includes("s3cr3t"), false);
    const modHash = new URL(modLink).hash;

    const guest = await page(modHash);
    await wait(guest, () => last().auth_required === true && /password/i.test(last().status));
    await send(guest, "unlock", "wrong-pass");
    await wait(guest, () => last().auth_required === true && /wrong/i.test(last().status));
    await send(guest, "unlock", "s3cr3t!");
    await Promise.all([
      wait(guest, () => last().players?.length === 2 && last().locked === true),
      wait(modHost, () => last().players?.length === 2),
    ]);
    const guestId = await guest.evaluate(() => last().me);

    // Non-host kick/ban/password changes must be ignored.
    await send(guest, "kick", 1);
    await send(guest, "ban", 1);
    await send(guest, "setPassword", "");
    await modHost.waitForTimeout(300);
    assert.equal(await modHost.evaluate(() => last().players?.length), 2);
    assert.equal(await modHost.evaluate(() => last().locked), true);

    // Host kicks guest -> guest receives removal notice and CAN rejoin.
    await send(modHost, "kick", guestId);
    await Promise.all([
      wait(modHost, () => last().players?.length === 1),
      wait(guest, () => /removed/i.test(last().status)),
    ]);
    await guest.goto(root + "keybr-rs.svg" + modHash);
    await guest.evaluate(require("fs").readFileSync("web/rooms.js", "utf8"));
    await guest.evaluate(() => {
      window.progress = (action, n = 0) => kayberRoom(action, n);
      window.last = () => {
        let m = progress("poll");
        if (m) window.state = JSON.parse(m);
        return window.state || {};
      };
    });
    await wait(guest, () => last().auth_required === true);
    await send(guest, "unlock", "s3cr3t!");
    await wait(modHost, () => last().players?.length === 2);
    const guestId2 = await guest.evaluate(() => last().me);

    // Host bans guest -> guest disconnected with ban notice, host gets banned list, rejoin blocked.
    await send(modHost, "ban", guestId2);
    await Promise.all([
      wait(modHost, () => last().players?.length === 1 && last().banned?.length === 1),
      wait(guest, () => /banned/i.test(last().status)),
    ]);
    const banId = await modHost.evaluate(() => last().banned[0].id);
    await guest.goto(root + "keybr-rs.svg" + modHash);
    await guest.evaluate(require("fs").readFileSync("web/rooms.js", "utf8"));
    await guest.evaluate(() => {
      window.progress = (action, n = 0) => kayberRoom(action, n);
      window.last = () => {
        let m = progress("poll");
        if (m) window.state = JSON.parse(m);
        return window.state || {};
      };
    });
    await wait(guest, () => /banned/i.test(last().status) && !last().auth_required);

    // Host unbans guest -> banned list clears -> guest rejoins with password.
    await send(modHost, "unban", banId);
    await wait(modHost, () => !last().banned?.length);
    await guest.goto(root + "keybr-rs.svg" + modHash);
    await guest.evaluate(require("fs").readFileSync("web/rooms.js", "utf8"));
    await guest.evaluate(() => {
      window.progress = (action, n = 0) => kayberRoom(action, n);
      window.last = () => {
        let m = progress("poll");
        if (m) window.state = JSON.parse(m);
        return window.state || {};
      };
    });
    await wait(guest, () => last().auth_required === true);
    await send(guest, "unlock", "s3cr3t!");
    await wait(modHost, () => last().players?.length === 2);

    // Host removes password -> another guest joins without password.
    await send(modHost, "setPassword", "");
    await wait(modHost, () => last().locked === false);
    const guest2 = await page(modHash);
    await wait(modHost, () => last().players?.length === 3);
    await Promise.all([modHost.close(), guest.close(), guest2.close()]);
    console.log("password protection, kick, ban, unban and unlock OK");

    // Password-protected 100k live stream PvP.
    const lockedHost = await page();
    await send(lockedHost, "hostStream", "subsonly");
    await wait(lockedHost, () => last().crowd >= 1 && last().me === 3 && last().locked === true);
    const lockedStreamHash = new URL(await send(lockedHost, "link")).hash;
    const lockedViewer = await page(lockedStreamHash);
    await wait(lockedViewer, () => last().auth_required === true);
    await send(lockedViewer, "unlock", "subsonly");
    await wait(lockedViewer, () => last().crowd >= 2 && last().players?.length === 3);
    await Promise.all([lockedHost.close(), lockedViewer.close()]);
    console.log("password-protected 100k stream PvP OK");
  } finally {
    await b.close();
  }
})();
