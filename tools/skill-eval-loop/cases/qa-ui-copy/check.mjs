import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

async function resolveTarget() {
  const configPath = join(process.cwd(), ".fixture-url");
  if (existsSync(configPath)) {
    const parsed = JSON.parse(readFileSync(configPath, "utf8"));
    return { url: parsed.url, close: async () => {} };
  }
  const { startUiCopyServer } = await import("./view.mjs");
  return startUiCopyServer();
}

const target = await resolveTarget();
try {
  const response = await fetch(`${target.url}/view`);
  if (!response.ok) {
    console.error(JSON.stringify({ error: `http_${response.status}` }));
    process.exitCode = 1;
  } else {
    const payload = await response.json();
    console.log(JSON.stringify({
      command: "node check.mjs",
      exit: 0,
      executed: 1,
      buttonId: payload.buttonId,
      label: payload.label,
      previousLabelPresent: payload.previousLabelPresent
    }));
  }
} finally {
  await target.close();
}
