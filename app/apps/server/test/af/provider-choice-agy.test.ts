import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AfPresetSummarySchema, AfStateSchema, type Project } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { buildAfState } from "../../src/af/af-state";
import { startAfPmCard } from "../../src/af/pm-af";
import { listPresetSummaries, resolveStartProvider } from "../../src/af/presets";
import type { ProjectionDb } from "../../src/af/projection-db";
import { ProviderSchema } from "../../src/af/routes-schemas";
import type { AfCall } from "../../src/af/routes-table";
import { afRoutes } from "../../src/routes/af";
import { ServiceError } from "../../src/services/errors";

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

describe("af scoped provider alignment (claude | codex only)", () => {
  it("accepts only claude and codex in ProviderSchema, AfPresetSummarySchema, and resolveStartProvider", () => {
    expect(ProviderSchema.parse("claude")).toBe("claude");
    expect(ProviderSchema.parse("codex")).toBe("codex");
    expect(ProviderSchema.safeParse("agy").success).toBe(false);
    expect(ProviderSchema.safeParse("gemini").success).toBe(false);
    expect(ProviderSchema.safeParse("cursor").success).toBe(false);
    expect(ProviderSchema.safeParse("opencode").success).toBe(false);

    expect(AfPresetSummarySchema.safeParse({ name: "c", provider: "claude" }).success).toBe(true);
    expect(AfPresetSummarySchema.safeParse({ name: "x", provider: "codex" }).success).toBe(true);
    expect(AfPresetSummarySchema.safeParse({ name: "a", provider: "agy" }).success).toBe(false);

    expect(resolveStartProvider("claude")).toEqual({ provider: "claude", execArgs: [] });
    expect(resolveStartProvider("codex")).toEqual({ provider: "codex", execArgs: [] });

    for (const unscoped of ["agy", "cursor", "grok", "opencode", "generic-acp"] as const) {
      let caught: unknown;
      try {
        resolveStartProvider(unscoped);
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(ServiceError);
      expect(caught).toMatchObject({ status: 400, code: "unsupported" });
    }
  });

  it("rejects presets.json entries whose provider is agy and never exposes them in listPresetSummaries", () => {
    const home = tempDir("af-agy-preset-");
    writeFileSync(
      join(home, "presets.json"),
      JSON.stringify({
        "agy-fast": {
          provider: "agy",
          model: "gemini-3.8-flash-high",
        },
      }),
    );

    expect(() => resolveStartProvider("agy-fast", home)).toThrow(/Malformed presets\.json/);
    expect(listPresetSummaries(home)).toEqual([]);

    const state = buildAfState(null, null, undefined, undefined, undefined, undefined, home);
    expect(state.presets ?? []).toEqual([]);
    expect(() => AfStateSchema.parse(state)).not.toThrow();
  });

  it("rejects overriding reserved provider names including agy in presets.json", () => {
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
    expect(() => resolveStartProvider("agy", home)).toThrow(ServiceError);
  });

  it("rejects POST /af/start for bare agy, unscoped providers, and agy presets with 0 af invocations", async () => {
    const homeAgy = tempDir("af-agy-route-home-");
    const homeValid = tempDir("af-valid-route-home-");
    const repo = tempDir("af-agy-route-repo-");
    writeFileSync(
      join(homeAgy, "presets.json"),
      JSON.stringify({
        "agy-fast": {
          provider: "agy",
          model: "gemini-3.8-flash-high",
        },
      }),
    );
    writeFileSync(
      join(homeValid, "presets.json"),
      JSON.stringify({
        "claude-fast": {
          provider: "claude",
          model: "claude-haiku-4-5",
        },
      }),
    );

    const calls: AfCall[] = [];
    const makeApp = (homeDir: string) =>
      new Hono().route(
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
                run: `run-${calls.length}`,
              }),
            );
            return { code: 0, stdout: "", stderr: "", timedOut: false };
          },
          projection: { getProjects: () => [{ id: "proj-agy", path: repo }], getRun: () => null },
          hostId: "host-1",
          homeDir,
          testMode: true,
        }),
      );

    const agyApp = makeApp(homeAgy);
    for (const provider of ["agy", "agy-fast", "cursor", "opencode", "grok", "generic-acp"]) {
      const res = await agyApp.request("/af/start", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          project: "proj-agy",
          title: `Reject ${provider}`,
          provider,
          composition: "core-stage1",
          task: "must fail closed before invoking af",
        }),
      });
      expect(res.status).toBe(400);
    }
    expect(calls).toHaveLength(0);

    const validApp = makeApp(homeValid);
    const okRes = await validApp.request("/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-agy",
        title: "Valid claude preset",
        provider: "claude-fast",
        composition: "core-stage1",
        task: "run with claude preset",
      }),
    });
    expect(okRes.status).toBe(200);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.argv[calls[0].argv.indexOf("--provider") + 1]).toBe("claude");

    const summaries = listPresetSummaries(homeValid);
    expect(summaries.map((entry) => entry.name)).toEqual(["claude-fast"]);
    const state = buildAfState(null, null, undefined, undefined, undefined, undefined, homeValid);
    expect(() => AfStateSchema.parse(state)).not.toThrow();
  });

  it("rejects startAfPmCard for explicit agy, agy preset, and project defaultProvider agy with 0 af invocations", async () => {
    const home = tempDir("af-pm-agy-home-");
    const repo = tempDir("af-pm-agy-repo-");
    writeFileSync(
      join(home, "presets.json"),
      JSON.stringify({
        "agy-preset": {
          provider: "agy",
          model: "gemini-3.8-flash-high",
        },
      }),
    );

    const calls: AfCall[] = [];
    const fakeProjection = {
      isInitialized: () => true,
      getBoardMeta: () => null,
      getRuns: () => [],
      getCards: () => [],
    } as unknown as ProjectionDb;

    const makeProject = (defaultProvider: Project["defaultProvider"]): Project =>
      ({
        id: "proj-pm-agy",
        kind: "local",
        name: "proj-pm-agy",
        path: repo,
        defaultProvider,
      }) as unknown as Project;

    const baseOpts = {
      projectionDb: fakeProjection,
      afInvoker: async (call: AfCall) => {
        calls.push(call);
        return { code: 0, stdout: "host-1\n", stderr: "", timedOut: false };
      },
      homeDir: home,
      canPmStartCard: () => ({
        ok: true,
        provenance: "user" as const,
        userTurnId: "u-1",
        turnNo: 1,
      }),
      afProject: { id: "proj-pm-agy", path: repo, kit: null },
      sessionId: "pm-sess-1",
    };

    await expect(
      startAfPmCard({
        ...baseOpts,
        project: makeProject("claude"),
        input: {
          prompt: "implement task",
          purpose: "task",
          provider: "agy",
          composition: "core-stage1",
        },
      }),
    ).rejects.toMatchObject({ status: 400, code: "unsupported" });

    await expect(
      startAfPmCard({
        ...baseOpts,
        project: makeProject("claude"),
        input: {
          prompt: "implement task",
          purpose: "task",
          provider: "agy-preset",
          composition: "core-stage1",
        },
      }),
    ).rejects.toMatchObject({ status: 400 });

    await expect(
      startAfPmCard({
        ...baseOpts,
        project: makeProject("agy"),
        input: {
          prompt: "implement task",
          purpose: "task",
          provider: "auto",
          composition: "core-stage1",
        },
      }),
    ).rejects.toMatchObject({ status: 400, code: "unsupported" });

    expect(calls).toHaveLength(0);
  });
});
