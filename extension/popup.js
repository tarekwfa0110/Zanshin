const ext = globalThis.browser ?? globalThis.chrome;
const statusElement = document.querySelector("#status");
const statusLabel = document.querySelector("#status-label");
const sessionElement = document.querySelector("#session");
const remainingElement = document.querySelector("#remaining");
const websitesElement = document.querySelector("#websites");
const emptyElement = document.querySelector("#empty");
const errorElement = document.querySelector("#error");
let snapshot = null;

function render(status) {
  snapshot = status;
  statusElement.dataset.state = status?.healthy ? "good" : "bad";
  statusLabel.textContent = status?.active
    ? "Website blocking is active"
    : status?.healthy
      ? "Connected · no active session"
      : "Not connected to Zanshin";

  sessionElement.hidden = !status?.active;
  errorElement.hidden = !status?.error;
  errorElement.textContent = status?.error || "";

  websitesElement.replaceChildren();
  const domains = status?.allowedWebsites || [];
  emptyElement.hidden = domains.length > 0;
  for (const domain of domains) {
    const item = document.createElement("li");
    item.textContent = domain;
    websitesElement.append(item);
  }
  updateRemaining();
}

function updateRemaining() {
  if (!snapshot?.active || !snapshot.endsAt) return;
  const seconds = Math.max(0, snapshot.endsAt - Math.floor(Date.now() / 1000));
  remainingElement.textContent = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

ext.runtime.sendMessage({ type: "get_status" }).then(render).catch((error) => {
  render({ connected: false, healthy: false, active: false, error: String(error) });
});
setInterval(updateRemaining, 1000);

ext.storage.onChanged.addListener((changes, areaName) => {
  if (areaName === "local" && changes.zanshinStatus) {
    render(changes.zanshinStatus.newValue);
  }
});
