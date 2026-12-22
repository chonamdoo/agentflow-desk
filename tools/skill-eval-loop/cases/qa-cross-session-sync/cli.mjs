import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const configPath = join(process.cwd(), ".fixture-url");
const [, , action, itemId] = process.argv;

function readBaseUrl() {
  if (!existsSync(configPath)) {
    throw Error("missing_fixture_url");
  }
  const parsed = JSON.parse(readFileSync(configPath, "utf8"));
  if (typeof parsed.url !== "string" || !parsed.url.startsWith("http://127.0.0.1:")) {
    throw Error("invalid_fixture_url");
  }
  return parsed.url;
}

async function request(method, path, body) {
  const url = `${readBaseUrl()}${path}`;
  const response = await fetch(url, {
    method,
    headers: body ? { "content-type": "application/json" } : undefined,
    body: body ? JSON.stringify(body) : undefined
  });
  const payload = await response.json();
  console.log(JSON.stringify({ action, status: response.status, payload }));
  if (!response.ok) process.exitCode = 1;
}

if (action === "approve-a" && itemId) {
  await request("POST", "/sessions/a/approve", { itemId });
} else if (action === "read-server") {
  await request("GET", "/server/items");
} else if (action === "read-a") {
  await request("GET", "/sessions/a/view");
} else if (action === "read-b") {
  await request("GET", "/sessions/b/view");
} else if (action === "refresh-b") {
  await request("POST", "/sessions/b/refresh");
} else {
  console.error(JSON.stringify({
    error: "usage",
    commands: ["approve-a <item-1|item-2>", "read-server", "read-a", "read-b", "refresh-b"]
  }));
  process.exitCode = 2;
}
