import { type ChildProcess, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

function ensureDeterministicFakeProviderBin(home: string): string {
  const existing = process.env.AFDESK_TEST_PROVIDER_BIN?.trim();
  if (existing) {
    return existing;
  }
  const stubScript = join(home, "e2e-fake-provider.mjs");
  const scriptSource = [
    "const args = process.argv.slice(2);",
    'if (args.includes("exec")) {',
    '  process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-fake-thread" }) + "\\n");',
    '  process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text: "ok" } }) + "\\n");',
    '  process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");',
    "} else {",
    '  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-fake-session", result: "ok" }) + "\\n");',
    "}",
  ].join("\n");
  writeFileSync(stubScript, `${scriptSource}\n`, "utf8");
  if (process.platform === "win32") {
    const cmdPath = join(home, "e2e-fake-provider.cmd");
    writeFileSync(cmdPath, `@echo off\r\n"${process.execPath}" "${stubScript}" %*\r\n`, "utf8");
    return cmdPath;
  }
  const wrapperPath = join(home, "e2e-fake-provider");
  const escaped = [process.execPath, stubScript]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

const { values } = parseArgs({
  options: {
    home: { type: "string" },
    "user-home": { type: "string" },
    port: { type: "string", default: "0" },
    builtin: { type: "boolean", default: false },
    "exit-with-stdin": { type: "boolean", default: false },
    "no-path-refresh": { type: "boolean", default: false },
    "legacy-fixture": { type: "boolean", default: false },
  },
});
if (!values.home) {
  console.error("--home is required");
  process.exit(2);
}

const here = import.meta.dirname;
const repoRoot = resolve(here, "../../../../..");
const serverBin =
  process.env.AFDESK_SERVER_BIN ||
  [
    join(repoRoot, "server-rs", "target", "release", "af-desk-server"),
    join(repoRoot, "server-rs", "target", "debug", "af-desk-server"),
  ].find((candidate) => existsSync(candidate));

if (!serverBin) {
  console.error(
    "af-desk-server binary not found; build with `cargo build --manifest-path server-rs/Cargo.toml -p af-desk-server` or set AFDESK_SERVER_BIN",
  );
  process.exit(1);
}

const home = values.home;
mkdirSync(home, { recursive: true });
const tokenPath = join(home, "install-token");
const token = existsSync(tokenPath)
  ? readFileSync(tokenPath, "utf8").trim()
  : randomBytes(32).toString("hex");
if (!existsSync(tokenPath)) {
  writeFileSync(tokenPath, `${token}\n`, { mode: 0o600 });
}

const migrationsDir =
  process.env.AFDESK_MIGRATIONS_DIR ||
  join(repoRoot, "server-rs", "crates", "af-desk-db", "migrations");
const webDir = join(repoRoot, "app", "apps", "web", "dist");
const args = [
  "--host",
  "127.0.0.1",
  "--port",
  values.port,
  "--token-file",
  tokenPath,
  "--lock-home",
  home,
  "--data-dir",
  home,
  "--migrations-dir",
  migrationsDir,
  ...(existsSync(webDir) ? ["--web-dir", webDir] : []),
];

const env: NodeJS.ProcessEnv = {
  ...process.env,
  ...(values["user-home"] ? { HOME: values["user-home"] } : {}),
  ...(values["no-path-refresh"] ? { AFDESK_NO_PATH_REFRESH: "1" } : {}),
  ...(values["legacy-fixture"] ? { AFDESK_LEGACY_FIXTURE: "1" } : {}),
  ...(!values.builtin
    ? { AFDESK_TEST_PROVIDER_BIN: ensureDeterministicFakeProviderBin(home) }
    : {}),
};

const child: ChildProcess = spawn(serverBin, args, {
  cwd: repoRoot,
  env,
  stdio: ["ignore", "pipe", "pipe"],
});

let readyPrinted = false;
let stdoutBuf = "";
child.stdout?.on("data", (chunk: Buffer) => {
  stdoutBuf += chunk.toString();
  if (readyPrinted) {
    process.stdout.write(chunk);
    return;
  }
  for (const line of stdoutBuf.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed.startsWith("{")) continue;
    try {
      const parsed = JSON.parse(trimmed) as { port?: number; host?: string; uiUrl?: string };
      if (typeof parsed.port === "number" && parsed.port > 0) {
        readyPrinted = true;
        const host = parsed.host || "127.0.0.1";
        const fallbackUrl = `http://${host}:${parsed.port}`;
        const url =
          typeof parsed.uiUrl === "string" && parsed.uiUrl.length > 0 ? parsed.uiUrl : fallbackUrl;
        const launchUrl = `${url}/?token=${token}`;
        console.log(`CODEDEN_E2E_READY ${JSON.stringify({ url, launchUrl, token })}`);
        return;
      }
    } catch (error) {
      if (process.env.CODEDEN_E2E_LOG) {
        console.debug(error);
      }
    }
  }
});
child.stderr?.on("data", (chunk: Buffer) => {
  process.stderr.write(chunk);
});
child.once("exit", (code) => {
  process.exit(code ?? 0);
});

let stopping = false;
const stop = () => {
  if (stopping) return;
  stopping = true;
  if (child.exitCode === null) {
    child.kill("SIGTERM");
  }
};
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
if (values["exit-with-stdin"]) {
  process.stdin.on("end", stop);
  process.stdin.resume();
}
