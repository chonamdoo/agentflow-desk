import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { ProviderInfo, RunnerCommand, SessionOptions } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { startAfPmCard } from "../../src/af/pm-af";
import type { ProjectionDb } from "../../src/af/projection-db";
import type { AfCall } from "../../src/af/routes-table";
import { ServiceError } from "../../src/services/errors";
import type { RunnerPort } from "../../src/services/runner-port";
import { applyPendingConfig } from "../../src/services/sessions/reconfigure";
import { waitUntil } from "../support/harness";
import { type AfPmHarness, makeRunRow, startAfPmHarness } from "./pm-test-harness";

function hasTopLevelFlag(argv: readonly string[], flag: string): boolean {
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === "--exec-arg") {
      i += 1;
      continue;
    }
    if (argv[i] === flag || argv[i]?.startsWith(`${flag}=`)) return true;
  }
  return false;
}

describe("0-C PM model/effort guard and 1-B propose_code locked read-only sessions", () => {
  const harnesses: AfPmHarness[] = [];

  afterEach(async () => {
    while (harnesses.length > 0) {
      await harnesses.pop()?.close();
    }
  });

  async function setupHarness(): Promise<AfPmHarness> {
    const h = await startAfPmHarness();
    harnesses.push(h);
    return h;
  }

  async function wakePmAsUser(h: AfPmHarness): Promise<string> {
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(() => h.server.services.sessionRepo.get(pm.id).status !== "starting");
    await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "user_message",
      provenance: "user",
      input: { text: "Please act on this request", attachments: [] },
    });
    await waitUntil(() => h.server.services.orchestration.canPmStartCard(pm.id).ok);
    return pm.id;
  }

  it("0-C: rejects direct model or effort in startAfPmCard and PM start_session on af projects with 400 and 0 af calls", async () => {
    const h = await setupHarness();
    const pmId = await wakePmAsUser(h);
    const project = h.server.services.projects.get(h.projectId);
    const afCalls: AfCall[] = [];

    const directOpts = {
      projectionDb: h.server.services.projectionDb as ProjectionDb,
      afInvoker: async (call: AfCall) => {
        afCalls.push(call);
        return { code: 0, stdout: "host-1\n", stderr: "", timedOut: false };
      },
      homeDir: h.server.services.paths.home,
      canPmStartCard: () => ({
        ok: true,
        provenance: "user" as const,
        userTurnId: "u-direct",
        turnNo: 1,
      }),
      afProject: { id: h.afProjectId, path: h.repo, kit: null },
      project,
      sessionId: pmId,
    };

    for (const override of [
      { model: "claude-sonnet-4-6" },
      { effort: "high" },
      { model: "claude-opus-4-6", effort: "xhigh" },
    ]) {
      let caught: unknown;
      try {
        await startAfPmCard({
          ...directOpts,
          input: {
            prompt: "Implement feature",
            purpose: "Implement feature",
            card: "c-override",
            composition: "default",
            provider: "claude",
            ...override,
          },
        });
      } catch (error) {
        caught = error;
      }
      expect(caught).toBeInstanceOf(ServiceError);
      expect(caught).toMatchObject({ status: 400, code: "af_preset_required" });
      expect((caught as ServiceError).message).toContain("presets.json");
    }
    expect(afCalls).toHaveLength(0);

    h.calls.length = 0;
    const modelRes = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Implement with model",
        purpose: "Direct model test",
        card: "c-pm-model",
        composition: "default",
        provider: "claude",
        model: "claude-sonnet-4-6",
      },
      pmId,
    );
    expect(modelRes.isError).toBe(true);
    expect(modelRes.text).toContain("presets.json");

    const effortRes = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Implement with effort",
        purpose: "Direct effort test",
        card: "c-pm-effort",
        composition: "default",
        provider: "claude",
        effort: "high",
      },
      pmId,
    );
    expect(effortRes.isError).toBe(true);
    expect(effortRes.text).toContain("presets.json");
    expect(h.calls.filter((c) => c.argv[0] === "start")).toHaveLength(0);
  });

  it("0-C: af start argv from PM start_session contains no top-level --model flag (bare or preset)", async () => {
    const h = await setupHarness();
    const pmId = await wakePmAsUser(h);
    writeFileSync(
      join(h.server.services.paths.home, "presets.json"),
      JSON.stringify({
        "claude-deep": {
          provider: "claude",
          model: "claude-opus-4-6",
          effort: "high",
        },
      }),
    );

    const startArgvs: string[][] = [];
    h.setResponder((call) => {
      if (call.argv[0] !== "start") {
        return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
      }
      startArgvs.push([...call.argv]);
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "req-1";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "card:c-1";
      call.onLine?.(JSON.stringify({ requested: reqId, origin, card: "c-ok" }));
      return {
        code: 0,
        stdout: `${JSON.stringify({ requested: reqId, origin, card: "c-ok" })}\n`,
        stderr: "",
        timedOut: false,
      };
    });

    const bareRes = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Bare provider start",
        purpose: "Bare start",
        card: "c-bare",
        composition: "default",
        provider: "claude",
      },
      pmId,
    );
    expect(bareRes.isError).toBe(false);

    const presetRes = await h.callTool(
      "pm",
      "start_session",
      {
        prompt: "Preset provider start",
        purpose: "Preset start",
        card: "c-preset",
        composition: "default",
        provider: "claude-deep",
      },
      pmId,
    );
    expect(presetRes.isError).toBe(false);

    expect(startArgvs).toHaveLength(2);
    expect(startArgvs[0]).not.toContain("--model");
    expect(hasTopLevelFlag(startArgvs[0] ?? [], "--model")).toBe(false);
    expect(hasTopLevelFlag(startArgvs[1] ?? [], "--model")).toBe(false);
    expect(startArgvs[1]).toContain("--exec-arg");
    expect(startArgvs[1]).toContain("claude-opus-4-6");
    expect(startArgvs[1]).toContain("high");
  });

  it("1-B: propose_code returns needs_human on ledger turns with 0 af calls and 0 sessions created", async () => {
    const h = await setupHarness();
    const pm = await h.server.services.orchestration.roles.ensure("pm", h.projectId);
    await waitUntil(() => h.server.services.sessionRepo.get(pm.id).status !== "starting");
    const sessionsBefore = h.server.services.sessionRepo.list({ projectId: h.projectId }).length;
    h.calls.length = 0;

    await h.server.services.orchestration.wakeRole("pm", h.projectId, {
      kind: "notice_wake",
      provenance: "ledger",
      input: { text: "Card moved to DONE", attachments: [] },
      whenBusy: "queue",
      from: "codeden",
    });

    const res = await h.callTool(
      "pm",
      "propose_code",
      {
        prompt: "Draft a refactor plan",
        purpose: "Draft refactor proposal",
      },
      pm.id,
    );

    expect(res.isError).toBe(false);
    const body = JSON.parse(res.text) as { status: string; provenance?: string };
    expect(body.status).toBe("needs_human");
    expect(h.calls).toHaveLength(0);
    expect(h.server.services.sessionRepo.list({ projectId: h.projectId })).toHaveLength(
      sessionsBefore,
    );
  });

  it("1-B: propose_code on user turn creates permanently read-only session_unscoped session, denies edits, blocks autonomy escalation, and makes 0 af calls", async () => {
    const h = await setupHarness();
    const pmId = await wakePmAsUser(h);
    const readmeBefore = readFileSync(join(h.repo, "README.md"), "utf8");
    h.calls.length = 0;

    const capturedFakeStarts: Array<{ options: SessionOptions; checkpoints?: boolean }> = [];
    const fakeRunner = h.server.services.runner as unknown as {
      request: (cmd: RunnerCommand, timeoutMs?: number) => Promise<unknown>;
    };
    const origFakeRequest = fakeRunner.request.bind(fakeRunner);
    fakeRunner.request = async (cmd: RunnerCommand, timeoutMs?: number) => {
      if (cmd.name === "session.start" && cmd.providerId === "fake") {
        capturedFakeStarts.push({ options: cmd.options, checkpoints: cmd.checkpoints });
      }
      return origFakeRequest(cmd, timeoutMs);
    };

    let body: {
      status: string;
      sessionId: string;
      readOnly: boolean;
      scope: string;
    };
    try {
      const res = await h.callTool(
        "pm",
        "propose_code",
        {
          prompt: "Inspect README.md and propose a clean patch without editing files",
          purpose: "Propose README improvement",
          title: "README proposal",
          provider: "fake",
        },
        pmId,
      );

      expect(res.isError).toBe(false);
      body = JSON.parse(res.text) as typeof body;
      expect(body.status).toBe("started");
      expect(body.readOnly).toBe(true);
      expect(body.scope).toBe("session_unscoped");
      expect(h.calls).toHaveLength(0);

      const pendingLaunch = h.server.services.sessions.launching.get(body.sessionId);
      if (pendingLaunch) await pendingLaunch;
      await waitUntil(() => {
        const status = h.server.services.sessionRepo.get(body.sessionId).status;
        return status === "idle" || status === "completed";
      });
    } finally {
      fakeRunner.request = origFakeRequest;
    }

    const stored = h.server.services.sessionRepo.find(body.sessionId);
    expect(stored).toBeDefined();
    expect(stored?.session.role).toBe("agent");
    expect(stored?.session.autonomy).toBe("read_only");
    expect(stored?.session.cwd).toBe(h.repo);
    expect(stored?.session.worktreePath).toBeNull();
    expect(stored?.session.af_run).toBeUndefined();
    expect(stored?.session.afScope).toBeUndefined();
    expect(stored?.startMeta?.workspaceMode).toBe("repo_root");
    expect(stored?.startMeta?.lockedReadOnly).toBe(true);

    expect(capturedFakeStarts).toHaveLength(1);
    expect(capturedFakeStarts[0]?.options.readOnly).toBe(true);
    expect(capturedFakeStarts[0]?.options.autonomy).toBe("read_only");
    expect(capturedFakeStarts[0]?.options.afScope).toBeUndefined();
    expect(capturedFakeStarts[0]?.checkpoints).toBe(false);

    expect(h.server.services.sessionRepo.fileEdits(body.sessionId)).toHaveLength(0);
    expect(readFileSync(join(h.repo, "README.md"), "utf8")).toBe(readmeBefore);

    for (const escalated of ["supervised", "auto", "full"] as const) {
      const patchRes = await h.api("PATCH", `/sessions/${body.sessionId}`, {
        autonomy: escalated,
      });
      expect(patchRes.status).toBe(409);
      expect(patchRes.body).toMatchObject({ error: { code: "read_only_locked" } });

      await expect(
        h.server.services.sessions.update(body.sessionId, { autonomy: escalated }),
      ).rejects.toMatchObject({ status: 409, code: "read_only_locked" });
    }

    const recordedConfigs: Array<Record<string, unknown>> = [];
    const mockRunner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "mock",
      waitForConnection: async () => true,
      providers: () => [],
      mcpProxyUrl: () => null,
      request: async (cmd: RunnerCommand) => {
        recordedConfigs.push(cmd as unknown as Record<string, unknown>);
        return { ok: true } as never;
      },
    };
    h.server.services.sessionRepo.setStartMeta(
      body.sessionId,
      (m) =>
        ({
          ...(m ?? {
            workspaceMode: "repo_root",
            workspaceFallback: null,
            forced: null,
            queuedBehind: [],
          }),
          lockedReadOnly: true,
          pendingConfig: { autonomy: "full" },
        }) as never,
    );
    await applyPendingConfig(
      h.server.services.sessionRepo,
      mockRunner,
      h.server.services.sessionRepo.get(body.sessionId),
    );
    expect(recordedConfigs).toHaveLength(1);
    expect(recordedConfigs[0]).toMatchObject({
      name: "session.configure",
      sessionId: body.sessionId,
      autonomy: "read_only",
    });
    expect(h.server.services.sessionRepo.get(body.sessionId).autonomy).toBe("read_only");
    expect(h.calls).toHaveLength(0);
  });

  it("1-B: propose_code accepts unscoped provider agy with locked readOnly options and 0 af calls", async () => {
    const h = await setupHarness();
    const pmId = await wakePmAsUser(h);
    h.calls.length = 0;

    const agyInfo: ProviderInfo = {
      id: "agy",
      displayName: "AGY",
      models: [{ id: "gemini-3.8-flash-high", label: "Flash High", efforts: [], isDefault: true }],
      capabilities: {
        resume: true,
        steer: false,
        interrupt: true,
        approvals: true,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: false,
        mcp: false,
        skills: false,
        liveAutonomy: false,
        readOnly: true,
      },
    };
    const capturedStarts: Array<{
      providerId: string;
      options: SessionOptions;
      checkpoints?: boolean;
    }> = [];
    const runner = h.server.services.runner as unknown as {
      providers: () => ProviderInfo[];
      request: (cmd: RunnerCommand, timeoutMs?: number) => Promise<unknown>;
    };
    const origProviders = runner.providers.bind(runner);
    const origRequest = runner.request.bind(runner);
    runner.providers = () => [...origProviders(), agyInfo];
    runner.request = async (cmd: RunnerCommand, timeoutMs?: number) => {
      if (cmd.name === "session.start" && cmd.providerId === "agy") {
        capturedStarts.push({
          providerId: cmd.providerId,
          options: cmd.options,
          checkpoints: cmd.checkpoints,
        });
        return { resumeToken: "agy-tok-1" };
      }
      return origRequest(cmd, timeoutMs);
    };

    try {
      const res = await h.callTool(
        "pm",
        "propose_code",
        {
          prompt: "Review module boundaries and propose diff",
          purpose: "AGY read-only proposal",
          provider: "agy",
          model: "gemini-3.8-flash-high",
        },
        pmId,
      );
      expect(res.isError).toBe(false);
      const body = JSON.parse(res.text) as { status: string; sessionId: string; readOnly: boolean };
      expect(body.status).toBe("started");
      expect(body.readOnly).toBe(true);

      const pendingLaunch = h.server.services.sessions.launching.get(body.sessionId);
      if (pendingLaunch) await pendingLaunch;

      expect(capturedStarts).toHaveLength(1);
      expect(capturedStarts[0]?.providerId).toBe("agy");
      expect(capturedStarts[0]?.options.readOnly).toBe(true);
      expect(capturedStarts[0]?.options.autonomy).toBe("read_only");
      expect(capturedStarts[0]?.options.afScope).toBeUndefined();
      expect(capturedStarts[0]?.checkpoints).toBe(false);
      expect(h.calls).toHaveLength(0);
    } finally {
      runner.providers = origProviders;
      runner.request = origRequest;
    }
  });

  it("1-B: propose_code rejects projects inside a registered af worktree with af_worktree_forbidden", async () => {
    const h = await setupHarness();
    const pmId = await wakePmAsUser(h);

    const wtDir = join(h.home, "af-worktrees", "int-run-1");
    const nestedDir = join(wtDir, "sub");
    mkdirSync(nestedDir, { recursive: true });
    const { project: nestedProject } = await h.server.services.projects.create({
      source: { type: "local", path: nestedDir },
      name: "Nested AF Worktree",
    });

    await h.setBoard({
      ...h.board,
      projects: [
        {
          id: h.afProjectId,
          path: h.repo,
          board: {
            runs: [
              makeRunRow({
                run: "run-wt-1",
                origin: "card:c-wt-1",
                card_state: "WORKING",
                desired: "live",
                worktree: wtDir,
              }),
            ],
            cards: [],
            requests: [],
            prs: [],
            roles: [],
          },
        },
      ],
    });

    h.calls.length = 0;
    const sessionsBefore = h.server.services.sessionRepo.list({
      projectId: nestedProject.id,
    }).length;
    const res = await h.callTool(
      "pm",
      "propose_code",
      {
        prompt: "Should be rejected inside af worktree",
        purpose: "Worktree guard test",
        provider: "fake",
      },
      pmId,
      nestedProject.id,
    );

    expect(res.isError).toBe(true);
    expect(res.text).toContain("af run worktree");
    expect(h.calls).toHaveLength(0);
    expect(h.server.services.sessionRepo.list({ projectId: nestedProject.id })).toHaveLength(
      sessionsBefore,
    );
  });

  it("1-A + 1-B: propose_code resolves omitted provider via providers.proposer, project override, and fallbacks.code_propose", async () => {
    const h = await setupHarness();
    const pmId = await wakePmAsUser(h);
    h.calls.length = 0;

    const agyInfo: ProviderInfo = {
      id: "agy",
      displayName: "AGY",
      models: [{ id: "gemini-3.8-flash-high", label: "Flash High", efforts: [], isDefault: true }],
      capabilities: {
        resume: true,
        steer: false,
        interrupt: true,
        approvals: true,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: false,
        mcp: true,
        skills: false,
        liveAutonomy: false,
        readOnly: true,
      },
    };
    const codexInfo: ProviderInfo = {
      id: "codex",
      displayName: "Codex",
      models: [{ id: "gpt-5.4", label: "GPT-5.4", efforts: ["high"], isDefault: true }],
      capabilities: {
        resume: true,
        steer: false,
        interrupt: true,
        approvals: true,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: true,
        mcp: true,
        skills: false,
        liveAutonomy: false,
        readOnly: true,
      },
    };
    const noReadOnlyInfo: ProviderInfo = {
      id: "opencode",
      displayName: "OpenCode",
      models: [{ id: "oc-1", label: "OC-1", efforts: [], isDefault: true }],
      capabilities: {
        resume: true,
        steer: false,
        interrupt: true,
        approvals: true,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: false,
        mcp: true,
        skills: false,
        liveAutonomy: false,
        readOnly: false,
      },
    };

    const capturedStarts: Array<{
      providerId: string;
      model?: string;
      effort?: string;
      readOnly?: boolean;
    }> = [];
    const runner = h.server.services.runner as unknown as {
      providers: () => ProviderInfo[];
      request: (cmd: RunnerCommand, timeoutMs?: number) => Promise<unknown>;
    };
    const origProviders = runner.providers.bind(runner);
    const origRequest = runner.request.bind(runner);
    runner.providers = () => [...origProviders(), agyInfo, codexInfo, noReadOnlyInfo];
    runner.request = async (cmd: RunnerCommand, timeoutMs?: number) => {
      if (
        cmd.name === "session.start" &&
        (cmd.providerId === "agy" || cmd.providerId === "codex")
      ) {
        capturedStarts.push({
          providerId: cmd.providerId,
          model: cmd.options.model,
          effort: cmd.options.effort,
          readOnly: cmd.options.readOnly,
        });
        return { resumeToken: `${cmd.providerId}-tok` };
      }
      return origRequest(cmd, timeoutMs);
    };

    try {
      h.server.services.settings.update({
        providers: {
          proposer: {
            provider: "agy",
            model: "gemini-3.8-flash-high",
            effort: "high",
          },
        },
      });
      const globalRes = await h.callTool(
        "pm",
        "propose_code",
        {
          prompt: "Propose routing refactor",
          purpose: "Global proposer route test",
        },
        pmId,
      );
      expect(globalRes.isError).toBe(false);
      const globalBody = JSON.parse(globalRes.text) as { sessionId: string };
      await h.server.services.sessions.launching.get(globalBody.sessionId);

      expect(capturedStarts[0]).toEqual({
        providerId: "agy",
        model: "gemini-3.8-flash-high",
        effort: undefined,
        readOnly: true,
      });

      h.server.services.settings.update({
        providers: {
          projects: {
            [h.projectId]: {
              code_propose: {
                provider: "codex",
                model: "gpt-5.4",
                effort: "high",
              },
            },
          },
        },
      });
      const projRes = await h.callTool(
        "pm",
        "propose_code",
        {
          prompt: "Propose project-level patch",
          purpose: "Project code_propose override test",
        },
        pmId,
      );
      expect(projRes.isError).toBe(false);
      const projBody = JSON.parse(projRes.text) as { sessionId: string };
      await h.server.services.sessions.launching.get(projBody.sessionId);

      expect(capturedStarts[1]).toEqual({
        providerId: "codex",
        model: "gpt-5.4",
        effort: "high",
        readOnly: true,
      });

      h.server.services.settings.update({
        providers: {
          disabled: ["codex"],
          fallbacks: {
            code_propose: [{ provider: "agy", model: "gemini-3.8-flash-high" }],
          },
        },
      });
      const fbRes = await h.callTool(
        "pm",
        "propose_code",
        {
          prompt: "Propose patch via fallback",
          purpose: "Fallback code_propose test",
        },
        pmId,
      );
      expect(fbRes.isError).toBe(false);
      const fbBody = JSON.parse(fbRes.text) as { sessionId: string };
      await h.server.services.sessions.launching.get(fbBody.sessionId);

      expect(capturedStarts[2]).toEqual({
        providerId: "agy",
        model: "gemini-3.8-flash-high",
        effort: undefined,
        readOnly: true,
      });

      const badCapRes = await h.callTool(
        "pm",
        "propose_code",
        {
          prompt: "Reject provider lacking readOnly",
          purpose: "Read-only capability guard",
          provider: "opencode",
        },
        pmId,
      );
      expect(badCapRes.isError).toBe(true);
      expect(badCapRes.text).toContain("capability_unavailable");
      expect(h.calls).toHaveLength(0);
    } finally {
      runner.providers = origProviders;
      runner.request = origRequest;
    }
  });

  it("ADR-0007: startAfPmCard preserves composition_invalid, kit_too_old, and kit_upgrade_blocked refusal diagnostics", async () => {
    const project = {
      id: "proj-pm-custom",
      name: "PM Custom",
      path: "/tmp/pm-custom",
      defaultProvider: "claude",
      autonomy: "ask",
      archivedAt: null,
      createdAt: "2026-01-01T00:00:00.000Z",
      updatedAt: "2026-01-01T00:00:00.000Z",
    } as unknown as Parameters<typeof startAfPmCard>[0]["project"];
    const afProject = { id: "proj-pm-custom", path: "/tmp/pm-custom", kit: null };
    const projectionDb = {
      isInitialized: () => false,
    } as unknown as Parameters<typeof startAfPmCard>[0]["projectionDb"];

    const findings = [{ code: "V14", path: "nodes.review", message: "rounds_max exceeded" }];
    for (const tc of [
      {
        code: 2,
        stdout: JSON.stringify({ refused: "composition_invalid", errors: findings }),
        stderr: "af: composition_invalid: rounds_max exceeded\n",
        expectedReason: "composition_invalid",
        expectedDiagnostic: {
          code: "composition_invalid",
          exitCode: 2,
          message: "Fix the custom v2 YAML composition validation errors and retry `af start`.",
          errors: findings,
        },
      },
      {
        code: 78,
        stdout: "",
        stderr: "af: kit_too_old: requires afdesk/5\n",
        expectedReason: "kit_too_old",
        expectedDiagnostic: {
          code: "kit_too_old",
          exitCode: 78,
          message: "Run `af install` for this repository after unfinished runs settle.",
        },
      },
      {
        code: 78,
        stdout: "",
        stderr: "af: kit_upgrade_blocked: unfinished run exists\n",
        expectedReason: "kit_upgrade_blocked",
        expectedDiagnostic: {
          code: "kit_upgrade_blocked",
          exitCode: 78,
          message:
            "Finish or abort unfinished runs in this repository, then run `af project add` or `af install`.",
        },
      },
    ]) {
      const res = await startAfPmCard({
        projectionDb,
        afInvoker: async () => ({
          code: tc.code,
          stdout: tc.stdout,
          stderr: tc.stderr,
          timedOut: false,
        }),
        afHostId: async () => "host-pm-1",
        homeDir: "/tmp/pm-home",
        canPmStartCard: () => ({
          ok: true,
          provenance: "user" as const,
          userTurnId: "u-pm-custom",
          turnNo: 1,
        }),
        afProject,
        project,
        sessionId: "sess-pm-1",
        input: {
          prompt: "Run custom workflow",
          purpose: "Custom workflow",
          composition: ".agent-flow/compositions/custom.yaml",
          provider: "claude",
        },
      });
      expect(res).toMatchObject({
        status: "needs_human",
        reason: tc.expectedReason,
        code: tc.code,
        diagnostic: tc.expectedDiagnostic,
      });
    }
  });
});
