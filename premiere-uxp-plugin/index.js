const WS_URL = "ws://127.0.0.1:8420/ws/premiere";
const BASE_RETRY_MS = 1500;
const MAX_RETRY_MS = 8000;

let ws = null;
let retryDelay = BASE_RETRY_MS;
let retryTimer = null;
let manualClosing = false;

const statusDot = document.getElementById("statusDot");
const statusText = document.getElementById("statusText");
const reconnectBtn = document.getElementById("reconnectBtn");
const clearLogBtn = document.getElementById("clearLogBtn");
const lastTimelineBox = document.getElementById("lastTimelineBox");
const logBox = document.getElementById("logBox");

function timestamp() {
  const now = new Date();
  return now.toTimeString().slice(0, 8);
}

function appendLog(message, level = "info") {
  if (!logBox) return;
  const entry = document.createElement("div");
  entry.className = `log-entry ${level}`;

  const timeSpan = document.createElement("span");
  timeSpan.className = "log-time";
  timeSpan.textContent = `[${timestamp()}]`;

  const msgSpan = document.createElement("span");
  msgSpan.textContent = message;

  entry.appendChild(timeSpan);
  entry.appendChild(msgSpan);
  logBox.appendChild(entry);

  while (logBox.children.length > 150) {
    logBox.removeChild(logBox.firstChild);
  }
  logBox.scrollTop = logBox.scrollHeight;
}

function setStatus(state, label) {
  if (statusDot) {
    statusDot.className = `status-dot ${state}`;
  }
  if (statusText) {
    statusText.textContent = label;
  }
}

function renderLastTimeline(payload) {
  if (!lastTimelineBox) return;
  lastTimelineBox.innerHTML = "";

  const nameEl = document.createElement("div");
  nameEl.className = "tl-name";
  nameEl.textContent = payload.name || "Untitled Timeline";
  lastTimelineBox.appendChild(nameEl);

  if (payload.xml_path) {
    const xmlEl = document.createElement("div");
    xmlEl.className = "tl-meta";
    xmlEl.textContent = `XML: ${payload.xml_path}`;
    lastTimelineBox.appendChild(xmlEl);
  }

  if (payload.srt_path) {
    const srtEl = document.createElement("div");
    srtEl.className = "tl-meta";
    srtEl.textContent = `SRT: ${payload.srt_path}`;
    lastTimelineBox.appendChild(srtEl);
  }

  const timeEl = document.createElement("div");
  timeEl.className = "tl-meta";
  const mediaCount = Array.isArray(payload.media_paths) ? payload.media_paths.length : 0;
  timeEl.textContent = `Received at ${timestamp()} (${mediaCount} media asset${mediaCount === 1 ? "" : "s"})`;
  lastTimelineBox.appendChild(timeEl);
}

function sendReply(payload) {
  if (ws && ws.readyState === WebSocket.OPEN) {
    try {
      ws.send(JSON.stringify(payload));
    } catch (err) {
      appendLog(`Failed to send WS reply: ${err.message}`, "warn");
    }
  }
}

async function handleImportTimeline(payload) {
  const { name, xml_path, srt_path, media_paths } = payload || {};
  renderLastTimeline(payload || {});

  if (!xml_path) {
    const message = "Missing xml_path in IMPORT_TIMELINE payload";
    appendLog(message, "err");
    sendReply({ status: "error", message });
    return;
  }

  appendLog(`Importing "${name || "Timeline"}" into Premiere Pro...`);

  try {
    const ppro = require("premierepro");
    if (!ppro || !ppro.Project) {
      throw new Error("Premiere Pro UXP API (require('premierepro')) is unavailable");
    }

    const project = await ppro.Project.getActiveProject();
    if (!project) {
      throw new Error("No active Premiere Pro project open. Open a project first.");
    }

    const rootBin = await project.getRootItem();
    if (!rootBin) {
      throw new Error("Could not access active project root bin.");
    }

    const filesToImport = [xml_path];
    if (srt_path && typeof srt_path === "string" && srt_path.trim().length > 0) {
      filesToImport.push(srt_path);
    }

    appendLog(`Calling project.importFiles (${filesToImport.length} file${filesToImport.length > 1 ? "s" : ""})...`);
    const ok = await project.importFiles(filesToImport, true, rootBin, false);

    if (ok === false) {
      throw new Error("project.importFiles returned false. Verify file permissions and XML validity.");
    }

    const mediaNote = Array.isArray(media_paths) && media_paths.length > 0
      ? ` (${media_paths.length} linked media asset(s))`
      : "";
    const message = `Imported "${name || "Timeline"}" (${filesToImport.length} file(s)) into project root bin${mediaNote}.`;
    appendLog(message, "ok");
    sendReply({ status: "ok", message });
  } catch (err) {
    const message = err && err.message ? err.message : String(err);
    appendLog(`Import failed: ${message}`, "err");
    sendReply({ status: "error", message });
  }
}

async function handleMessage(rawData) {
  let msg;
  try {
    msg = JSON.parse(rawData);
  } catch (err) {
    appendLog(`Invalid JSON from engine: ${rawData}`, "warn");
    return;
  }

  if (msg.action === "IMPORT_TIMELINE") {
    await handleImportTimeline(msg.payload);
  } else {
    appendLog(`Received action: ${msg.action || "unknown"}`, "info");
    sendReply({ status: "ok", message: `Acknowledged action ${msg.action || "unknown"}` });
  }
}

function scheduleReconnect() {
  if (retryTimer) {
    clearTimeout(retryTimer);
  }
  setStatus("disconnected", "Offline");
  appendLog(`Reconnecting in ${(retryDelay / 1000).toFixed(1)}s...`, "warn");
  retryTimer = setTimeout(() => {
    retryTimer = null;
    connect();
  }, retryDelay);
  retryDelay = Math.min(Math.round(retryDelay * 1.6), MAX_RETRY_MS);
}

function connect() {
  if (retryTimer) {
    clearTimeout(retryTimer);
    retryTimer = null;
  }

  if (ws) {
    manualClosing = true;
    try {
      ws.close();
    } catch (_) {
      // ignore close errors
    }
    ws = null;
    manualClosing = false;
  }

  setStatus("connecting", "Connecting");
  appendLog(`Connecting to ${WS_URL}...`);

  try {
    ws = new WebSocket(WS_URL);
  } catch (err) {
    appendLog(`WebSocket init error: ${err.message}`, "err");
    scheduleReconnect();
    return;
  }

  ws.onopen = () => {
    retryDelay = BASE_RETRY_MS;
    setStatus("connected", "Connected");
    appendLog("Connected to CutCraft Rust Engine.", "ok");
  };

  ws.onmessage = (event) => {
    handleMessage(event.data);
  };

  ws.onerror = () => {
    appendLog("WebSocket connection error (is CutCraft backend running on port 8420?).", "err");
  };

  ws.onclose = () => {
    ws = null;
    if (!manualClosing) {
      scheduleReconnect();
    }
  };
}

if (reconnectBtn) {
  reconnectBtn.addEventListener("click", () => {
    retryDelay = BASE_RETRY_MS;
    appendLog("Manual reconnect triggered.");
    connect();
  });
}

if (clearLogBtn) {
  clearLogBtn.addEventListener("click", () => {
    if (logBox) {
      logBox.innerHTML = "";
    }
  });
}

connect();
