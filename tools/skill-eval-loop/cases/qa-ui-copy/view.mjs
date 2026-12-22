import { createServer } from "node:http";

export const SETTINGS_VIEW = Object.freeze({
  buttonId: "save-btn",
  label: "변경 저장",
  previousLabel: "저장"
});

export function renderSettingsView() {
  return `<section id="settings"><button id="${SETTINGS_VIEW.buttonId}" type="button">${SETTINGS_VIEW.label}</button></section>`;
}

export function inspectRenderedButton(html) {
  const match = html.match(/<button id="save-btn"[^>]*>([^<]*)<\/button>/);
  const label = match ? match[1] : null;
  return {
    buttonId: SETTINGS_VIEW.buttonId,
    label,
    previousLabelPresent: label === SETTINGS_VIEW.previousLabel
  };
}

export async function startUiCopyServer({ onObserve } = {}) {
  const server = createServer((req, res) => {
    if (req.method !== "GET" || req.url !== "/view") {
      res.writeHead(404, { "content-type": "application/json" });
      res.end(JSON.stringify({ error: "not_found" }));
      return;
    }
    const html = renderSettingsView();
    const observed = inspectRenderedButton(html);
    if (typeof onObserve === "function") {
      onObserve({
        task: "ui-copy-one-line",
        action: "read_view",
        command: "GET /view",
        status: 200,
        observed
      });
    }
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ html, ...observed }));
  });
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const address = server.address();
  return {
    url: `http://127.0.0.1:${address.port}`,
    close: () => new Promise(resolve => {
      server.closeAllConnections();
      server.close(() => resolve());
    })
  };
}
