(function (root) {
  const PORTAL_URL = "https://pfaustino.github.io/pale-blue-dot/";
  const RESEARCHER_URL = PORTAL_URL + "?view=researcher";
  const CAUSE_IDS = {
    "lung-cancer": true,
    parkinsons: true,
    alzheimers: true,
    epilepsy: true,
    "climate-oceans": true,
    "antimicrobial-resistance": true,
    "clean-energy": true,
    "neglected-diseases": true,
  };
  const PRIVATE_MARKERS = [
    "deviceid",
    "device_id",
    "contributor",
    "hostname",
    "host name",
    "machine id",
  ];

  function formatCount(n) {
    const value = Math.max(0, Number(n) || 0);
    return value.toLocaleString("en-US");
  }

  function safeCauseId(causeId) {
    const id = String(causeId || "").trim().toLowerCase();
    return CAUSE_IDS[id] ? id : "";
  }

  function safeCauseName(name) {
    const text = String(name || "").replace(/\s+/g, " ").trim();
    if (!text) return "";
    if (/[<>]|https?:|device|host|contributor/i.test(text)) return "";
    return text.slice(0, 48);
  }

  function safeNoun(noun) {
    const text = String(noun || "slices").replace(/\s+/g, " ").trim().toLowerCase();
    if (!text || /[<>]|https?:/.test(text)) return "slices";
    return text.slice(0, 24);
  }

  function volunteerShareUrl(causeId) {
    const id = safeCauseId(causeId);
    return id ? PORTAL_URL + "?ref=share&cause=" + encodeURIComponent(id) : PORTAL_URL + "?ref=share";
  }

  function researcherShareUrl() {
    return RESEARCHER_URL;
  }

  function volunteerShareText(stats) {
    const count = Math.max(0, Number(stats && stats.verifiedUnits) || 0);
    const noun = safeNoun(stats && stats.noun);
    const cause = safeCauseName(stats && stats.causeName);
    const subject = cause
      ? formatCount(count) + " " + noun + " of " + cause + " research data"
      : formatCount(count) + " " + noun + " of research data";
    return (
      "My PC has analyzed " +
      subject +
      " with Pale Blue Dot. Lend your device & earn: " +
      volunteerShareUrl(stats && stats.causeId)
    );
  }

  function researcherShareText() {
    return (
      "Pale Blue Dot runs research work on volunteers' home PCs and GPUs. A second machine checks each result. If you have compute-heavy research, you can post a job here: " +
      RESEARCHER_URL
    );
  }

  function containsPrivateData(text) {
    const hay = String(text || "").toLowerCase();
    return PRIVATE_MARKERS.some(function (marker) {
      return hay.indexOf(marker) !== -1;
    });
  }

  function xIntentUrl(text, url) {
    return (
      "https://x.com/intent/post?text=" +
      encodeURIComponent(text) +
      (url ? "&url=" + encodeURIComponent(url) : "")
    );
  }

  function mailtoUrl(subject, body) {
    return (
      "mailto:?subject=" +
      encodeURIComponent(subject) +
      "&body=" +
      encodeURIComponent(body)
    );
  }

  function statsFromStatus(status) {
    const balances = (status && status.balances) || {};
    const verifiedUnits = Math.max(0, Number(balances.verifiedUniqueSlices) || 0);
    const causeId = safeCauseId(status && status.researchCause);
    const causes = (status && status.researchCauses) || [];
    const catalogs = (status && status.catalogs) || [];
    const currentCause = causes.find(function (item) {
      return item.id === (status && status.researchCause);
    }) || {};
    const catalog = catalogs.find(function (item) {
      return item.id === (status && status.researchCause);
    }) || {};
    return {
      verifiedUnits: verifiedUnits,
      causeId: causeId,
      causeName: safeCauseName(currentCause.cause || catalog.cause || ""),
      noun: safeNoun(currentCause.noun || "slices"),
    };
  }

  function canShareVolunteer(stats) {
    return Math.max(0, Number(stats && stats.verifiedUnits) || 0) > 0;
  }

  function drawShareCard(canvas, stats) {
    if (!canvas || !canvas.getContext) return;
    const width = 1200;
    const height = 630;
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    ctx.fillStyle = "#071018";
    ctx.fillRect(0, 0, width, height);
    ctx.fillStyle = "#123044";
    ctx.beginPath();
    ctx.arc(160, 90, 220, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#9ec4e0";
    ctx.beginPath();
    ctx.arc(96, 96, 28, 0, Math.PI * 2);
    ctx.fill();
    ctx.strokeStyle = "rgba(158, 196, 224, 0.4)";
    ctx.lineWidth = 4;
    ctx.beginPath();
    ctx.arc(96, 96, 44, 0, Math.PI * 2);
    ctx.stroke();
    ctx.fillStyle = "#7eb6d9";
    ctx.font = "600 28px Segoe UI, Helvetica Neue, sans-serif";
    ctx.fillText("PALE BLUE DOT", 160, 108);
    ctx.fillStyle = "#e7f1f6";
    ctx.font = "700 54px Segoe UI, Helvetica Neue, sans-serif";
    const count = formatCount(stats && stats.verifiedUnits);
    const noun = safeNoun(stats && stats.noun);
    wrapText(ctx, count + " " + noun + " analyzed", 80, 250, 1040, 64);
    ctx.fillStyle = "#9fd0ea";
    ctx.font = "500 32px Segoe UI, Helvetica Neue, sans-serif";
    const cause = safeCauseName(stats && stats.causeName);
    wrapText(
      ctx,
      cause ? cause + " research data, checked by a second machine" : "Research data, checked by a second machine",
      80,
      340,
      1040,
      40
    );
    ctx.fillStyle = "#8aa4b5";
    ctx.font = "500 26px Segoe UI, Helvetica Neue, sans-serif";
    ctx.fillText("Lend My Device & Earn", 80, 520);
    ctx.fillStyle = "#7eb6d9";
    ctx.font = "500 24px Segoe UI, Helvetica Neue, sans-serif";
    ctx.fillText("pfaustino.github.io/pale-blue-dot", 80, 562);
  }

  function wrapText(ctx, text, x, y, maxWidth, lineHeight) {
    const words = String(text || "").split(" ");
    let line = "";
    let top = y;
    for (let i = 0; i < words.length; i++) {
      const test = line ? line + " " + words[i] : words[i];
      if (ctx.measureText(test).width > maxWidth && line) {
        ctx.fillText(line, x, top);
        line = words[i];
        top += lineHeight;
      } else {
        line = test;
      }
    }
    if (line) ctx.fillText(line, x, top);
  }

  function isLocalDashboardUrl(url) {
    try {
      const parsed = new URL(url, root.location ? root.location.href : "http://127.0.0.1:4180/");
      return (
        (parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost") &&
        (parsed.protocol === "http:" || parsed.protocol === "https:")
      );
    } catch (err) {
      return false;
    }
  }

  function openExternal(url) {
    const href = String(url || "");
    if (!href) return;
    if (root.chrome && root.chrome.webview && typeof root.chrome.webview.postMessage === "function") {
      root.chrome.webview.postMessage({ type: "openExternal", url: href });
      return;
    }
    if (root.open) root.open(href, "_blank", "noopener,noreferrer");
  }

  async function copyText(text) {
    const value = String(text || "");
    if (root.navigator && root.navigator.clipboard && root.navigator.clipboard.writeText) {
      await root.navigator.clipboard.writeText(value);
      return;
    }
    const area = root.document.createElement("textarea");
    area.value = value;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.left = "-9999px";
    root.document.body.appendChild(area);
    area.select();
    root.document.execCommand("copy");
    root.document.body.removeChild(area);
  }

  const api = {
    PORTAL_URL: PORTAL_URL,
    RESEARCHER_URL: RESEARCHER_URL,
    formatCount: formatCount,
    volunteerShareUrl: volunteerShareUrl,
    researcherShareUrl: researcherShareUrl,
    volunteerShareText: volunteerShareText,
    researcherShareText: researcherShareText,
    containsPrivateData: containsPrivateData,
    xIntentUrl: xIntentUrl,
    mailtoUrl: mailtoUrl,
    statsFromStatus: statsFromStatus,
    canShareVolunteer: canShareVolunteer,
    drawShareCard: drawShareCard,
    isLocalDashboardUrl: isLocalDashboardUrl,
    openExternal: openExternal,
    copyText: copyText,
  };

  root.PBDShare = api;
  if (typeof module !== "undefined" && module.exports) module.exports = api;
})(typeof window !== "undefined" ? window : globalThis);
