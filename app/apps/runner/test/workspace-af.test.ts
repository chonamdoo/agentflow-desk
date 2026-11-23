import { existsSync } from "node:fs";
import { join } from "node:path";
import type { RunnerEvent } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { ProcessSupervisor } from "../src/process/supervisor";
import { prepareWorkspace } from "../src/workspace/worktree";
import { makeRepo, removeDir, tempDir } from "./helpers";

const dirs: string[] = [];
afterEach(() => {
  for (const dir of dirs.splice(0).reverse()) removeDir(dir);
});

const config = {
  setup: ["node -e \"require('fs').writeFileSync('setup.done', 'ok')\""],
  defaultProvider: "fake",
};

function setup(isAfSession: (id: string) => boolean) {
  const repo = makeRepo({ ".codeden/project.json": JSON.stringify(config) });
  const home = tempDir("codeden-home-");
  dirs.push(repo, home);
  const events: RunnerEvent[] = [];
  const ctx = {
    home,
    supervisor: new ProcessSupervisor(),
    emit: (e: RunnerEvent) => events.push(e),
    isAfSession,
  };
  return { repo, events, ctx };
}

const prepare = (sessionId: string, repoPath: string) => ({
  name: "workspace.prepare" as const,
  sessionId,
  repoPath,
  strategy: "worktree" as const,
  setupCommands: ["node -e \"require('fs').writeFileSync('extra.done', 'ok')\""],
});

describe("workspace prepare scripts for af sessions", () => {
  it("runs no project setup and no setup commands for an af session", async () => {
    const { repo, events, ctx } = setup((id) => id === "s-af");

    const result = await prepareWorkspace(prepare("s-af", repo), ctx);

    expect(result.setup).toEqual([]);
    expect(existsSync(join(result.cwd, "setup.done"))).toBe(false);
    expect(existsSync(join(result.cwd, "extra.done"))).toBe(false);
    expect(events.filter((e) => e.kind === "workspace.setup")).toEqual([]);
  });

  it("disable proof: a regular session still runs the project setup and its own commands", async () => {
    const { repo, ctx } = setup(() => false);

    const result = await prepareWorkspace(prepare("s-regular", repo), ctx);

    expect(existsSync(join(result.cwd, "setup.done"))).toBe(true);
    expect(existsSync(join(result.cwd, "extra.done"))).toBe(true);
    expect(result.setup).toHaveLength(2);
  });
});
