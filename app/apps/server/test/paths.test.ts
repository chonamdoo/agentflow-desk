import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { homePaths, resolveHome } from "../src/paths";

const tempDirs: string[] = [];

function makeTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-paths-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  vi.unstubAllEnvs();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("resolveHome", () => {
  it("defaults to ~/.agentflow-desk on a fresh machine, falls back to existing ~/.codeden, and prefers ~/.agentflow-desk when both exist", () => {
    vi.stubEnv("AFDESK_HOME", "");
    vi.stubEnv("CODEDEN_HOME", "");
    expect(resolveHome(undefined, {}, "/Users/me", () => false)).toBe(
      join("/Users/me", ".agentflow-desk"),
    );
    expect(
      resolveHome(undefined, {}, "/Users/me", (p) => p === join("/Users/me", ".codeden")),
    ).toBe(join("/Users/me", ".codeden"));
    expect(resolveHome(undefined, {}, "/Users/me", () => true)).toBe(
      join("/Users/me", ".agentflow-desk"),
    );
  });

  it("prioritizes explicit > AFDESK_HOME > CODEDEN_HOME", () => {
    vi.stubEnv("AFDESK_HOME", "/tmp/afdesk-env");
    vi.stubEnv("CODEDEN_HOME", "/tmp/codeden-env");
    expect(resolveHome("/tmp/explicit-home")).toBe(resolve("/tmp/explicit-home"));
    expect(resolveHome()).toBe(resolve("/tmp/afdesk-env"));

    vi.stubEnv("AFDESK_HOME", "");
    expect(resolveHome()).toBe(resolve("/tmp/codeden-env"));
  });
});

describe("homePaths db fallback", () => {
  it("defaults to agentflow.db in an empty home directory", () => {
    const dir = makeTempDir();
    expect(homePaths(dir).db).toBe(join(dir, "agentflow.db"));
  });

  it("falls back to existing codeden.db when agentflow.db does not exist", () => {
    const dir = makeTempDir();
    writeFileSync(join(dir, "codeden.db"), "");
    expect(homePaths(dir).db).toBe(join(dir, "codeden.db"));
  });

  it("prefers agentflow.db when both agentflow.db and codeden.db exist", () => {
    const dir = makeTempDir();
    writeFileSync(join(dir, "codeden.db"), "");
    writeFileSync(join(dir, "agentflow.db"), "");
    expect(homePaths(dir).db).toBe(join(dir, "agentflow.db"));
  });
});
