import { chmodSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  AfToolsError,
  markLoginShellPathApplied,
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
});
