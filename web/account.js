const $ = (id) => document.getElementById(id);
const names = {
  github: "GitHub",
  google: "Google",
  discord: "Discord",
  passkey: "Passkey",
};
const base = "/kayber/api/";
const official =
  location.origin === "https://www.alexpruteanu.cloud" ||
  location.hostname === "localhost";
const guestKey = "keybr_rs_profile_v1";
const marker = "kayber_account";
const desktopAuthKey = "kayber_desktop_auth";

function parseDesktopAuthHash(hash) {
  const m = /^#desktop-auth=(\d{4,5}):([a-f0-9]{16,64})$/.exec(hash || "");
  if (!m) return null;
  const port = Number(m[1]);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) return null;
  return { port, state: m[2] };
}
async function api(action, data = {}) {
  const r = await fetch(base + action, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(data),
    redirect: "error",
    signal: AbortSignal.timeout(12000),
  });
  if (r.status === 401) throw Error("Session expired. Sign in again to sync.");
  if (r.status === 429) throw Error("Sync paused. Try again in a minute.");
  if (!r.ok) throw Error("Account service unavailable. Try again later.");
  return r.json();
}

function reloadAccount(signedIn) {
  if (signedIn) localStorage.setItem(marker, "yes");
  else localStorage.removeItem(marker);
  history.replaceState(null, "", signedIn ? "#account" : location.pathname);
  location.reload();
}

function showDialog(id) {
  const dialog = $(id);
  const focus = document.activeElement;
  dialog.showModal();
  dialog.querySelector('[aria-label="Close"]').onclick = () => dialog.close();
  dialog.onclose = () => focus?.focus();
}
function explain(error) {
  return error.name === "NotAllowedError"
    ? "Passkey canceled or unavailable."
    : error.message || String(error);
}

export async function prepareAccount() {
  let account,
    offline = false;
  if (official) {
    const hashDesktop = parseDesktopAuthHash(location.hash);
    if (hashDesktop) {
      try {
        sessionStorage.setItem(desktopAuthKey, JSON.stringify(hashDesktop));
      } catch {}
    }
    try {
      if (
        localStorage.getItem(marker) ||
        location.hash === "#account" ||
        hashDesktop ||
        sessionStorage.getItem(desktopAuthKey)
      ) {
        const state = await api("session");
        account = state.account;
        if (account) localStorage.setItem(marker, "yes");
        else localStorage.removeItem(marker);
      }
    } catch {
      offline = true;
    }
  }
  const uid = account?.uid;
  let deleted = false;
  window.kayberProfileKey = (base) => (uid ? base + "_" + uid : base);
  const label = $("storageStatus");
  let schedule = () => {};
  let failed = false;
  function setStatus(text) {
    if (!failed) label.textContent = text;
  }
  window.kayberSaveProfile = (key, json) => {
    try {
      if (deleted) return;
      localStorage.setItem(key, json);
      failed = false;
      $("historyButton").classList.remove("failed");
      if (!uid) setStatus("Saved here");
      window.dispatchEvent(new CustomEvent("kayber:profile-saved", { detail: { key, json } }));
    } catch {
      failed = true;
      $("historyButton").classList.add("failed");
      label.textContent = "Save failed";
    }
    if (uid) queueMicrotask(schedule);
  };
  if (offline) setStatus("Offline guest");
  const ready = (handle) => {
    const status = $("accountStatus");
    const dialog = $("account");
    const fileDialog = $("history");
    const key = window.kayberProfileKey(guestKey);
    const syncKey = key + "_sync";
    const showSupport = () => window.kayberSupport(true);
    $("pro").onclick = showSupport;
    $("partners").onclick = () => {
      showSupport();
      queueMicrotask(() => $("partnerships").focus());
    };
    $("openCloud").onclick = () => {
      fileDialog.close();
      showSupport();
      queueMicrotask(() => {
        const purchase = $("purchase");
        if (!purchase.hidden)
          ($("backup").hidden ? $("license") : $("password")).focus();
      });
    };
    function summary() {
      const count = JSON.parse(handle.progress()).length;
      $("historySummary").textContent =
        count +
        (count === 1 ? " result in this " : " results in this ") +
        (uid ? "account" : "guest profile") +
        ". " +
        (failed
          ? "Local save failed. Download a copy now."
          : uid
            ? "Account sync is separate from file backups."
            : "Only this browser holds your history.");
      $("downloadHistory").disabled = count === 0;
    }
    $("historyButton").onclick = () => {
      $("fileStatus").textContent = "";
      summary();
      showDialog("history");
    };
    $("downloadHistory").onclick = () => {
      const text = handle.progress();
      const url = URL.createObjectURL(
        new Blob([text], { type: "application/json" }),
      );
      const a = document.createElement("a");
      a.href = url;
      a.download =
        "kayber-results-" + new Date().toISOString().slice(0, 10) + ".json";
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 30000);
    };
    $("restoreHistory").onclick = () => $("historyFile").click();
    $("historyFile").onchange = async (e) => {
      const file = e.target.files[0];
      e.target.value = "";
      if (!file) return;
      try {
        if (file.size > 16000000)
          throw Error("Choose a history file smaller than 16 MB.");
        const added = handle.merge_progress(await file.text());
        summary();
        $("fileStatus").textContent =
          added +
          (added === 1 ? " result" : " results") +
          " added. Duplicate timestamps skipped.";
      } catch (error) {
        $("fileStatus").textContent = explain(error);
      }
    };

    let syncing = false,
      pending = false,
      timer,
      lastHistory;
    async function sync() {
      if (!uid) return;
      if (syncing) {
        pending = true;
        return;
      }
      syncing = true;
      clearTimeout(timer);
      setStatus("Syncing…");
      try {
        const state = JSON.parse(
          localStorage.getItem(syncKey) || '{"cursor":0,"sent":[]}',
        );
        const sent = new Set(state.sent);
        const rows = JSON.parse(handle.progress()).filter(
          (r) => !sent.has(r.timestamp_ms),
        );
        let more;
        do {
          const batch = rows.splice(0, 25);
          while (batch.length > 1 && JSON.stringify(batch).length > 500000)
            rows.unshift(batch.pop());
          const page = await api("sync", {
            uid,
            cursor: state.cursor,
            rows: batch,
          });
          if (page.results.some((row) => !sent.has(row.timestamp_ms)))
            handle.merge_progress(JSON.stringify(page.results));
          for (const row of [...batch, ...page.results])
            sent.add(row.timestamp_ms);
          state.cursor = page.cursor;
          if (!failed)
            localStorage.setItem(
              syncKey,
              JSON.stringify({ cursor: state.cursor, sent: [...sent] }),
            );
          more = page.more;
        } while (more || rows.length);
        setStatus("Synced");
        status.textContent =
          "Synced at " + new Date().toLocaleTimeString() + ".";
      } catch (error) {
        lastHistory = undefined;
        setStatus("Sync paused");
        status.textContent = explain(error);
      } finally {
        syncing = false;
        if (pending) {
          pending = false;
          schedule();
        }
      }
    }
    if (uid) {
      $("accountButton").textContent = "Account";
      $("guest").hidden = true;
      $("member").hidden = false;
      $("identity").textContent =
        names[account.provider] + " · " + uid.slice(0, 8);
      schedule = () => {
        const current = JSON.parse(handle.progress())
          .map((r) => r.timestamp_ms)
          .join(",");
        if (lastHistory === current) return;
        lastHistory = current;
        setStatus("Sync pending");
        clearTimeout(timer);
        timer = setTimeout(() => {
          timer = null;
          sync();
        }, 1400);
      };
      $("sync").onclick = sync;
      const copyDesktopBtn = $("copyDesktopToken");
      if (copyDesktopBtn) {
        copyDesktopBtn.onclick = async () => {
          status.textContent = "Issuing 30-day desktop sync token…";
          try {
            const issued = await api("desktop/issue", {});
            if (navigator.clipboard?.writeText) {
              await navigator.clipboard.writeText(issued.token);
              status.textContent =
                "Desktop sync token copied to clipboard. Paste it in Kayber Desktop -> Vault or Settings -> Cloud Sync.";
            } else {
              status.textContent = "Desktop sync token: " + issued.token;
            }
          } catch (error) {
            status.textContent = explain(error);
          }
        };
      }
      $("importGuest").onclick = () => {
        try {
          const guest =
            JSON.parse(localStorage.getItem(guestKey) || "{}").results || [];
          if (!guest.length) {
            status.textContent = "No guest results on this browser.";
            return;
          }
          if (
            confirm(
              "Copy " +
                guest.length +
                " guest results into this account and sync them?",
            )
          ) {
            const count = handle.merge_progress(JSON.stringify(guest));
            status.textContent =
              count +
              (count === 1
                ? " guest result imported."
                : " guest results imported.");
          }
        } catch (error) {
          status.textContent = explain(error);
        }
      };
      const leave = async (action) => {
        try {
          if (
            action === "delete" &&
            !confirm(
              "Delete this account and all synced results? This cannot be undone.",
            )
          )
            return;
          if (
            action === "logout" &&
            label.textContent !== "Synced" &&
            !confirm(
              "Sync may be incomplete. Download a copy first or sign out anyway?",
            )
          )
            return;
          await api(action, { uid });
          if (action === "delete") {
            deleted = true;
            localStorage.removeItem(key);
            localStorage.removeItem(syncKey);
          }
          reloadAccount(false);
        } catch (error) {
          status.textContent = explain(error);
        }
      };
      $("logout").onclick = () => leave("logout");
      $("deleteAccount").onclick = () => leave("delete");
      document.addEventListener("visibilitychange", () => {
        if (!document.hidden) sync();
      });
      sync();
    }

    async function login(kind) {
      status.textContent = "Waiting for sign-in…";
      try {
        const options = await api("begin", { kind });
        if (options.url) {
          location.assign(options.url);
          return;
        }
        const credential =
          kind === "register"
            ? await navigator.credentials.create({
                publicKey:
                  PublicKeyCredential.parseCreationOptionsFromJSON(options),
              })
            : await navigator.credentials.get({
                publicKey:
                  PublicKeyCredential.parseRequestOptionsFromJSON(options),
              });
        await api("finish", { response: credential.toJSON() });
        reloadAccount(true);
      } catch (error) {
        status.textContent = explain(error);
      }
    }
    async function openAccount() {
      if (!official) {
        location.assign("https://www.alexpruteanu.cloud/kayber/#account");
        return;
      }
      if (!dialog.open) showDialog("account");
      if (uid) return;
      const methods = $("methods");
      try {
        const session = await api("session");
        if (session.account) return reloadAccount(true);
        methods.replaceChildren();
        const button = (kind, title) => {
          const b = document.createElement("button");
          b.textContent = title;
          b.onclick = () => login(kind);
          methods.append(b);
        };
        for (const provider of session.providers)
          button(provider, "Continue with " + names[provider]);
        if (window.PublicKeyCredential?.parseCreationOptionsFromJSON) {
          button("login", "Sign in with a passkey");
          button("register", "Create a passkey account");
          $("accountHint").textContent =
            "Use your existing passkey on another device. A new passkey creates a separate account. Keep it in a synced password manager for recovery.";
        } else
          $("accountHint").textContent =
            "Use a current browser with passkey support.";
      } catch (error) {
        status.textContent = explain(error);
      }
    }
    $("accountButton").onclick = openAccount;
    const completeDesktopHandoff = async () => {
      if (!uid) return false;
      let pendingAuth = null;
      try {
        pendingAuth = JSON.parse(sessionStorage.getItem(desktopAuthKey) || "null");
      } catch {}
      if (!pendingAuth) return false;
      const port = Number(pendingAuth.port);
      const st = typeof pendingAuth.state === "string" ? pendingAuth.state : "";
      sessionStorage.removeItem(desktopAuthKey);
      if (!Number.isInteger(port) || port < 1024 || port > 65535 || !/^[a-f0-9]{16,64}$/.test(st)) {
        return false;
      }
      status.textContent = "Linking Kayber desktop app…";
      try {
        const issued = await api("desktop/issue", {});
        const cb = `http://127.0.0.1:${port}/callback?token=${encodeURIComponent(issued.token)}&state=${encodeURIComponent(st)}`;
        history.replaceState(history.state, "", location.pathname + location.search);
        location.assign(cb);
        return true;
      } catch (error) {
        status.textContent = explain(error);
        return false;
      }
    };
    const route = () => {
      const desktopAuth = parseDesktopAuthHash(location.hash);
      if (desktopAuth) {
        try {
          sessionStorage.setItem(desktopAuthKey, JSON.stringify(desktopAuth));
        } catch {}
        history.replaceState(
          history.state,
          "",
          location.pathname + location.search,
        );
        if (uid) {
          completeDesktopHandoff();
        } else {
          status.textContent = "Sign in below to link Kayber Desktop automatically.";
          openAccount();
        }
        return;
      }
      if (uid && sessionStorage.getItem(desktopAuthKey)) {
        completeDesktopHandoff();
        return;
      }
      if (["#account", "#login-error"].includes(location.hash)) {
        if (location.hash === "#login-error")
          status.textContent = "Sign-in failed. Please try again.";
        history.replaceState(
          history.state,
          "",
          location.pathname + location.search,
        );
        openAccount();
      }
    };
    if (official) {
      route();
      window.addEventListener("hashchange", route);
    }
  };
  return { ready, uid };
}
