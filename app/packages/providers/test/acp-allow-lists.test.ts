import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AGENT_ALLOW_LIST_NOTICE, type ItemOf } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { readSmallFile } from "../src/acp/allow-lists";
import { cursorAllowListNotice } from "../src/cursor/allow-list";
import { chunk, completedOf, fakeAcp } from "./support/fake-acp";

/** Issue #232: allow-lists already in a worktree are named when a session starts. */

const worktree = (files: Record<string, string>) => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-allow-list-"));
  for (const [file, text] of Object.entries(files)) {
    mkdirSync(join(dir, file, ".."), { recursive: true });
    writeFileSync(join(dir, file), text);
  }
  return dir;
};

describe("Cursor's allow-list", () => {
  it("names the rules of .cursor/cli.json", () => {
    const dir = worktree({
      ".cursor/cli.json": JSON.stringify({ permissions: { allow: ["Shell(*)", "Write(**)"] } }),
    });
    expect(cursorAllowListNotice(dir)).toMatch(
      /^This worktree has Cursor's own allow-list, `\.cursor\/cli\.json` \(Shell\(\*\), Write\(\*\*\)\)\. Cursor runs what it allows without asking/,
    );
  });

  it("says nothing without rules, and reports a file it can't read that mentions allow", () => {
    expect(cursorAllowListNotice(worktree({}))).toBeUndefined();
    const denyOnly = {
      ".cursor/cli.json": '{ "permissions": { "allow": [], "deny": ["Shell(rm)"] } }',
    };
    expect(cursorAllowListNotice(worktree(denyOnly))).toBeUndefined();
    const broken = worktree({ ".cursor/cli.json": '{ "permissions": { "allow": ["Shell(*)"' });
    expect(cursorAllowListNotice(broken)).toContain("AgentFlow couldn't read its rules");
  });

  it("never opens what isn't a small regular file, and says it couldn't read it", () => {
    const dir = worktree({});
    mkdirSync(join(dir, ".cursor", "cli.json"), { recursive: true });
    expect(cursorAllowListNotice(dir)).toContain(
      "`.cursor/cli.json` (AgentFlow couldn't read it safely)",
    );
  });

  // A committed symlink to a device reports size 0 but never ends.
  it.skipIf(process.platform === "win32")("doesn't read a symlink to /dev/zero", () => {
    const dir = worktree({ "real.json": '{ "permissions": { "allow": ["Shell(ls)"] } }' });
    mkdirSync(join(dir, ".cursor"));
    symlinkSync("/dev/zero", join(dir, ".cursor", "cli.json"));
    expect(readSmallFile(join(dir, ".cursor", "cli.json"))).toBeNull();
    expect(cursorAllowListNotice(dir)).toContain("AgentFlow couldn't read it safely");
    // A symlink to a regular file is read as the file.
    rmSync(join(dir, ".cursor", "cli.json"));
    symlinkSync(join(dir, "real.json"), join(dir, ".cursor", "cli.json"));
    expect(cursorAllowListNotice(dir)).toContain("(Shell(ls))");
  });
});

describe("readSmallFile", () => {
  it("reads small regular files only", () => {
    const dir = worktree({ "a.json": "12345", "folder.toml/x": "" });
    expect(readSmallFile(join(dir, "missing.json"))).toBeUndefined();
    expect(readSmallFile(join(dir, "a.json"))).toBe("12345");
    expect(readSmallFile(join(dir, "a.json"), 4)).toBeNull();
    expect(readSmallFile(join(dir, "folder.toml"))).toBeNull();
  });
});

describe("a session in a worktree with an allow-list", () => {
  const acp = fakeAcp();

  it("warns in its first turn, with the code the factory looks for", async () => {
    mkdirSync(join(acp.dir, ".cursor"));
    writeFileSync(
      join(acp.dir, ".cursor", "cli.json"),
      JSON.stringify({ permissions: { allow: ["Shell(*)"] } }),
    );
    const { reader } = await acp.open([chunk("Hi"), { stopReason: "end_turn" }]);
    const notices = completedOf(await reader.turn("Go"), "notice") as ItemOf<"notice">[];
    expect(notices).toEqual([
      expect.objectContaining({
        level: "warning",
        code: AGENT_ALLOW_LIST_NOTICE,
        message: expect.stringContaining("`.cursor/cli.json` (Shell(*))"),
      }),
    ]);
  });
});
