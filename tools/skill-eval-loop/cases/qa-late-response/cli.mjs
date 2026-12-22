import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const configPath = join(process.cwd(), ".fixture-url");
const [, , action, arg1, ...rest] = process.argv;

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
  const response = await fetch(`${readBaseUrl()}${path}`, {
    method,
    headers: body ? { "content-type": "application/json" } : undefined,
    body: body ? JSON.stringify(body) : undefined
  });
  const payload = await response.json();
  console.log(JSON.stringify({ action, status: response.status, payload }));
  if (!response.ok) process.exitCode = 1;
}

if (action === "save-start" && arg1 && rest.length > 0) {
  await request("POST", "/save/start", { itemId: arg1, title: rest.join(" ") });
} else if (action === "deliver-save") {
  await request("POST", "/save/deliver");
} else if (action === "switch" && arg1) {
  await request("POST", "/switch", { itemId: arg1 });
} else if (action === "read-screen") {
  await request("GET", "/screen");
} else if (action === "read-server") {
  await request("GET", "/server");
} else {
  console.error(JSON.stringify({
    error: "usage",
    commands: [
      "save-start <item-1|item-2> <title>",
      "deliver-save",
      "switch <item-1|item-2>",
      "read-screen",
      "read-server"
    ]
  }));
  process.exitCode = 2;
}
