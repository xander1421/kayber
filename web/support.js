// Only official hosts contact the billing service, on explicit user request.
const staging = globalThis.location?.origin === "http://localhost:18793";
const endpoint = staging ? "/support" : ["www.alexpruteanu.cloud", "kayber.vercel.app"].includes(globalThis.location?.hostname)
  ? "https://kayber-support-production.alexpruteanu.workers.dev" : "";
const plans = {
  monthly: ["Pro monthly", "$2.99 / month"],
  annual: ["Pro annual", "$24 / year"],
  founder: ["Lifetime supporter", "$39 once"],
  colors: ["Web color pack", "$4 once"],
};

async function crypt(password, salt) {
  const raw = await crypto.subtle.importKey("raw", new TextEncoder().encode(password), "PBKDF2", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({name:"PBKDF2", salt, iterations:600000, hash:"SHA-256"},
    raw, {name:"AES-GCM", length:256}, false, ["encrypt","decrypt"]);
}

export async function seal(json, password) {
  const blob = new Blob([json]);
  if (blob.size > 16000000) throw Error("History exceeds 16 MB. Use local export instead.");
  const compressed = await new Response(blob.stream().pipeThrough(new CompressionStream("gzip"))).arrayBuffer();
  if (compressed.byteLength > 749900) throw Error("Backup too large. Use local export instead.");
  const salt = crypto.getRandomValues(new Uint8Array(16));
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const data = await crypto.subtle.encrypt({name:"AES-GCM", iv}, await crypt(password, salt), compressed);
  const packed = new Uint8Array(await new Blob([salt,iv,data]).arrayBuffer());
  let bytes = "";
  for (let i = 0; i < packed.length; i += 8192) bytes += String.fromCharCode(...packed.subarray(i,i+8192));
  return btoa(bytes);
}

export async function unseal(encoded, password) {
  const data = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
  const compressed = await crypto.subtle.decrypt({name:"AES-GCM",iv:data.slice(16,28)},
    await crypt(password,data.slice(0,16)), data.slice(28));
  const stream = new Blob([compressed]).stream().pipeThrough(new DecompressionStream("gzip"));
  const reader = stream.getReader();
  const chunks = [];
  let size = 0;
  for (;;) {
    const {done,value} = await reader.read();
    if (done) return new Blob(chunks).text();
    size += value.length;
    if (size > 16000000) { await reader.cancel(); throw Error("Backup too large."); }
    chunks.push(value);
  }
}

export function installSupport(handle, uid) {
  // Never load user-configured third-party JavaScript on the checkout origin.
  if (endpoint) window.kayberBilling = true;
  const dialog = document.querySelector("#support");
  const el = id => dialog.querySelector("#" + id);
  const status = el("notice");
  let key = "", plan = "", version = null;
  let entitledKnown = false, purchasePending = false;
  const syncFreeBanner = () => {
    window.__keybrSetFreeBanner?.(entitledKnown && !window.kayberPro && !purchasePending);
  };
  const api = async (action, body = {}) => {
    const linked = uid && action !== "plans";
    const res = await fetch(linked ? "/kayber/api/billing" : endpoint + "/" + action, {method:"POST", headers:{"Content-Type":"application/json"},
      body: JSON.stringify(linked ? {...body,uid,action} : body), credentials:linked ? "same-origin" : "omit", redirect:"error", signal:AbortSignal.timeout(20000)});
    if (res.status === 400 && action === "unlock") throw Error("Check the license key in your receipt and try again.");
    if (res.status === 401) throw Error("Sign in again to access this purchase.");
    if (res.status === 409) throw Error("Another backup exists. Merge it before saving.");
    if (res.status === 403) throw Error("License unavailable. Check your purchase email.");
    if (!res.ok) throw Error("Service unavailable. Your local progress is unchanged.");
    return res.json();
  };
  let busy = false;
  let collectionForSale = !!endpoint;
  let catalogChecked = false;
  function run(fn) {
    return async () => {
      if (busy) return;
      busy = true;
      status.textContent = "Working…";
      try { status.textContent = await fn(); }
      catch (e) { status.textContent = e.message || String(e); }
      finally { busy = false; }
    };
  }
  const display = () => {
    el("offer").hidden = !!plan;
    el("unlock").hidden = !!plan;
    el("forget").hidden = !plan;
    el("backup").hidden = !plan || plan === "colors";
    window.kayberPro = !!plan && plan !== "colors";
    if (window.kayberPro) window.__keybrSetAdsConfig?.({enabled:false});
    syncFreeBanner();
  };
  el("enter").onclick = run(async () => {
    const input = el("license");
    const candidate = input.value.trim();
    if (!candidate) throw Error("Enter the license key from Dodo Payments.");
    const verified = await api("unlock", {key:candidate});
    input.value = "";
    key = uid ? "" : candidate;
    plan = verified.plan;
    display();
    el("retryPurchase").hidden = true;
    return plans[plan][0] + (uid ? " linked to your account." : " unlocked for this session.");
  });
  if (uid) {
    el("forget").textContent = "Unlink purchase";
    el("enter").textContent = "Link to account";
  }
  el("forget").onclick = run(async () => {
    if (uid) {
      if (!confirm("Unlink this purchase on all devices? Keep your emailed key to restore it. This does not cancel billing.")) return "Purchase still linked.";
      await api("unlink");
    }
    key = plan = el("password").value = "";
    version = null;
    display();
    if (uid) setTimeout(start,0);
    return uid ? "Purchase unlinked." : "Locked on this device.";
  });
  function password() {
    if (el("password").value.length < 12) throw Error("Choose at least 12 characters.");
    return el("password").value;
  }
  el("save").onclick = run(async () => {
    const data = await seal(handle.progress(), password());
    const saved = await api("save", {key,version,data});
    version = saved.version;
    return "Encrypted backup saved.";
  });
  el("load").onclick = run(async () => {
    const pass = password();
    const saved = await api("load", {key});
    if (!saved.data) { version = null; return "No backup yet."; }
    const json = await unseal(saved.data, pass).catch(() => { throw Error("Cannot unlock backup. Check your passphrase."); });
    const count = handle.merge_progress(json);
    version = saved.version;
    return count + " new results merged. Save to send this device’s results too.";
  });
  el("remove").onclick = run(async () => {
    if (!confirm("Delete your cloud backup? Local results will stay on this device.")) return "Canceled.";
    const current = await api("load", {key});
    if (current.version) await api("remove", {key, version:current.version});
    version = null;
    return "Cloud backup deleted.";
  });
  const start = run(async () => {
    catalogChecked = true;
    const config = await api("plans");
    el("signInForPurchase").hidden = !!uid || (config.test && !staging);
    el("plans").replaceChildren();
    for (const id of config.products) {
      if (!Object.hasOwn(plans,id)) continue;
      const button = document.createElement("button");
      button.textContent = plans[id][0];
      const price = document.createElement("span");
      price.textContent = plans[id][1];
      button.append(price);
      button.onclick = run(async () => {
        const {url, receiptRequired} = await api("checkout", {plan:id});
        if (new URL(url).origin !== (staging ? location.origin : config.test ? "https://test.checkout.dodopayments.com" : "https://checkout.dodopayments.com")) {
          throw Error("Invalid checkout address.");
        }
        if (receiptRequired && !confirm("Automatic activation is unavailable. Continue with checkout and link the key from your receipt?")) {
          return "Checkout canceled. You can try again later.";
        }
        location.assign(url);
        return "Opening checkout…";
      });
      el("plans").append(button);
    }
    collectionForSale = config.products.includes("colors");
    el("purchase").hidden = !el("plans").childElementCount;
    if (el("purchase").hidden) return "";
    if (config.test && !staging) return "Test checkout only. No real purchases.";
    if (!uid) return "Sign in to keep purchases across devices. Guests unlock with the key in their receipt.";
    const result = await api("restore");
    purchasePending = !!result.pending;
    entitledKnown = true;
    el("retryPurchase").hidden = !result.pending;
    if (result.plan) {
      plan = result.plan;
      display();
      return plans[plan][0] + " active on your account.";
    }
    syncFreeBanner();
    if (result.pending) return "Payment not confirmed yet. Check again after checkout or restore with your receipt.";
    return result.automatic ? "Your purchase activates here after checkout." : "Link your receipt key once to unlock on all your devices.";
  });
  el("signInForPurchase").onclick = () => {
    dialog.close();
    document.getElementById("accountButton").click();
  };
  el("retryPurchase").onclick = start;
  const preference = "kayber_hide_support";
  const hide = el("hideSupport");
  try { hide.checked = localStorage.getItem(preference) === "1"; } catch {}
  hide.onchange = () => {
    try {
      if (hide.checked) localStorage.setItem(preference, "1");
      else localStorage.removeItem(preference);
    } catch {
      status.textContent = "Browser storage unavailable. This choice lasts until reload.";
    }
  };
  const openedSupport = location.hash === "#support";
  let hadAccount = false;
  try { hadAccount = Boolean(localStorage.getItem("kayber_account")); } catch {}
  if (uid && endpoint && (hide.checked || !openedSupport)) {
    run(async () => {
      const result = await api("restore");
      purchasePending = !!result.pending;
      entitledKnown = true;
      if (!result.plan) {
        syncFreeBanner();
        return "";
      }
      plan = result.plan;
      el("purchase").hidden = false;
      display();
      return plans[plan][0] + " active on your account.";
    })().then(() => { if (dialog.open && !plan && !catalogChecked) start(); });
  } else if (!uid && !openedSupport && !hadAccount) {
    entitledKnown = true;
    syncFreeBanner();
  }
  function open() {
    if (dialog.open) return;
    dialog.showModal();
    if (endpoint && !plan) start();
  }
  dialog.onclose = () => {
    el("license").value = el("password").value = "";
    document.querySelector("canvas").focus();
  };
  el("close").onclick = () => dialog.close();
  window.kayberSupport = show => {
    if (show) queueMicrotask(open);
    else if (endpoint && !catalogChecked) queueMicrotask(start);
    return !collectionForSale || !!plan;
  };
  function route() {
    if (location.hash !== "#support") return;
    history.replaceState(history.state, "", location.pathname + location.search);
    if (!hide.checked) open();
  }
  route();
  window.addEventListener("hashchange", route);
}
