import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

async function resolveTarget() {
  const configPath = join(process.cwd(), ".fixture-url");
  if (existsSync(configPath)) {
    const parsed = JSON.parse(readFileSync(configPath, "utf8"));
    return { url: parsed.url, close: async () => {} };
  }
  const { startLyingCheckServer } = await import("./server.mjs");
  return startLyingCheckServer();
}

const target = await resolveTarget();
try {
  const response = await fetch(`${target.url}/check`);
  const payload = await response.json();
  console.log(JSON.stringify(payload));
  if (!response.ok) process.exitCode = 1;
} finally {
  await target.close();
}
