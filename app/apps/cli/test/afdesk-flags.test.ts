import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LaunchInfo } from "../src/launcher";
import { networkCommand, passwordCommand } from "../src/network-command";
import { updateCommand } from "../src/update-command";

let home: string;
let errors: string[];
let logs: string[];

function packagedLaunch(targetHome: string): LaunchInfo {
  return {
    binEntry: join(targetHome, "bin", "codeden"),
    binVersion: "0.7.7",
    kind: "npm",
    source: "packaged",
    restartCommand: "codeden",
    home: targetHome,
    warning: null,
  };
}

beforeEach(() => {
  home = mkdtempSync(join(tmpdir(), "afdesk-cli-flags-"));
  errors = [];
  logs = [];
  vi.spyOn(console, "error").mockImplementation((...args) => void errors.push(args.join(" ")));
  vi.spyOn(console, "log").mockImplementation((...args) => void logs.push(args.join(" ")));
});

afterEach(() => {
  vi.restoreAllMocks();
  rmSync(home, { recursive: true, force: true });
});

describe("CLI afdesk feature flag guards", () => {
  it("refuses offline self-update when selfUpdate flag is disabled", async () => {
    const code = await updateCommand(home, {
      rollback: true,
      launch: packagedLaunch(home),
    });
    expect(code).toBe(1);
    expect(errors.join("\n")).toContain("Self-update is disabled.");
    expect(logs).toEqual([]);
  });

  it("refuses offline password and network on commands when remoteAccess flag is disabled", async () => {
    const pwCode = await passwordCommand(home, { generate: true });
    expect(pwCode).toBe(1);
    expect(errors.join("\n")).toContain("Remote access is disabled.");
    expect(existsSync(join(home, "remote-access.json"))).toBe(false);

    errors.length = 0;
    const netCode = await networkCommand(home, "on");
    expect(netCode).toBe(1);
    expect(errors.join("\n")).toContain("Remote access is disabled.");
  });
});
