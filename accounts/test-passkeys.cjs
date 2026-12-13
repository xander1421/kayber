const { chromium } = require("playwright");
const assert = require("node:assert/strict");
(async () => {
  const b = await chromium.launch({ executablePath: "/usr/bin/chromium" });
  try {
    const base = "http://localhost:18793/kayber/api/";
    const p = await b.newPage();
    const c = await p.context().newCDPSession(p);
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
    await p.goto(base + "none");
    const results = await p.evaluate(async (base) => {
      const api = async (name, data = {}) => {
        const r = await fetch(base + name, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(data),
        });
        const j = await r.json();
        if (!r.ok) throw Error(name + " " + r.status);
        return j;
      };
      const credential = async (kind) => {
        const o = await api("begin", { kind });
        const cred =
          kind === "register"
            ? await navigator.credentials.create({
                publicKey: PublicKeyCredential.parseCreationOptionsFromJSON(o),
              })
            : await navigator.credentials.get({
                publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(o),
              });
        return api("finish", { response: cred.toJSON() });
      };
      const user = await credential("register");
      try {
        const record = {
          timestamp_ms: Date.now(),
          speed_cpm: 201,
          histogram: { samples: [] },
        };
        await api("sync", { uid: user.uid, cursor: 0, rows: [record, record] });
        await api("logout");
        const out = await api("session");
        const again = await credential("login");
        const data = await api("sync", { uid: again.uid, cursor: 0, rows: [] });
        return [user.uid === again.uid, out.account, data.results.length];
      } finally {
        await api("delete", { uid: user.uid });
      }
    }, base);
    console.log(results);
    assert.deepEqual(results, [true, null, 1]);
  } finally {
    await b.close();
  }
})();
