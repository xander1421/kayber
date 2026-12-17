import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";

const adsSrc = fs.readFileSync(new URL("./ads.js", import.meta.url), "utf8");

function makeEl(tag, { width = 728, height = 90, hidden = false } = {}) {
  const classes = new Set(hidden ? ["hidden"] : []);
  const attrs = new Map();
  return {
    tagName: tag.toUpperCase(),
    dataset: {},
    children: [],
    clientWidth: width,
    clientHeight: height,
    classList: {
      add: (c) => classes.add(c),
      remove: (c) => classes.delete(c),
      toggle: (c, f) => (f === undefined ? (classes.has(c) ? classes.delete(c) : classes.add(c)) : f ? classes.add(c) : classes.delete(c)),
      contains: (c) => classes.has(c),
    },
    setAttribute: (k, v) => attrs.set(k, String(v)),
    getAttribute: (k) => attrs.get(k) ?? null,
    replaceChildren(...kids) { this.children = kids; },
    appendChild(kid) { this.children.push(kid); return kid; },
  };
}

function loadAds({ hostname = "www.alexpruteanu.cloud", width = 728, height = 90 } = {}) {
  const wrap = makeEl("aside", { hidden: true });
  const slot = makeEl("div", { width, height });
  const head = makeEl("head");
  const listeners = new Map();
  let resizes = 0;
  let observerCb = null;

  class MutationObserver {
    constructor(cb) { observerCb = cb; }
    observe() {}
    disconnect() { observerCb = null; }
  }

  const sandbox = {
    URL,
    console,
    Event: class Event { constructor(type) { this.type = type; } },
    MutationObserver,
    location: { hostname },
    document: {
      head,
      getElementById: (id) => (id === "ad-slot-bottom-wrap" ? wrap : id === "ad-slot-bottom" ? slot : null),
      createElement: (tag) => makeEl(tag),
      addEventListener: (ev, fn) => listeners.set(ev, fn),
    },
    window: null,
  };
  sandbox.window = sandbox;
  sandbox.dispatchEvent = (ev) => { if (ev.type === "resize") resizes++; };
  vm.runInNewContext(adsSrc, sandbox);
  listeners.get("DOMContentLoaded")?.();
  return {
    win: sandbox,
    wrap,
    slot,
    head,
    resizes: () => resizes,
    triggerObserver: () => observerCb?.(),
  };
}

test("refuses official banner off www.alexpruteanu.cloud", () => {
  const env = loadAds({ hostname: "localhost" });
  env.win.__keybrSetFreeBanner(true);
  assert.equal(env.wrap.classList.contains("hidden"), true);
  assert.equal(env.head.children.length, 0);
});

test("keeps arbitrary provider_script_url blocked when kayberBilling is set", () => {
  const env = loadAds();
  env.win.kayberBilling = true;
  env.win.__keybrSetAdsConfig({ enabled: true, provider_script_url: "https://evil.example/ad.js" });
  assert.equal(env.head.children.length, 0);
});

test("mounts pinned AdSense slot once for free user on official host and hides when Pro activates", () => {
  const env = loadAds();
  const baseResizes = env.resizes();
  env.win.__keybrSetFreeBanner(true);
  env.win.__keybrSetFreeBanner(true);
  assert.equal(env.wrap.classList.contains("hidden"), false);
  assert.equal(env.head.children.length, 1);
  assert.equal(
    env.head.children[0].src,
    "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js?client=ca-pub-9277515697591580",
  );
  assert.equal(env.head.children[0].crossOrigin, "anonymous");
  assert.equal(env.slot.children.length, 1);
  assert.equal(env.slot.children[0].getAttribute("data-ad-slot"), "7225781992");
  assert.equal(env.win.adsbygoogle.length, 1);
  assert.equal(env.resizes(), baseResizes + 1);

  env.win.kayberPro = true;
  env.win.__keybrSetFreeBanner(false);
  assert.equal(env.wrap.classList.contains("hidden"), true);
  assert.equal(env.slot.children.length, 0);
  assert.equal(env.resizes(), baseResizes + 2);
});

test("never loads script when already Pro", () => {
  const env = loadAds();
  env.win.kayberPro = true;
  env.win.__keybrSetFreeBanner(true);
  assert.equal(env.wrap.classList.contains("hidden"), true);
  assert.equal(env.head.children.length, 0);
});

test("collapses when AdSense marks slot unfilled or script fails to load", () => {
  const env1 = loadAds();
  env1.win.__keybrSetFreeBanner(true);
  env1.slot.children[0].setAttribute("data-ad-status", "unfilled");
  env1.triggerObserver();
  assert.equal(env1.wrap.classList.contains("hidden"), true);
  assert.equal(env1.slot.children.length, 0);

  const env2 = loadAds();
  env2.win.__keybrSetFreeBanner(true);
  env2.head.children[0].onerror();
  assert.equal(env2.wrap.classList.contains("hidden"), true);
  assert.equal(env2.slot.children.length, 0);
});

test("skips mount when viewport CSS collapses slot to 0x0", () => {
  const env = loadAds({ width: 0, height: 0 });
  env.win.__keybrSetFreeBanner(true);
  assert.equal(env.wrap.classList.contains("hidden"), true);
  assert.equal(env.head.children.length, 0);
});
