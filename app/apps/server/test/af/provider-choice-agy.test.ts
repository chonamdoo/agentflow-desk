import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AfPresetSummarySchema, AfStateSchema } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { buildAfState } from "../../src/af/af-state";
import { listPresetSummaries, resolveStartProvider } from "../../src/af/presets";
import { ProviderSchema } from "../../src/af/routes-schemas";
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

describe("af presets and schemas agy provider support", () => {
  it("accepts agy in ProviderSchema and resolveStartProvider without presets.json", () => {
    expect(ProviderSchema.parse("claude")).toBe("claude");
    expect(ProviderSchema.parse("codex")).toBe("codex");
    expect(ProviderSchema.parse("agy")).toBe("agy");
    expect(ProviderSchema.safeParse("gemini").success).toBe(false);

    expect(resolveStartProvider("agy")).toEqual({ provider: "agy", execArgs: [] });
  });

  it("expands agy presets with model and custom exec_args without codex or claude flags", () => {
    const home = tempDir("af-agy-preset-");
    writeFileSync(
      join(home, "presets.json"),
      JSON.stringify({
        "agy-neon": {
          provider: "agy",
          model: "gemini-4-neon-high",
          effort: "high",
          autonomy: "auto",
          exec_args: ["--extra-flag", "1"],
        },
        "agy-claude": {
          provider: "agy",
          model: "anthropic/claude-opus-5-5-high",
        },
        "agy-bad-openai": {
          provider: "agy",
          model: "openai/gpt-5",
        },
        "agy-bad-bare-o3": {
          provider: "agy",
          model: "o3",
        },
      }),
    );

    const neon = resolveStartProvider("agy-neon", home);
    expect(neon.provider).toBe("agy");
    expect(neon.execArgs).toEqual(["--model", "gemini-4-neon-high", "--extra-flag", "1"]);
    expect(neon.execArgs).not.toContain("--ask-for-approval");
    expect(neon.execArgs).not.toContain("--sandbox");
    expect(neon.execArgs).not.toContain("--permission-mode");
    expect(neon.execArgs).not.toContain("--dangerously-skip-permissions");

    const agyClaude = resolveStartProvider("agy-claude", home);
    expect(agyClaude.provider).toBe("agy");
    expect(agyClaude.execArgs).toEqual(["--model", "anthropic/claude-opus-5-5-high"]);

    expect(() => resolveStartProvider("agy-bad-openai", home)).toThrow(
      /does not belong to provider "agy"/,
    );
    expect(() => resolveStartProvider("agy-bad-bare-o3", home)).toThrow(
      /does not belong to provider "agy"/,
    );
  });

  it("rejects overriding the reserved agy provider name in presets.json", () => {
    const home = tempDir("af-agy-reserved-");
    writeFileSync(
      join(home, "presets.json"),
      JSON.stringify({
        agy: {
          provider: "claude",
          model: "claude-sonnet-4-6",
        },
      }),
    );

    expect(() => resolveStartProvider("other-preset", home)).toThrow(/Malformed presets\.json/);
    expect(resolveStartProvider("agy", home)).toEqual({ provider: "agy", execArgs: [] });
  });

  it("routes POST /af/start for bare agy and agy presets while keeping buildAfState schema-valid", async () => {
    const home = tempDir("af-agy-route-home-");
    const repo = tempDir("af-agy-route-repo-");
    writeFileSync(
      join(home, "presets.json"),
      JSON.stringify({
        "agy-fast": {
          provider: "agy",
          model: "gemini-3.8-flash-high",
        },
        "claude-fast": {
          provider: "claude",
          model: "claude-haiku-4-5",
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
              run: `run-agy-${calls.length}`,
            }),
          );
          return { code: 0, stdout: "", stderr: "", timedOut: false };
        },
        projection: { getProjects: () => [{ id: "proj-agy", path: repo }], getRun: () => null },
        hostId: "host-1",
        homeDir: home,
        testMode: true,
      }),
    );

    const bareRes = await routesApp.request("/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-agy",
        title: "Bare agy",
        provider: "agy",
        composition: "core-stage1",
        task: "run with agy",
      }),
    });
    expect(bareRes.status).toBe(200);
    expect(calls[0]?.argv[calls[0].argv.indexOf("--provider") + 1]).toBe("agy");

    const presetRes = await routesApp.request("/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-agy",
        title: "Preset agy",
        provider: "agy-fast",
        composition: "core-stage1",
        task: "run with agy preset",
      }),
    });
    expect(presetRes.status).toBe(200);
    expect(calls[1]?.argv[calls[1].argv.indexOf("--provider") + 1]).toBe("agy");
    expect(calls[1]?.argv).toContain("--exec-arg");
    expect(calls[1]?.argv).toContain("gemini-3.8-flash-high");

    const summaries = listPresetSummaries(home);
    const agySupportedInContract = AfPresetSummarySchema.shape.provider.safeParse("agy").success;
    expect(summaries.some((entry) => entry.name === "claude-fast")).toBe(true);
    expect(summaries.some((entry) => entry.name === "agy-fast")).toBe(agySupportedInContract);

    const state = buildAfState(null, null, undefined, undefined, undefined, undefined, home);
    expect(() => AfStateSchema.parse(state)).not.toThrow();
  });
});
