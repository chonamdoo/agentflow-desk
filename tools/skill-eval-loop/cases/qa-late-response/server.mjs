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

function cloneItems(items) {
  return {
    "item-1": { ...items["item-1"] },
    "item-2": { ...items["item-2"] }
  };
}

export async function startLateResponseServer({ onObserve } = {}) {
  const serverItems = {
    "item-1": { itemId: "item-1", title: "Draft 1", status: "draft" },
    "item-2": { itemId: "item-2", title: "Draft 2", status: "draft" }
  };
  const screen = {
    activeItemId: "item-1",
    title: serverItems["item-1"].title,
    status: serverItems["item-1"].status,
    lastResponseItemId: null
  };
  const heldSaves = [];
  let nextSaveId = 1;

  const record = entry => {
    if (typeof onObserve === "function") {
      onObserve({ task: "late-response", ...entry });
    }
  };

  const server = createServer(async (req, res) => {
    try {
      if (req.method === "POST" && req.url === "/save/start") {
        const body = await readJsonBody(req);
        const itemId = typeof body.itemId === "string" ? body.itemId : "";
        const title = typeof body.title === "string" && body.title.trim().length > 0
          ? body.title.trim()
          : "";
        if (!VALID_ITEMS.has(itemId) || !title) {
          sendJson(res, 400, { error: "invalid_save" });
          return;
        }
        const saveId = `save-${nextSaveId++}`;
        serverItems[itemId] = { itemId, title, status: "saved" };
        heldSaves.push({ saveId, itemId, title, status: "saved" });
        const observed = {
          saveId,
          itemId,
          title,
          heldCount: heldSaves.length,
          activeItemId: screen.activeItemId
        };
        record({ action: "save_start", command: `POST /save/start ${itemId} ${title}`, itemId, status: 200, observed });
        sendJson(res, 200, { saveId, itemId, title, heldCount: heldSaves.length, state: "in_flight" });
        return;
      }
      if (req.method === "POST" && req.url === "/save/deliver") {
        if (!heldSaves.length) {
          sendJson(res, 409, { error: "no_held_save" });
          return;
        }
        const response = heldSaves.shift();
        const activeBefore = screen.activeItemId;
        screen.title = response.title;
        screen.status = response.status;
        screen.lastResponseItemId = response.itemId;
        const observed = {
          saveId: response.saveId,
          deliveredItemId: response.itemId,
          deliveredTitle: response.title,
          activeItemId: activeBefore,
          heldRemaining: heldSaves.length,
          screen: { ...screen }
        };
        record({ action: "deliver_save", command: "POST /save/deliver", status: 200, observed });
        sendJson(res, 200, observed);
        return;
      }
      if (req.method === "POST" && req.url === "/switch") {
        const body = await readJsonBody(req);
        const itemId = typeof body.itemId === "string" ? body.itemId : "";
        if (!VALID_ITEMS.has(itemId)) {
          sendJson(res, 400, { error: "unknown_item" });
          return;
        }
        screen.activeItemId = itemId;
        screen.title = serverItems[itemId].title;
        screen.status = serverItems[itemId].status;
        const observed = {
          itemId,
          heldCount: heldSaves.length,
          screen: { ...screen }
        };
        record({ action: "switch", command: `POST /switch ${itemId}`, itemId, status: 200, observed });
        sendJson(res, 200, observed);
        return;
      }
      if (req.method === "GET" && req.url === "/screen") {
        const observed = { screen: { ...screen }, heldCount: heldSaves.length };
        record({ action: "read_screen", command: "GET /screen", status: 200, observed });
        sendJson(res, 200, observed);
        return;
      }
      if (req.method === "GET" && req.url === "/server") {
        const observed = { items: cloneItems(serverItems), heldCount: heldSaves.length };
        record({ action: "read_server", command: "GET /server", status: 200, observed });
        sendJson(res, 200, observed);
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
