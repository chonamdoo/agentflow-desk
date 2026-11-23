import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { gitText, withNoAutoMaintenanceEnv } from "../src/git/exec";

const dirs: string[] = [];

afterEach(() => {
  while (dirs.length > 0) {
    const dir = dirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("git auto-maintenance suppression", () => {
  it("appends maintenance.auto=false and gc.auto=0 while preserving existing GIT_CONFIG_COUNT entries", () => {
    const base = {
      GIT_CONFIG_COUNT: "1",
      GIT_CONFIG_KEY_0: "user.name",
      GIT_CONFIG_VALUE_0: "Tester",
    };
    const next = withNoAutoMaintenanceEnv(base);
    expect(next.GIT_CONFIG_COUNT).toBe("3");
    expect(next.GIT_CONFIG_KEY_0).toBe("user.name");
    expect(next.GIT_CONFIG_VALUE_0).toBe("Tester");
    expect(next.GIT_CONFIG_KEY_1).toBe("maintenance.auto");
    expect(next.GIT_CONFIG_VALUE_1).toBe("false");
    expect(next.GIT_CONFIG_KEY_2).toBe("gc.auto");
    expect(next.GIT_CONFIG_VALUE_2).toBe("0");

    const idempotent = withNoAutoMaintenanceEnv(next);
    expect(idempotent).toBe(next);

    const overridden = withNoAutoMaintenanceEnv({
      GIT_CONFIG_COUNT: "1",
      GIT_CONFIG_KEY_0: "maintenance.auto",
      GIT_CONFIG_VALUE_0: "true",
    });
    expect(overridden.GIT_CONFIG_COUNT).toBe("3");
    expect(overridden.GIT_CONFIG_KEY_1).toBe("maintenance.auto");
    expect(overridden.GIT_CONFIG_VALUE_1).toBe("false");
  });

  it("injects maintenance.auto=false and gc.auto=0 into real git processes spawned by runner", async () => {
    const repo = mkdtempSync(join(tmpdir(), "runner-git-maint-"));
    dirs.push(repo);
    execFileSync("git", ["init", "-q"], { cwd: repo });

    const maint = await gitText(repo, ["config", "--get", "maintenance.auto"]);
    const gc = await gitText(repo, ["config", "--get", "gc.auto"]);
    expect(maint).toBe("false");
    expect(gc).toBe("0");
  });
});
