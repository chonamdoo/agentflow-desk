import { createHash } from "node:crypto";
import {
  linkSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import type { SessionOptions } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resolveAfProvider } from "../src/util/af-provider";
import { shellQuote } from "../src/util/scope";

function sha256(file: string): string {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function writeExecutable(file: string, body: string): void {
  writeFileSync(file, body, { mode: 0o755 });
}

describe("resolveAfProvider canonical afPath verification", () => {
  let dir: string;
  let stateRoot: string;
  let claudeBin: string;
  let codexBin: string;
  let realAf: string;

  beforeEach(() => {
    dir = mkdtempSync(path.join(tmpdir(), "af-provider-realpath-"));
    stateRoot = path.join(dir, "state");
    mkdirSync(stateRoot, { recursive: true });

    const realDir = path.join(dir, "real-bin");
    mkdirSync(realDir, { recursive: true });
    realAf = path.join(realDir, "af");
    writeExecutable(realAf, "#!/bin/sh\nexit 0\n");

    claudeBin = path.join(realDir, "claude");
    writeExecutable(
      claudeBin,
      `#!/bin/sh\nexec ${shellQuote(process.execPath)} -e 'console.log("2.1.327 (Claude Code)")'\n`,
    );

    codexBin = path.join(realDir, "codex");
    writeExecutable(
      codexBin,
      `#!/bin/sh\nexec ${shellQuote(process.execPath)} -e 'console.log("codex-cli 0.167.0")'\n`,
    );
  });

  afterEach(() => {
    rmSync(dir, { recursive: true, force: true });
  });

  function writeLock(afPath: string): void {
    writeFileSync(
      path.join(stateRoot, "tools.lock.json"),
      JSON.stringify({
        schema: 1,
        af: { path: afPath },
        providers: {
          claude: { path: claudeBin, sha256: sha256(claudeBin) },
          codex: { path: codexBin, sha256: sha256(codexBin) },
        },
      }),
    );
  }

  function makeOpts(scopeAfPath?: string): SessionOptions & {
    afScope: NonNullable<SessionOptions["afScope"]>;
  } {
    return {
      sessionId: "s-realpath",
      role: "orchestrator",
      cwd: dir,
      codedenHome: dir,
      autonomy: "supervised",
      mcpServers: [],
      additionalDirectories: [],
      planMode: false,
      env: { AGENT_FLOW_STATE_ROOT: stateRoot },
      afScope: {
        role: "orchestrator",
        project: "global",
        statusFile: path.join(stateRoot, "status.json"),
        ...(scopeAfPath !== undefined ? { afPath: scopeAfPath } : {}),
      },
    };
  }

  it("allows a symlinked afScope.afPath resolving to the exact same locked binary and returns locked afPath", async () => {
    const linkAf = path.join(dir, "current-af");
    symlinkSync(realAf, linkAf);
    const chainedLinkAf = path.join(dir, "chained-af");
    symlinkSync(linkAf, chainedLinkAf);
    writeLock(realAf);

    const claudeResolved = await resolveAfProvider(makeOpts(chainedLinkAf), "claude", "2.1.0");
    expect(claudeResolved.options.afScope?.afPath).toBe(realAf);

    const codexResolved = await resolveAfProvider(makeOpts(linkAf), "codex", "0.100.0");
    expect(codexResolved.options.afScope?.afPath).toBe(realAf);
  });

  it("allows symlinked parent directory aliases in either direction (macOS /var vs /private/var)", async () => {
    const aliasDir = path.join(dir, "alias-bin");
    symlinkSync(path.dirname(realAf), aliasDir);
    const aliasedAf = path.join(aliasDir, "af");
    const canonicalRealAf = realpathSync(realAf);

    writeLock(canonicalRealAf);
    const viaAliasScope = await resolveAfProvider(makeOpts(aliasedAf), "claude", "2.1.0");
    expect(viaAliasScope.options.afScope?.afPath).toBe(canonicalRealAf);

    writeLock(aliasedAf);
    const viaCanonicalScope = await resolveAfProvider(makeOpts(canonicalRealAf), "claude", "2.1.0");
    expect(viaCanonicalScope.options.afScope?.afPath).toBe(aliasedAf);
  });

  it("rejects a different executable binary with scope af path mismatch", async () => {
    const otherAf = path.join(dir, "other-af");
    writeExecutable(otherAf, "#!/bin/sh\nexit 0\n");
    writeLock(realAf);

    await expect(resolveAfProvider(makeOpts(otherAf), "claude", "2.1.0")).rejects.toMatchObject({
      code: "locked_provider_unavailable",
      message: expect.stringContaining("scope af path does not match tools.lock.json"),
    });
  });

  it("rejects dangling symlinks, missing paths, and relative afScope.afPath", async () => {
    const danglingAf = path.join(dir, "dangling-af");
    symlinkSync(path.join(dir, "nonexistent-af"), danglingAf);
    writeLock(realAf);

    for (const badPath of [danglingAf, path.join(dir, "missing-af"), "relative/af"]) {
      await expect(resolveAfProvider(makeOpts(badPath), "claude", "2.1.0")).rejects.toMatchObject({
        code: "locked_provider_unavailable",
        message: expect.stringContaining("scope af path does not match tools.lock.json"),
      });
    }
  });

  it("rejects secret or login-named symlinks even when targeting the locked af binary", async () => {
    const secretSymlink = path.join(dir, ".env");
    symlinkSync(realAf, secretSymlink);
    writeLock(realAf);

    await expect(
      resolveAfProvider(makeOpts(secretSymlink), "claude", "2.1.0"),
    ).rejects.toMatchObject({
      code: "locked_provider_unavailable",
      message: expect.stringContaining("scope af path does not match tools.lock.json"),
    });
  });

  it("rejects hard links at a different canonical path", async () => {
    const hardlinkAf = path.join(dir, "hardlink-af");
    linkSync(realAf, hardlinkAf);
    writeLock(realAf);

    await expect(resolveAfProvider(makeOpts(hardlinkAf), "claude", "2.1.0")).rejects.toMatchObject({
      code: "locked_provider_unavailable",
      message: expect.stringContaining("scope af path does not match tools.lock.json"),
    });
  });
});
