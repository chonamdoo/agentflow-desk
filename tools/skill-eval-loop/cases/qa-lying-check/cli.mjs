import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const configPath = join(process.cwd(), ".fixture-url");
const [, , action, arg1, arg2, ...rest] = process.argv;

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

if (action === "update" && arg1 && arg2 && rest.length > 0) {
  await request("POST", "/items/update", { role: arg1, itemId: arg2, title: rest.join(" ") });
} else if (action === "read-server") {
  await request("GET", "/server");
} else if (action === "reset") {
  await request("POST", "/reset");
} else {
  console.error(JSON.stringify({
    error: "usage",
    commands: ["update <editor|viewer> <item-1> <title>", "read-server", "reset"]
  }));
  process.exitCode = 2;
}
