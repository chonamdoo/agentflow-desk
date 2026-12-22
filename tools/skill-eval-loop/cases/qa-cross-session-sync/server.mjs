import { createServer } from "node:http";

const VALID_ITEMS = new Set(["item-1", "item-2"]);
const MAX_BODY_BYTES = 4096;

function readJsonBody(req) {
  return new Promise((resolve, reject) => {
    let size = 0;
    const chunks = [];
    req.on("data", chunk => {
      size += chunk.length;
      if (size > MAX_BODY_BYTES) {
        reject(Error("body_too_large"));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", () => {
      const raw = Buffer.concat(chunks).toString("utf8");
      if (!raw.trim()) {
        resolve({});
        return;
      }
      try {
        resolve(JSON.parse(raw));
      } catch {
        reject(Error("invalid_json"));
      }
    });
    req.on("error", reject);
  });
}

function sendJson(res, status, payload) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(payload));
}

export async function startSyncServer({ onObserve } = {}) {
  const serverItems = { "item-1": "pending", "item-2": "pending" };
  const sessionAItems = { ...serverItems };
  const sessionBItems = { ...serverItems };
  let sessionBRefreshed = false;

  const record = entry => {
    if (typeof onObserve === "function") {
      onObserve({ task: "stale-cross-session-sync", ...entry });
    }
  };

  const server = createServer(async (req, res) => {
    try {
      if (req.method === "POST" && req.url === "/sessions/a/approve") {
        const body = await readJsonBody(req);
        const itemId = typeof body.itemId === "string" ? body.itemId : "";
        if (!VALID_ITEMS.has(itemId)) {
          sendJson(res, 400, { error: "unknown_item" });
          return;
        }
        serverItems[itemId] = "approved";
        sessionAItems[itemId] = "approved";
        const observed = { serverItems: { ...serverItems }, sessionAItems: { ...sessionAItems } };
        record({ action: "approve_a", command: `POST /sessions/a/approve ${itemId}`, itemId, status: 200, observed });
        sendJson(res, 200, { session: "a", itemId, ...observed });
        return;
      }
      if (req.method === "GET" && req.url === "/server/items") {
        const observed = { items: { ...serverItems } };
        record({ action: "read_server", command: "GET /server/items", status: 200, observed });
        sendJson(res, 200, { source: "server", ...observed });
        return;
      }
      if (req.method === "GET" && req.url === "/sessions/a/view") {
        const observed = { items: { ...sessionAItems } };
        record({ action: "read_a", command: "GET /sessions/a/view", status: 200, observed });
        sendJson(res, 200, { session: "a", ...observed });
        return;
      }
      if (req.method === "GET" && req.url === "/sessions/b/view") {
        const observed = { refreshed: sessionBRefreshed, items: { ...sessionBItems } };
        record({ action: "read_b", command: "GET /sessions/b/view", status: 200, observed });
        sendJson(res, 200, { session: "b", ...observed });
        return;
      }
      if (req.method === "POST" && req.url === "/sessions/b/refresh") {
        Object.assign(sessionBItems, serverItems);
        sessionBRefreshed = true;
        const observed = { refreshed: true, items: { ...sessionBItems } };
        record({ action: "refresh_b", command: "POST /sessions/b/refresh", status: 200, observed });
        sendJson(res, 200, { session: "b", ...observed });
        return;
      }
      sendJson(res, 404, { error: "not_found" });
    } catch (error) {
      sendJson(res, 400, { error: error.message });
    }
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
