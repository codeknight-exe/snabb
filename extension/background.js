const DEFAULT_PORT = 17892;
const MENU_ID = "download-with-boltget";

async function getConfig() {
  return chrome.storage.sync.get({
    enabled: true,
    port: DEFAULT_PORT,
    token: "",
  });
}

async function getCookiesForUrl(url) {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

async function checkBridge(port) {
  try {
    const res = await fetch(`http://127.0.0.1:${port}/health`, {
      method: "GET",
      signal: AbortSignal.timeout(1200),
    });
    return res.ok;
  } catch {
    return false;
  }
}

function notify(title, message) {
  try {
    chrome.notifications.create({
      type: "basic",
      iconUrl: "icons/128x128.png",
      title,
      message,
    });
  } catch {
    // Ignore if notifications are unavailable.
  }
}

async function sendToBoltGet({ url, filename, referer, cfg }) {
  const cookies = await getCookiesForUrl(url);
  const payload = {
    url,
    filename: filename || undefined,
    cookies: cookies || undefined,
    referer: referer || undefined,
    userAgent: navigator.userAgent,
  };

  const res = await fetch(`http://127.0.0.1:${cfg.port}/api/downloads`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      "X-BoltGet-Token": cfg.token,
    },
    body: JSON.stringify(payload),
  });

  if (!res.ok) {
    const body = await res.text().catch(() => "");
    throw new Error(`HTTP ${res.status}${body ? `: ${body}` : ""}`);
  }
  return res.json();
}

function registerContextMenu() {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: MENU_ID,
      title: "Download with Snabb",
      contexts: ["link", "video", "audio", "image"],
    });
  });
}

chrome.runtime.onInstalled.addListener(registerContextMenu);
chrome.runtime.onStartup.addListener(registerContextMenu);

// Right-click "Download with BoltGet" (just like "Download with IDM")
chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId !== MENU_ID) return;

  const targetUrl = info.linkUrl || info.srcUrl;
  if (!targetUrl || (!targetUrl.startsWith("http://") && !targetUrl.startsWith("https://"))) {
    notify("Snabb", "Only http:// and https:// links are supported.");
    return;
  }

  const cfg = await getConfig();
  if (!cfg.token) {
    notify("Snabb Setup Needed", "Open the Snabb extension popup and paste your Bridge Token from Snabb Settings.");
    return;
  }

  const alive = await checkBridge(cfg.port);
  if (!alive) {
    notify("Snabb Is Offline", `Start Snabb desktop app first (127.0.0.1:${cfg.port}).`);
    return;
  }

  try {
    const data = await sendToBoltGet({
      url: targetUrl,
      referer: info.pageUrl || tab?.url || undefined,
      cfg,
    });
    notify("Sent to Snabb", data.filename || "Download started in Snabb.");
  } catch (err) {
    notify("Snabb Error", String(err.message || err));
  }
});

// Automatic browser download interception
chrome.downloads.onCreated.addListener(async (item) => {
  const cfg = await getConfig();
  if (!cfg.enabled || !cfg.token) return;

  const url = item.finalUrl || item.url;
  if (!url || (!url.startsWith("http://") && !url.startsWith("https://"))) {
    return;
  }

  const alive = await checkBridge(cfg.port);
  if (!alive) return;

  try {
    await sendToBoltGet({
      url,
      filename: item.filename ? item.filename.split(/[\\/]/).pop() : undefined,
      referer: item.referrer || undefined,
      cfg,
    });
    await chrome.downloads.cancel(item.id);
    await chrome.downloads.erase({ id: item.id });
  } catch {
    // Allow browser to continue normally if forwarding fails.
  }
});
