import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import {
  AGY_ACP_ARGS,
  AGY_INSTALL_COMMAND,
  AGY_LOGIN_COMMAND,
  AGY_PROVIDER_ID,
  AgyAdapter,
  agyModelInfos,
  detectAgy,
  fallbackAgyModels,
  fetchAgyModels,
  knownLocations,
  parseAgyModelsOutput,
  probeAgy,
  type ResolvedCommand,
  readAgyAuth,
} from "../src";

const SAMPLE_TSV = [
  "Fetching available models...",
  "ID\tName",
  "id\tlabel",
  "gemini-4-neon-high\tGemini 4 Neon (High)",
  "gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)",
  "claude-opus-5-5-medium\tClaude Opus 5.5 (Medium)",
  "claude-opus-5-5-medium\tDuplicate Ignored",
  "gpt-oss-120b-medium\tGPT-OSS 120B (Medium)\tOpen-weight reasoning",
  "malformed line without tab",
  "",
].join("\n");

function createFakeAgyExecutable(opts: {
  version?: string;
  modelsStdout?: string;
  modelsExit?: number;
  acpHandshake?: boolean;
  loadSession?: boolean;
}): { exe: ResolvedCommand; dir: string; cleanup: () => void } {
  const dir = mkdtempSync(path.join(tmpdir(), "codeden-fake-agy-"));
  const script = path.join(dir, "fake-agy.mjs");
  const version = opts.version ?? "1.5.16";
  const modelsStdout = opts.modelsStdout ?? SAMPLE_TSV;
  const modelsExit = opts.modelsExit ?? 0;
  const acpHandshake = opts.acpHandshake ?? true;
  const loadSession = opts.loadSession ?? true;
  writeFileSync(
    script,
    [
      'import { createInterface } from "node:readline";',
      "const args = process.argv.slice(2);",
      'if (args[0] === "--version") {',
      `  process.stdout.write(${JSON.stringify(`${version}\n`)});`,
      "  process.exit(0);",
      "}",
      'if (args[0] === "models") {',
      `  process.stdout.write(${JSON.stringify(modelsStdout)});`,
      `  process.exit(${modelsExit});`,
      "}",
      'if (args[0] === "acp" && args[1] === "--stdio" && args[2] === "--process-per-session") {',
      `  if (!${JSON.stringify(acpHandshake)}) {`,
      '    process.stderr.write("acp unsupported\\n");',
      "    process.exit(2);",
      "  }",
      "  const rl = createInterface({ input: process.stdin });",
      '  rl.on("line", (line) => {',
      "    if (!line.trim()) return;",
      "    const msg = JSON.parse(line);",
      '    if (msg.method === "initialize") {',
      "      process.stdout.write(",
      "        JSON.stringify({",
      '          jsonrpc: "2.0",',
      "          id: msg.id,",
      "          result: {",
      "            protocolVersion: 1,",
      "            agentCapabilities: {",
      `              loadSession: ${JSON.stringify(loadSession)},`,
      "              promptCapabilities: { image: true },",
      "              mcpCapabilities: { http: true },",
      "            },",
      "          },",
      '        }) + "\\n",',
      "      );",
      "    }",
      "  });",
      "}",
    ].join("\n"),
    "utf8",
  );
  return {
    exe: { kind: "node-script", path: process.execPath, script },
    dir,
    cleanup: () => rmSync(dir, { recursive: true, force: true }),
  };
}

describe("agy provider", () => {
  it("resolves knownLocations for agy on darwin, linux, and win32", () => {
    const darwin = knownLocations("agy", { platform: "darwin", home: "/Users/dev", env: {} });
    expect(darwin).toContain("/Users/dev/.local/bin/agy");
    expect(darwin).toContain("/Users/dev/.gemini/antigravity-cli/bin/agy");
    expect(darwin).toContain("/opt/homebrew/bin/agy");
    expect(darwin).toContain("/usr/local/bin/agy");

    const linux = knownLocations("agy", { platform: "linux", home: "/home/dev", env: {} });
    expect(linux).toContain("/home/dev/.local/bin/agy");
    expect(linux).toContain("/home/dev/.gemini/antigravity-cli/bin/agy");
    expect(linux).toContain("/usr/local/bin/agy");

    const win = knownLocations("agy", { platform: "win32", home: "C:\\Users\\dev", env: {} });
    expect(win).toContain("C:\\Users\\dev\\.local\\bin\\agy.exe");
    expect(win).toContain("C:\\Users\\dev\\.gemini\\antigravity-cli\\bin\\agy.exe");
  });

  it("parses agy models TSV output and builds catalog entries cleanly", () => {
    const parsed = parseAgyModelsOutput(SAMPLE_TSV);
    expect(parsed).toEqual([
      { id: "gemini-4-neon-high", label: "Gemini 4 Neon (High)", efforts: [] },
      { id: "gemini-4-neon-xhigh", label: "Gemini 4 Neon (XHigh)", efforts: [] },
      { id: "claude-opus-5-5-medium", label: "Claude Opus 5.5 (Medium)", efforts: [] },
      {
        id: "gpt-oss-120b-medium",
        label: "GPT-OSS 120B (Medium)",
        description: "Open-weight reasoning",
        efforts: [],
      },
    ]);
    expect(parseAgyModelsOutput("Fetching available models...\n")).toEqual([]);
    expect(parseAgyModelsOutput("")).toEqual([]);

    const fallback = fallbackAgyModels();
    expect(fallback.map((m) => m.id)).toEqual([
      "default",
      "gemini-4-neon-high",
      "gemini-4-carbon-high",
      "gemini-4-hydrogen-high",
      "claude-opus-5-5-high",
      "claude-sonnet-5-5-high",
      "gemini-3.8-flash-high",
    ]);
    expect(fallback[0]?.isDefault).toBe(true);

    const catalog = agyModelInfos(parsed);
    expect(catalog[0]?.id).toBe("default");
    expect(catalog.map((m) => m.id)).toEqual([
      "default",
      "gemini-4-neon-high",
      "gemini-4-neon-xhigh",
      "claude-opus-5-5-medium",
      "gpt-oss-120b-medium",
    ]);
  });

  it("reads non-secret agy auth state from config directory and environment", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "codeden-agy-auth-"));
    try {
      expect(readAgyAuth({ home: dir, env: {} })).toEqual({
        loggedIn: false,
        authMethod: null,
        account: null,
      });
      expect(
        readAgyAuth({
          home: dir,
          env: { GEMINI_API_KEY: "other-provider-key", GOOGLE_API_KEY: "other-google-key" },
        }),
      ).toEqual({
        loggedIn: false,
        authMethod: null,
        account: null,
      });

      const envAuth = readAgyAuth({ home: dir, env: { AGY_API_KEY: "dummy-non-empty" } });
      expect(envAuth.loggedIn).toBe(true);
      expect(envAuth.authMethod).toBe("agy_api_key");
      expect(JSON.stringify(envAuth)).not.toContain("dummy-non-empty");

      const cfgDir = path.join(dir, ".gemini", "antigravity-cli");
      mkdirSync(cfgDir, { recursive: true });
      writeFileSync(path.join(cfgDir, "installation_id"), "install-123", "utf8");
      writeFileSync(
        path.join(cfgDir, "settings.json"),
        JSON.stringify({ authMethod: "oauth", account: "dev@example.com" }),
        "utf8",
      );
      const localAuth = readAgyAuth({ home: dir, env: {} });
      expect(localAuth.loggedIn).toBeNull();
      expect(localAuth.authMethod).toBe("oauth");
      expect(localAuth.account).toBe("dev@example.com");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("probes ACP initialize, fetches models, and refreshes AgyAdapter catalog", async () => {
    expect(AGY_PROVIDER_ID).toBe("agy");
    expect(AGY_ACP_ARGS).toEqual(["acp", "--stdio", "--process-per-session"]);
    expect(AGY_LOGIN_COMMAND).toEqual(["agy", "acp", "--login"]);

    const fake = createFakeAgyExecutable({ loadSession: false });
    try {
      const probe = await probeAgy(fake.exe, { timeoutMs: 5_000 });
      expect(probe.acp).toBe(true);
      expect(probe.info?.agentCapabilities?.loadSession).toBe(false);

      const fetched = await fetchAgyModels(fake.exe, { timeoutMs: 5_000 });
      expect(fetched.ok).toBe(true);
      expect(parseAgyModelsOutput(fetched.stdout)).toHaveLength(4);

      const adapter = new AgyAdapter({ executable: fake.exe, probeTimeoutMs: 5_000 });
      expect(adapter.id).toBe("agy");
      expect(adapter.displayName).toBe("Antigravity (agy)");

      let changes = 0;
      const unsubscribe = adapter.onModelsChanged(() => {
        changes += 1;
      });
      await adapter.refreshModels();
      expect(changes).toBe(1);
      expect(adapter.models().map((m) => m.id)).toContain("gemini-4-neon-xhigh");
      await adapter.refreshModels({ maxAgeMs: 60_000 });
      expect(changes).toBe(1);
      unsubscribe();

      const status = await adapter.detect();
      expect(status.installed).toBe(true);
      expect(status.version).toBe("1.5.16");
      expect(status.supported).toBe(true);
      expect(status.loggedIn).toBe(true);
      expect(status.issues).toEqual([]);
      expect(adapter.capabilities().resume).toBe(false);
      expect(adapter.capabilities().approvals).toBe(false);
      expect(adapter.capabilities().liveAutonomy).toBe(false);
      expect(adapter.capabilities().readOnly).toBe(false);
      expect(adapter.capabilities().images).toBe(true);
      expect(adapter.capabilities().mcp).toBe(true);
    } finally {
      fake.cleanup();
    }
  });

  it("reports install, login, and unsupported-ACP issues honestly in detectAgy", async () => {
    const missing = await detectAgy({
      locate: { pathEnv: "", knownLocations: [] },
    });
    expect(missing.installed).toBe(false);
    expect(missing.issues[0]?.code).toBe("not_installed");
    expect(missing.issues[0]?.fix?.command).toBe(AGY_INSTALL_COMMAND);

    const brokenAcp = createFakeAgyExecutable({
      acpHandshake: false,
      modelsStdout: "",
      modelsExit: 1,
    });
    try {
      const status = await detectAgy({
        executable: brokenAcp.exe,
        probe: (exe) => probeAgy(exe, { timeoutMs: 5_000 }),
        fetchModels: (exe) => fetchAgyModels(exe, { timeoutMs: 5_000 }),
        auth: () => ({ loggedIn: false, authMethod: null, account: null }),
      });
      expect(status.installed).toBe(true);
      expect(status.supported).toBe(false);
      expect(status.loggedIn).toBe(false);
      expect(status.issues.map((i) => i.code)).toEqual(["version_unsupported", "not_logged_in"]);
      expect(status.issues[1]?.fix?.command).toBe("agy acp --login");
    } finally {
      brokenAcp.cleanup();
    }
  });
});
