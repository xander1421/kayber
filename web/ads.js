// Optional Web Ad Slot Manager. Disabled by default; controlled from Rust WASM via
// window.__keybrSetAdsConfig(json) or window.KEYBR_ADS_CONFIG.
(function () {
  const DEFAULT_CONFIG = {
    enabled: false,
    top_banner_970x90: true,
    left_sidebar_160x600: true,
    top_slot_id: "keybr_728x90_970x90_ATF",
    left_slot_id: "keybr_160x600_Left",
    provider_script_url: "",
    show_placeholder_in_local_mode: false,
  };

  let loadedProviderUrl = "";

  function isSafeHttpsUrl(raw) {
    try {
      const parsed = new URL(raw);
      return parsed.protocol === "https:";
    } catch (_) {
      return false;
    }
  }

  function renderSlot(slotEl, slotId, dims, cfg) {
    if (!slotEl) return;
    slotEl.dataset.slot = slotId;
    if (cfg.provider_script_url && isSafeHttpsUrl(cfg.provider_script_url)) {
      slotEl.innerHTML =
        `<div id="${escapeHtml(slotId)}" data-ad-slot="${escapeHtml(slotId)}">` +
        `<span class="ad-tag">AD NETWORK SLOT · ${dims}</span>` +
        `<span class="ad-slot-id">${escapeHtml(slotId)}</span>` +
        `</div>`;
    } else if (cfg.show_placeholder_in_local_mode) {
      slotEl.innerHTML =
        `<span class="ad-tag">AD SLOT · ${dims} (LOCAL PREVIEW)</span>` +
        `<span class="ad-slot-id">${escapeHtml(slotId)}</span>` +
        `<span>Configure provider or toggle off in Settings</span>`;
    } else {
      slotEl.innerHTML = "";
    }
  }

  function showAdBlockerNotice(slotEl) {
    if (!slotEl) return;
    slotEl.innerHTML =
      `<span class="ad-tag">AD PROVIDER BLOCKED</span>` +
      `<span>External ad script did not load. Toggle slots off in Settings if desired.</span>`;
  }

  function loadProviderScript(url, topEl, leftEl) {
    if (!url || url === loadedProviderUrl) return;
    if (!isSafeHttpsUrl(url)) {
      console.warn("Refusing non-HTTPS ad provider script URL:", url);
      return;
    }
    loadedProviderUrl = url;
    const script = document.createElement("script");
    script.src = url;
    script.async = true;
    script.onerror = function () {
      showAdBlockerNotice(topEl);
      showAdBlockerNotice(leftEl);
    };
    document.head.appendChild(script);
  }

  function applyAdsConfig(cfg) {
    const merged = Object.assign({}, DEFAULT_CONFIG, cfg || {});
    if (window.kayberBilling) merged.enabled = false;
    const topWrap = document.getElementById("ad-slot-top-wrap");
    const leftWrap = document.getElementById("ad-slot-left-wrap");
    const topEl = document.getElementById("ad-slot-top");
    const leftEl = document.getElementById("ad-slot-left");

    const hasValidProvider = Boolean(merged.provider_script_url) && isSafeHttpsUrl(merged.provider_script_url);
    const showTop =
      merged.enabled &&
      merged.top_banner_970x90 &&
      (hasValidProvider || merged.show_placeholder_in_local_mode);
    const showLeft =
      merged.enabled &&
      merged.left_sidebar_160x600 &&
      (hasValidProvider || merged.show_placeholder_in_local_mode);

    if (topWrap) topWrap.classList.toggle("hidden", !showTop);
    if (leftWrap) leftWrap.classList.toggle("hidden", !showLeft);

    if (showTop) renderSlot(topEl, merged.top_slot_id, "970×90", merged);
    if (showLeft) renderSlot(leftEl, merged.left_slot_id, "160×600", merged);

    if (merged.enabled && hasValidProvider) {
      loadProviderScript(merged.provider_script_url, topEl, leftEl);
    }

    // Trigger canvas resize so WebGL2 viewport immediately reclaims/adjusts space
    window.dispatchEvent(new Event("resize"));
  }

  function escapeHtml(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  window.__keybrSetAdsConfig = function (jsonStr) {
    try {
      const parsed = typeof jsonStr === "string" ? JSON.parse(jsonStr) : jsonStr;
      applyAdsConfig(parsed);
    } catch (e) {
      console.warn("Invalid ads config:", e);
    }
  };

  document.addEventListener("DOMContentLoaded", function () {
    applyAdsConfig(window.KEYBR_ADS_CONFIG || DEFAULT_CONFIG);
  });
})();
