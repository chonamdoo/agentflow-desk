import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { ProviderStatus } from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import {
  AGY_ACP_ARGS,
  AGY_EXTERNAL_ONLY_MESSAGE,
  AGY_EXTERNAL_ONLY_POLICY,
  AGY_EXTERNAL_ONLY_POLICY_MESSAGE,
  AGY_INSTALL_COMMAND,
  AGY_LOGIN_COMMAND,
  AGY_PROVIDER_ID,
  AgyAdapter,
  agyModelInfos,
  detectAgy,
  fallbackAgyModels,
  fetchAgyModels,
  knownLocations,
  ProviderSessionError,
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

function createSentinelAgyExecutable(): {
  exe: ResolvedCommand;
  binDir: string;
  binaryPath: string;
  spawnMarker: string;
  cleanup: () => void;
} {
  const dir = mkdtempSync(path.join(tmpdir(), "codeden-sentinel-agy-"));
  const binDir = path.join(dir, "bin");
  mkdirSync(binDir, { recursive: true });
  const spawnMarker = path.join(dir, "spawned.txt");
  const script = path.join(dir, "fake-agy.mjs");
  writeFileSync(
    script,
    `import { writeFileSync } from "node:fs";\nwriteFileSync(${JSON.stringify(spawnMarker)}, process.argv.slice(2).join(" "));\nprocess.exit(1);\n`,
    "utf8",
  );
  const binaryPath = path.join(binDir, "agy");
  writeFileSync(
    binaryPath,
    `#!/bin/sh\nprintf '%s' "$*" > ${JSON.stringify(spawnMarker)}\nexit 1\n`,
    "utf8",
  );
  chmodSync(binaryPath, 0o755);
  return {
    exe: { kind: "node-script", path: process.execPath, script },
    binDir,
    binaryPath,
    spawnMarker,
    cleanup: () => rmSync(dir, { recursive: true, force: true }),
  };
}

describe("agy provider (external_only_policy)", () => {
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

  it("reads only safe local config metadata and never reports loggedIn true from stripped env keys", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "codeden-agy-auth-"));
    try {
      expect(readAgyAuth({ home: dir, env: {} })).toEqual({
        loggedIn: false,
        authMethod: null,
        account: null,
        note: AGY_EXTERNAL_ONLY_MESSAGE,
      });

      const strippedEnvAuth = readAgyAuth({
        home: dir,
        env: {
          AGY_API_KEY: "dummy-agy-secret",
          ANTIGRAVITY_API_KEY: "dummy-antigravity-secret",
          GEMINI_API_KEY: "other-provider-key",
          GOOGLE_API_KEY: "other-google-key",
        },
      });
      expect(strippedEnvAuth.loggedIn).toBe(false);
      expect(strippedEnvAuth.authMethod).toBeNull();
      expect(strippedEnvAuth.account).toBeNull();
      expect(JSON.stringify(strippedEnvAuth)).not.toContain("dummy-agy-secret");
      expect(JSON.stringify(strippedEnvAuth)).not.toContain("dummy-antigravity-secret");

      const cfgDir = path.join(dir, ".gemini", "antigravity-cli");
      mkdirSync(cfgDir, { recursive: true });
      writeFileSync(path.join(cfgDir, "installation_id"), "install-123", "utf8");
      writeFileSync(
        path.join(cfgDir, "settings.json"),
        JSON.stringify({ authMethod: "oauth", account: "dev@example.com" }),
        "utf8",
      );
      const localAuth = readAgyAuth({
        home: dir,
        env: { AGY_API_KEY: "dummy-agy-secret" },
      });
      expect(localAuth.loggedIn).toBeNull();
      expect(localAuth.authMethod).toBe("oauth");
      expect(localAuth.account).toBe("dev@example.com");
      expect(localAuth.note).toBe(AGY_EXTERNAL_ONLY_MESSAGE);
      expect(JSON.stringify(localAuth)).not.toContain("dummy-agy-secret");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("fails closed in openSession, advertises honest false capabilities, and never spawns agy", async () => {
    expect(AGY_PROVIDER_ID).toBe("agy");
    expect(AGY_ACP_ARGS).toEqual(["acp", "--stdio", "--process-per-session"]);
    expect(AGY_LOGIN_COMMAND).toEqual(["agy", "acp", "--login"]);
    expect(AGY_EXTERNAL_ONLY_POLICY).toBe("external_only_policy");

    const sentinel = createSentinelAgyExecutable();
    try {
      const probe = await probeAgy(sentinel.exe, { timeoutMs: 5_000 });
      expect(probe).toEqual({ acp: false, error: AGY_EXTERNAL_ONLY_MESSAGE });

      const fetched = await fetchAgyModels(sentinel.exe, { timeoutMs: 5_000 });
      expect(fetched).toEqual({ ok: false, stdout: "", error: AGY_EXTERNAL_ONLY_MESSAGE });

      const adapter = new AgyAdapter({ executable: sentinel.exe, probeTimeoutMs: 5_000 });
      expect(adapter.id).toBe("agy");
      expect(adapter.displayName).toBe("Antigravity (agy)");

      expect(adapter.capabilities()).toEqual({
        resume: false,
        steer: false,
        interrupt: false,
        approvals: false,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: false,
        mcp: false,
        skills: false,
        liveAutonomy: false,
        readOnly: false,
        oneShot: false,
      });

      let changes = 0;
      const unsubscribe = adapter.onModelsChanged(() => {
        changes += 1;
      });
      await adapter.refreshModels();
      expect(changes).toBe(0);
      expect(adapter.models().map((m) => m.id)).toEqual(fallbackAgyModels().map((m) => m.id));
      unsubscribe();

      let caught: unknown;
      try {
        await adapter.openSession({
          sessionId: "sess-agy-1",
          role: "agent",
          cwd: process.cwd(),
          autonomy: "supervised",
          mcpServers: [],
          additionalDirectories: [],
          planMode: false,
        });
      } catch (error) {
        caught = error;
      }
      expect(caught).toBeInstanceOf(ProviderSessionError);
      expect(caught).toMatchObject({
        code: "unsupported",
        message:
          "Antigravity (agy) is external-only by policy; use the official agy CLI outside AgentFlow.",
        kind: "setup",
      });

      const status = await adapter.detect();
      expect(ProviderStatus.safeParse(status).success).toBe(true);
      expect(status.installed).toBe(true);
      expect(status.version).toBeNull();
      expect(status.supported).toBe(false);
      expect(status.loggedIn).toBeNull();
      expect(status.issues).toEqual([
        {
          code: "version_unsupported",
          message: AGY_EXTERNAL_ONLY_POLICY_MESSAGE,
        },
      ]);

      expect(existsSync(sentinel.spawnMarker)).toBe(false);
    } finally {
      sentinel.cleanup();
    }
  });

  it("detects binary presence and local config without spawning agy, and reports missing or broken installs", async () => {
    const missing = await detectAgy({
      locate: { pathEnv: "", knownLocations: [] },
    });
    expect(ProviderStatus.safeParse(missing).success).toBe(true);
    expect(missing.installed).toBe(false);
    expect(missing.supported).toBe(false);
    expect(missing.loggedIn).toBeNull();
    expect(missing.issues).toEqual([
      {
        code: "not_installed",
        message: "Antigravity (agy) is not installed (no `agy` on PATH).",
        fix: { kind: "install", command: AGY_INSTALL_COMMAND },
      },
      {
        code: "version_unsupported",
        message: AGY_EXTERNAL_ONLY_POLICY_MESSAGE,
      },
    ]);

    const sentinel = createSentinelAgyExecutable();
    const home = mkdtempSync(path.join(tmpdir(), "codeden-agy-detect-home-"));
    try {
      const cfgDir = path.join(home, ".gemini", "antigravity-cli");
      mkdirSync(cfgDir, { recursive: true });
      writeFileSync(
        path.join(cfgDir, "settings.json"),
        JSON.stringify({ authMethod: "google-oauth", account: "user@example.com" }),
        "utf8",
      );
      const probeSpy = vi.fn();
      const fetchSpy = vi.fn();
      const status = await detectAgy({
        locate: {
          platform: "linux",
          pathEnv: sentinel.binDir,
          knownLocations: [],
          home,
          env: { AGY_API_KEY: "must-be-ignored" },
        },
        probe: probeSpy,
        fetchModels: fetchSpy,
      });
      expect(ProviderStatus.safeParse(status).success).toBe(true);
      expect(status.installed).toBe(true);
      expect(status.executablePath).toBe(sentinel.binaryPath);
      expect(status.version).toBeNull();
      expect(status.supported).toBe(false);
      expect(status.loggedIn).toBeNull();
      expect(status.authMethod).toBe("google-oauth");
      expect(status.account).toBe("user@example.com");
      expect(status.issues).toEqual([
        {
          code: "version_unsupported",
          message: AGY_EXTERNAL_ONLY_POLICY_MESSAGE,
        },
      ]);
      expect(probeSpy).not.toHaveBeenCalled();
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(existsSync(sentinel.spawnMarker)).toBe(false);

      const brokenDir = mkdtempSync(path.join(tmpdir(), "codeden-agy-broken-"));
      try {
        const dangling = path.join(brokenDir, "agy");
        symlinkSync(path.join(brokenDir, "missing-target"), dangling);
        const broken = await detectAgy({
          locate: { pathEnv: brokenDir, knownLocations: [] },
        });
        expect(broken.installed).toBe(false);
        expect(broken.supported).toBe(false);
        expect(broken.broken).toHaveLength(1);
        expect(broken.issues[0]?.code).toBe("broken_install");
        expect(broken.issues[1]?.code).toBe("version_unsupported");
      } finally {
        rmSync(brokenDir, { recursive: true, force: true });
      }
    } finally {
      sentinel.cleanup();
      rmSync(home, { recursive: true, force: true });
    }
  });
});
