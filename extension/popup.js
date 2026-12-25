const enabledEl = document.getElementById("enabled");
const portEl = document.getElementById("port");
const tokenEl = document.getElementById("token");
const statusEl = document.getElementById("status");
const saveBtn = document.getElementById("save");
const msgEl = document.getElementById("msg");

async function refreshStatus(port) {
  try {
    const res = await fetch(`http://127.0.0.1:${port}/health`, {
      signal: AbortSignal.timeout(1200),
    });
    if (res.ok) {
      statusEl.textContent = "Connected";
      statusEl.className = "badge online";
      return;
    }
  } catch {
    // ignore
  }
  statusEl.textContent = "Offline";
  statusEl.className = "badge offline";
}

chrome.storage.sync.get(
  { enabled: true, port: 17892, token: "" },
  (data) => {
    enabledEl.checked = Boolean(data.enabled);
    portEl.value = String(data.port || 17892);
    tokenEl.value = data.token || "";
    void refreshStatus(data.port || 17892);
  }
);

saveBtn.addEventListener("click", () => {
  const port = Math.max(1, Math.min(65535, Number(portEl.value) || 17892));
  const payload = {
    enabled: enabledEl.checked,
    port,
    token: tokenEl.value.trim(),
  };
  chrome.storage.sync.set(payload, () => {
    msgEl.textContent = "Saved";
    void refreshStatus(port);
    setTimeout(() => {
      msgEl.textContent = "";
    }, 1500);
  });
});
