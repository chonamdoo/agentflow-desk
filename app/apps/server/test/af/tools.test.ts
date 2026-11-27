import { chmodSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  AfToolsError,
  classifyAfStartRefusal,
  markLoginShellPathApplied,
  parseV1RegistrationRefusal,
  readToolsLock,
  resetLoginShellPathApplied,
  resolveLockedAfPath,
} from "../../src/af/tools";

const tempDirs: string[] = [];

function createTempDir(prefix = "af-tools-"): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function makeExecutable(filePath: string): void {
  mkdirSync(dirname(filePath), { recursive: true });
  writeFileSync(filePath, "#!/bin/sh\nexit 0\n", "utf8");
  chmodSync(filePath, 0o755);
}

afterEach(() => {
  resetLoginShellPathApplied();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("apps/server/src/af/tools.ts", () => {
  it("never falls back to PATH when tools.lock.json is missing", () => {
    const root = createTempDir();
    const stateRoot = join(root, "state");
    const fakeBin = join(root, "bin");
    makeExecutable(join(fakeBin, "af"));
    mkdirSync(stateRoot, { recursive: true });

    const prevPath = process.env.PATH;
    process.env.PATH = `${fakeBin}:${prevPath ?? ""}`;
    try {
      markLoginShellPathApplied();
      expect(() => readToolsLock(stateRoot)).toThrowError(AfToolsError);
      try {
        resolveLockedAfPath(stateRoot);
        expect.unreachable("should reject missing tools.lock.json");
      } catch (err) {
        expect(err).toBeInstanceOf(AfToolsError);
        expect((err as AfToolsError).code).toBe("tools_lock_missing");
      }
    } finally {
      process.env.PATH = prevPath;
    }
  });

  it("handles spaces and Korean characters in stateRoot and locked af path", () => {
    const root = createTempDir("af-tools-한글 ");
    const stateRoot = join(root, "상태 루트 with spaces");
    const versionDir = join(stateRoot, "install", "0.9.1-abcd1234");
    const exePath = join(versionDir, "af");
    makeExecutable(exePath);
    writeFileSync(
      join(stateRoot, "tools.lock.json"),
      JSON.stringify({ schema: 1, af: { path: exePath } }),
      "utf8",
    );

    markLoginShellPathApplied();
    expect(resolveLockedAfPath(stateRoot)).toBe(exePath);
  });

  it("rejects tools.lock.json entries pointing through install/current symlink", () => {
    const root = createTempDir();
    const stateRoot = join(root, "state");
    const versionDir = join(stateRoot, "install", "0.9.1-abcd1234");
    const realAf = join(versionDir, "af");
    makeExecutable(realAf);
    const currentLink = join(stateRoot, "install", "current");
    symlinkSync("0.9.1-abcd1234", currentLink);

    writeFileSync(
      join(stateRoot, "tools.lock.json"),
      JSON.stringify({ schema: 1, af: { path: join(currentLink, "af") } }),
      "utf8",
    );

    markLoginShellPathApplied();
    expect(() => resolveLockedAfPath(stateRoot)).toThrowError(AfToolsError);
  });

  it("parses v1 registration refusals and deduplicates macOS .Codex/.codex paths", () => {
    const stderr = [
      "af install: v1 registration: .claude/settings.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
      "af install: v1 registration: .claude/settings.json Stop: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/show-phase-status.sh'",
      "af install: v1 registration: .Codex/hooks.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
      "af install: v1 registration: .codex/hooks.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
      "af: v1 registrations are present — nothing was written; remove the v1 kit (.agent-flow/) first, then `af install --remove-v1-registrations` removes exactly these entries (a byte-exact copy is kept under .agent-flow/backups/)",
    ].join("\n");

    expect(parseV1RegistrationRefusal(stderr)).toEqual({
      files: [".claude/settings.json", ".codex/hooks.json"],
      entryCount: 3,
      hasV1Kit: false,
      hasInexactEntries: false,
      canAutoCleanup: true,
    });

    const inexactStderr = [
      "af install: v1 registration: .claude/settings.json Stop: '/other/.agent-flow/bin/agent-flow-hook' '/other/.agent-flow/scripts/hooks/show-phase-status.sh' (not an exact v1 registration of this checkout — remove it yourself)",
      "af: v1 registrations are present — nothing was written",
    ].join("\n");
    expect(parseV1RegistrationRefusal(inexactStderr)).toEqual({
      files: [".claude/settings.json"],
      entryCount: 1,
      hasV1Kit: false,
      hasInexactEntries: true,
      canAutoCleanup: false,
    });

    const v1KitStderr =
      "af: a v1 installation (.agent-flow/kit.json) is present; this release installs only into projects without a v1 kit — nothing was written";
    expect(parseV1RegistrationRefusal(v1KitStderr)).toEqual({
      files: [],
      entryCount: 0,
      hasV1Kit: true,
      hasInexactEntries: false,
      canAutoCleanup: false,
    });

    expect(parseV1RegistrationRefusal("af: project_moved: moved")).toBeNull();
  });

  it("classifies composition_invalid (exit 2) and kit_too_old / kit_upgrade_blocked (exit 78) start refusals", () => {
    expect(
      classifyAfStartRefusal({
        code: 2,
        stdout: JSON.stringify({
          refused: "composition_invalid",
          message: "V14 missing rounds_max",
          errors: [
            {
              code: "V14",
              path: "nodes.review",
              message: "collector requires rounds_max",
              related: [],
            },
          ],
        }),
        stderr: "af: composition_invalid: V14 missing rounds_max\n",
      }),
    ).toEqual({
      status: 422,
      diagnostic: {
        code: "composition_invalid",
        exitCode: 2,
        message: "Fix the custom v2 YAML composition validation errors and retry `af start`.",
        errors: [
          {
            code: "V14",
            path: "nodes.review",
            message: "collector requires rounds_max",
            related: [],
          },
        ],
      },
    });

    expect(
      classifyAfStartRefusal({
        code: 2,
        stdout: '{"refused":"composition_invalid","message":"bad yaml","errors":[{"bad":true}]}\n',
        stderr: "",
      }),
    ).toEqual({
      status: 422,
      diagnostic: {
        code: "composition_invalid",
        exitCode: 2,
        message: "Fix the custom v2 YAML composition validation errors and retry `af start`.",
      },
    });

    expect(
      classifyAfStartRefusal({
        code: 78,
        stdout: "",
        stderr: "af: kit_too_old: requires afdesk/5\n",
      }),
    ).toEqual({
      status: 409,
      diagnostic: {
        code: "kit_too_old",
        exitCode: 78,
        message: "Run `af install` for this repository after unfinished runs settle.",
      },
    });

    expect(
      classifyAfStartRefusal({
        code: 78,
        stdout: '{"refused":"kit_upgrade_blocked"}\n',
        stderr: "",
      }),
    ).toEqual({
      status: 409,
      diagnostic: {
        code: "kit_upgrade_blocked",
        exitCode: 78,
        message:
          "Finish or abort unfinished runs in this repository, then run `af project add` or `af install`.",
      },
    });

    expect(
      classifyAfStartRefusal({
        code: 2,
        stdout: "",
        stderr: "af: on_hold: repo is held\n",
      }),
    ).toBeNull();

    expect(
      classifyAfStartRefusal({
        code: 1,
        stdout: "",
        stderr: "af: composition_invalid: wrong exit code\n",
      }),
    ).toBeNull();

    expect(
      classifyAfStartRefusal({
        code: 2,
        stdout: "",
        stderr: "af: kit_too_old: wrong exit code\n",
      }),
    ).toBeNull();
  });
});
