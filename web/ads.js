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

  const OFFICIAL_HOST = "www.alexpruteanu.cloud";
  const OFFICIAL_CLIENT = "ca-pub-9277515697591580";
  const OFFICIAL_SLOT = "7225781992";
  const OFFICIAL_SCRIPT_URL =
    "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js?client=" + OFFICIAL_CLIENT;

  let loadedProviderUrl = "";
  let officialScriptLoaded = false;
  let freeBannerMounted = false;
  let freeBannerUnfilled = false;
  let freeBannerObserver = null;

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

  function hideFreeBanner() {
    if (freeBannerObserver) {
      freeBannerObserver.disconnect();
      freeBannerObserver = null;
    }
    const wrap = document.getElementById("ad-slot-bottom-wrap");
    const slot = document.getElementById("ad-slot-bottom");
    if (slot) slot.replaceChildren();
    const wasVisible = wrap && !wrap.classList.contains("hidden");
    if (wrap) wrap.classList.add("hidden");
    freeBannerMounted = false;
    if (wasVisible) window.dispatchEvent(new Event("resize"));
  }

  function setFreeBanner(show) {
    if (!show || window.kayberPro) {
      hideFreeBanner();
      return;
    }
    if (freeBannerMounted || freeBannerUnfilled) return;
    if (location.hostname !== OFFICIAL_HOST) return;
    const wrap = document.getElementById("ad-slot-bottom-wrap");
    const slot = document.getElementById("ad-slot-bottom");
    if (!wrap || !slot) return;

    wrap.classList.remove("hidden");
    if (slot.clientWidth === 0 || slot.clientHeight === 0) {
      wrap.classList.add("hidden");
      return;
    }

    const ins = document.createElement("ins");
    ins.className = "adsbygoogle";
    ins.setAttribute("data-ad-client", OFFICIAL_CLIENT);
    ins.setAttribute("data-ad-slot", OFFICIAL_SLOT);
    ins.setAttribute("data-full-width-responsive", "false");
    slot.replaceChildren(ins);
    freeBannerMounted = true;

    const collapseUnfilled = () => {
      freeBannerUnfilled = true;
      hideFreeBanner();
    };

    const isBlankPlaceholderFrame = () => {
      const fr = ins.querySelector?.("iframe");
      return Boolean(
        fr &&
          fr.parentElement === ins &&
          !fr.getAttribute("src") &&
          !fr.getAttribute("srcdoc") &&
          !fr.getAttribute("width") &&
          !fr.getAttribute("height") &&
          !fr.getAttribute("style")
      );
    };

    if (typeof MutationObserver === "function") {
      freeBannerObserver = new MutationObserver(() => {
        const st = ins.getAttribute("data-ad-status");
        if (st === "unfilled" || (st === "filled" && isBlankPlaceholderFrame())) {
          collapseUnfilled();
        }
      });
      freeBannerObserver.observe(ins, { attributes: true, attributeFilter: ["data-ad-status"] });
    }

    if (!officialScriptLoaded) {
      officialScriptLoaded = true;
      const script = document.createElement("script");
      script.src = OFFICIAL_SCRIPT_URL;
      script.async = true;
      script.crossOrigin = "anonymous";
      script.onerror = collapseUnfilled;
      document.head.appendChild(script);
    }

    window.dispatchEvent(new Event("resize"));
    try {
      (window.adsbygoogle = window.adsbygoogle || []).push({});
    } catch (_) {
      collapseUnfilled();
    }
  }

  // Only the pinned AdSense unit above may run on the official billing origin;
  // user-configured provider_script_url remains blocked by window.kayberBilling.
  window.__keybrSetFreeBanner = setFreeBanner;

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
