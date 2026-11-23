import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import type { AfCall } from "../../src/af/routes-table";
import { afRoutes } from "../../src/routes/af";

const dirs: string[] = [];

function tempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

afterEach(() => {
  while (dirs.length > 0) {
    const dir = dirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M2 C17 preset model suffix and slug validation", () => {
  it("model-preset-preserves-suffix-and-rejects-ambiguous-provider-slug", async () => {
    const home = tempDir("af-suffix-home-");
    const repo = tempDir("af-suffix-repo-");
    writeFileSync(
      join(home, "presets.json"),
      JSON.stringify({
        "claude-1m": {
          provider: "claude",
          model: "claude-fix[1M]",
          effort: "high",
        },
        "cross-mismatched": {
          provider: "claude",
          model: "codex/o3",
        },
      }),
    );

    const calls: AfCall[] = [];
    const routesApp = new Hono().route(
      "/",
      afRoutes({
        af: async (call) => {
          calls.push(call);
          const reqIdx = call.argv.indexOf("--request-id");
          const origIdx = call.argv.indexOf("--origin");
          call.onLine?.(
            JSON.stringify({
              requested: call.argv[reqIdx + 1],
              origin: call.argv[origIdx + 1],
              run: "run-1m",
            }),
          );
          return { code: 0, stdout: "", stderr: "", timedOut: false };
        },
        projection: { getProjects: () => [{ id: "proj-1", path: repo }], getRun: () => null },
        hostId: "host-1",
        homeDir: home,
        testMode: true,
      }),
    );

    const validRes = await routesApp.request("/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        title: "1M suffix",
        provider: "claude-1m",
        composition: "core-stage1",
        task: "handle large file",
      }),
    });
    expect(validRes.status).toBe(200);
    expect(calls[0]?.argv).toContain("claude-fix[1M]");
    expect(calls[0]?.argv).toContain("--exec-arg");

    calls.length = 0;
    for (const badProvider of [
      "claude/o3",
      "codex/claude-sonnet-4-6",
      "unknown-preset",
      "cross-mismatched",
      "gemini",
    ]) {
      const badRes = await routesApp.request("/af/start", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          project: "proj-1",
          title: "Bad provider",
          provider: badProvider,
          composition: "core-stage1",
          task: "fail cleanly",
        }),
      });
      expect(badRes.status).toBe(400);
    }
    expect(calls).toHaveLength(0);
  });
});
