import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import type { IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Readable } from "node:stream";
import type { BotRealtimeEvent as BotRealtimeEventType } from "@codeden/contracts";
import { BotRealtimeEvent, Settings } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { ProjectionDb } from "../../src/af/projection-db";
import {
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../src/af/tools";
import { BotStore } from "../../src/bots/core/bot-store";
import {
  withBotTestFaults,
  withBotTestFaultsAsync,
} from "../../src/bots/core/vitest-fault-harness";
import { BotMemoryStore } from "../../src/bots/memory/memory-notes";
import { MemoryArtifactVault } from "../../src/bots/receipts/receipt-validators";
import {
  consumeAndExecutePendingAction,
  evaluateAndGateBotToolCall,
} from "../../src/bots/runtime/action-policy-gate";
import { executeBotChatTurn } from "../../src/bots/runtime/bot-chat-runtime";
import {
  type BotModelExecutionRequest,
  type BotModelExecutor,
  resolveBotAllowedMcpTools,
} from "../../src/bots/runtime/bot-live-run";
import { createHttpTextBotModelExecutor } from "../../src/bots/runtime/http-text-executor";
import {
  executeInspectProjectStatus,
  executeListRegisteredProjects,
  executeReadProjectFile,
  type ProjectCatalogPort,
} from "../../src/bots/runtime/project-discovery";
import { autoPinBuiltinPackSkills } from "../../src/bots/scenarios/builtin-skill-autopin";
import { getBuiltinTemplate } from "../../src/bots/scenarios/builtin-template-catalog";
import { openDatabase } from "../../src/db/client";
import { EventStore } from "../../src/events/store";
import { createBotRealtimeBroadcaster } from "../../src/realtime/bot-events";
import { createBotsRoutes } from "../../src/routes/bots";
import { createProjectCatalogPort } from "../../src/services/projects/project-catalog-adapter";
import { MemorySecretStore } from "../../src/services/secrets";
import { type Harness, startHarness } from "../support/harness";

const tempDirs: string[] = [];
const harnesses: Harness[] = [];

afterEach(async () => {
  while (harnesses.length > 0) {
    await harnesses.pop()?.close();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

describe("ADR-0005 P0 Runtime (DC1-DC5)", () => {
  it("DC1: multi-turn persistent bot chat streams deltas, passes ordered history + p4_bot_memory_notes, deduplicates clientMessageId, and creates 0 bot_runs/deliverables", async () => {
    const opened = openDatabase(":memory:");
    try {
      const botStore = new BotStore(opened.client);
      const bot = botStore.createBot({
        botId: "bot-chat-p0",
        slug: "chat-p0",
        displayName: "Chat P0 Bot",
        kind: "specialist",
        role: "assistant",
        soulSha256: sha256Hex("soul-chat-p0"),
        autonomyLevel: 0,
        execTier: 1,
      }).bot;

      const memoryStore = new BotMemoryStore({ db: opened.client });
      memoryStore.upsertOwnerNote({
        botId: bot.botId,
        noteId: "note-pref-1",
        title: "Preferred Style",
        body: "Always answer in concise Korean bullet points.",
        pinned: true,
      });

      const events: BotRealtimeEventType[] = [];
      const broadcaster = createBotRealtimeBroadcaster({
        hub: {
          broadcastBotEvent: (e) => {
            events.push(BotRealtimeEvent.parse(e));
          },
        },
        store: new EventStore(opened.db),
      });

      const seenRequests: BotModelExecutionRequest[] = [];
      const executor: BotModelExecutor = {
        execute: async (req) => {
          seenRequests.push(req);
          req.onDelta?.("첫 번째 ");
          req.onDelta?.("응답입니다.");
          return seenRequests.length === 1 ? "첫 번째 응답입니다." : "두 번째 이어서 답합니다.";
        },
      };

      const routes = createBotsRoutes({
        db: opened.client,
        broadcaster,
        ownerInputExecutor: executor,
        settings: { get: () => Settings.parse({ appearance: { language: "ko" } }) },
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-1" }),
      });

      const turn1 = await routes.request(`/${bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "안녕하세요, 프로젝트 정리 도와줘",
          clientMessageId: "cmid-1",
        }),
      });
      expect(turn1.status).toBe(201);
      const turn1Json = (await turn1.json()) as {
        conversationId: string;
        duplicate: boolean;
        userMessage: { seq: number; content: string };
        assistantMessage: { seq: number; content: string };
        statusCode: string;
      };
      expect(turn1Json.duplicate).toBe(false);
      expect(turn1Json.statusCode).toBe("completed");
      expect(turn1Json.assistantMessage.content).toBe("첫 번째 응답입니다.");
      expect(seenRequests[0]?.instructionsMd).toContain("Preferred Style");
      expect(seenRequests[0]?.instructionsMd).toContain(
        "Always answer in concise Korean bullet points.",
      );

      const deltaEvents = events.filter((e) => e.type === "bot.chat.delta");
      const doneEvents = events.filter((e) => e.type === "bot.chat.done");
      expect(deltaEvents.length).toBeGreaterThanOrEqual(2);
      expect(deltaEvents.map((e) => e.payload.seq)).toEqual([1, 2]);
      expect(doneEvents).toHaveLength(1);
      expect(events.some((e) => e.type === "bot.deliverable_sealed")).toBe(false);

      const runsCount = opened.client
        .prepare("SELECT COUNT(*) AS cnt FROM bot_runs WHERE bot_id = ?")
        .get(bot.botId) as { cnt: number };
      const delivCount = opened.client
        .prepare("SELECT COUNT(*) AS cnt FROM bot_deliverables WHERE bot_id = ?")
        .get(bot.botId) as { cnt: number };
      expect(runsCount.cnt).toBe(0);
      expect(delivCount.cnt).toBe(0);

      const dupTurn1 = await routes.request(`/${bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "안녕하세요, 프로젝트 정리 도와줘",
          clientMessageId: "cmid-1",
        }),
      });
      expect(dupTurn1.status).toBe(200);
      const dupJson = (await dupTurn1.json()) as { duplicate: boolean };
      expect(dupJson.duplicate).toBe(true);
      expect(seenRequests).toHaveLength(1);

      const turn2 = await routes.request(`/${bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "방금 말한 걸 요약해줘",
          clientMessageId: "cmid-2",
        }),
      });
      expect(turn2.status).toBe(201);
      expect(seenRequests).toHaveLength(2);
      expect(seenRequests[1]?.history).toEqual([
        { role: "user", content: "안녕하세요, 프로젝트 정리 도와줘" },
        { role: "assistant", content: "첫 번째 응답입니다." },
      ]);

      const historyRes = await routes.request(`/${bot.botId}/messages?afterSeq=0`);
      expect(historyRes.status).toBe(200);
      const historyJson = (await historyRes.json()) as {
        messages: Array<{ seq: number; role: string; content: string }>;
      };
      expect(historyJson.messages.map((m) => [m.seq, m.role])).toEqual([
        [1, "user"],
        [2, "assistant"],
        [3, "user"],
        [4, "assistant"],
      ]);
    } finally {
      opened.close();
    }
  });

  it("DC1 HTTP executor: passes ordered multi-turn history in chat completions payload", async () => {
    const capturedPayloads: Array<{ messages: Array<{ role: string; content: string }> }> = [];
    const httpExec = createHttpTextBotModelExecutor({
      secrets: new MemorySecretStore(),
      settings: () => ({ providers: { httpEndpointHosts: [] } }),
      transport: (req) => {
        capturedPayloads.push(
          JSON.parse(String(req.body)) as {
            messages: Array<{ role: string; content: string }>;
          },
        );
        const bodyJson = JSON.stringify({
          model: "local-llama",
          choices: [{ message: { role: "assistant", content: "Remembered turn 1." } }],
        });
        const stream = Readable.from([Buffer.from(bodyJson, "utf8")]) as IncomingMessage;
        stream.statusCode = 200;
        stream.headers = { "content-type": "application/json" };
        return {
          response: Promise.resolve(stream),
          destroy: () => {
            stream.destroy();
          },
        };
      },
    });

    const deltas: string[] = [];
    const reply = await httpExec.execute({
      bot: {
        botId: "b-http",
        slug: "b-http",
        displayName: "HTTP Bot",
        kind: "specialist",
        role: "assistant",
        soulSha256: sha256Hex("http"),
        autonomyLevel: 0,
        execTier: 1,
        bindingId: null,
        policyEpoch: 1,
        state: "active",
        parentBotId: null,
        expiresAt: null,
        createdAt: 1,
        updatedAt: 1,
      },
      binding: {
        harness: "ollama",
        model: "local-llama",
        authMode: "none",
        endpoint: "http://127.0.0.1:11434/v1",
      },
      instructionsMd: "Be concise.",
      history: [
        { role: "user", content: "My name is Min." },
        { role: "assistant", content: "Nice to meet you, Min." },
      ],
      prompt: "What is my name?",
      onDelta: (d) => deltas.push(d),
    });

    expect(reply).toBe("Remembered turn 1.");
    expect(deltas).toEqual(["Remembered turn 1."]);
    expect(capturedPayloads[0]?.messages).toEqual([
      { role: "system", content: "Be concise." },
      { role: "user", content: "My name is Min." },
      { role: "assistant", content: "Nice to meet you, Min." },
      { role: "user", content: "What is my name?" },
    ]);
  });

  it("DC2: non-blocking approval wait, concurrent 1-use CAS execution (1 row / 1 effect), tamper/expiry fail-closed, and negative test when policy guard is disabled", async () => {
    const opened = openDatabase(":memory:");
    try {
      const botStore = new BotStore(opened.client);
      const vault = new MemoryArtifactVault();
      const bot = botStore.createBot({
        botId: "bot-dc2",
        slug: "dc2-bot",
        displayName: "DC2 Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("dc2"),
        autonomyLevel: 0,
        execTier: 1,
      }).bot;

      let sideEffects = 0;
      const actionExecutor = async () => {
        sideEffects += 1;
        return { ok: true, summary: "메시지 전송 완료", externalEffectRef: `msg-${sideEffects}` };
      };

      const chatWithAction = await executeBotChatTurn({
        db: opened.client,
        botId: bot.botId,
        prompt: "팀 채널에 공지 보내줘",
        actorId: "owner-1",
        vault,
        proposedAction: {
          tool: "slack.post_message",
          actionClass: "write_external",
          reversible: false,
          target: { kind: "connector", value: "slack:announcements" },
          args: { text: "배포 완료" },
        },
        actionExecutor,
      });

      expect(chatWithAction.ok).toBe(true);
      if (!chatWithAction.ok || !chatWithAction.pendingApproval) return;
      expect(chatWithAction.statusCode).toBe("awaiting_approval");
      expect(sideEffects).toBe(0);

      const independentQuestion = await executeBotChatTurn({
        db: opened.client,
        botId: bot.botId,
        conversationId: chatWithAction.conversationId,
        prompt: "승인 기다리는 동안 다른 질문 하나만 답해줘",
        actorId: "owner-1",
        vault,
        modelExecutor: { execute: async () => "네, 승인 대기 중에도 바로 답할 수 있습니다." },
      });
      expect(independentQuestion.ok).toBe(true);
      if (independentQuestion.ok) {
        expect(independentQuestion.assistantMessage.content).toBe(
          "네, 승인 대기 중에도 바로 답할 수 있습니다.",
        );
      }

      const tamperedRes = await consumeAndExecutePendingAction({
        db: opened.client,
        approvalId: chatWithAction.pendingApproval.approvalId,
        actorId: "owner-1",
        channel: "desktop",
        expectedPayloadSha256: sha256Hex("tampered-args"),
        actionExecutor,
        vault,
      });
      expect(tamperedRes.ok).toBe(false);
      expect(sideEffects).toBe(0);

      const [firstApprove, secondApprove] = await Promise.all([
        consumeAndExecutePendingAction({
          db: opened.client,
          approvalId: chatWithAction.pendingApproval.approvalId,
          actorId: "owner-1",
          channel: "desktop",
          actionExecutor,
          vault,
        }),
        consumeAndExecutePendingAction({
          db: opened.client,
          approvalId: chatWithAction.pendingApproval.approvalId,
          actorId: "owner-1",
          channel: "desktop",
          actionExecutor,
          vault,
        }),
      ]);
      expect([firstApprove.ok, secondApprove.ok].filter(Boolean)).toHaveLength(1);
      expect(sideEffects).toBe(1);

      let bypassedEffects = 0;
      const negativeUnguarded = await withBotTestFaultsAsync(
        { disableActionPolicyGate: true },
        () =>
          evaluateAndGateBotToolCall({
            db: opened.client,
            bot,
            actorId: "owner-1",
            prompt: "bypass guard negative check",
            proposed: {
              tool: "slack.post_message",
              actionClass: "write_external",
              reversible: false,
              target: { kind: "connector", value: "slack:announcements" },
              args: { text: "unguarded" },
            },
            actionExecutor: async () => {
              bypassedEffects += 1;
              return { ok: true, summary: "sent" };
            },
          }),
      );
      expect(negativeUnguarded.kind).toBe("allowed");
      expect(bypassedEffects).toBe(1);
    } finally {
      opened.close();
    }
  });

  it("DC3: fixes allowedTools:[] lockout, enforces read-only project discovery & containment + separate read permission (with negative test), and gracefully resolves /skill builtin", async () => {
    const opened = openDatabase(":memory:");
    const rootA = makeTempDir("af-proj-a-");
    const rootB = makeTempDir("af-proj-b-");
    const outsideDir = makeTempDir("af-outside-");
    try {
      writeFileSync(join(rootA, "README.md"), "# Project A\nSafe content\n");
      writeFileSync(join(rootA, ".env"), "API_SECRET=top-secret");
      mkdirSync(join(rootA, ".git"), { recursive: true });
      writeFileSync(join(rootA, ".git", "config"), "[core]\n");
      mkdirSync(join(rootA, ".agent-flow"), { recursive: true });
      writeFileSync(join(rootA, ".agent-flow", "ledger.jsonl"), "{}\n");
      mkdirSync(join(rootA, "int-worker-1"), { recursive: true });
      writeFileSync(join(rootA, "int-worker-1", "note.txt"), "worktree");
      writeFileSync(join(outsideDir, "secret.txt"), "outside-secret");
      symlinkSync(join(outsideDir, "secret.txt"), join(rootA, "escape-link.txt"));
      writeFileSync(join(rootB, "README.md"), "# Project B\n");

      const botStore = new BotStore(opened.client);
      const bot = botStore.createBot({
        botId: "bot-dc3",
        slug: "dc3-coder",
        displayName: "Coding Bot",
        kind: "specialist",
        role: "coding_coordinator",
        soulSha256: sha256Hex("dc3"),
        autonomyLevel: 0,
        execTier: 1,
      }).bot;

      const template = getBuiltinTemplate("coding_coordinator");
      expect(template).toBeDefined();
      if (template) {
        autoPinBuiltinPackSkills({
          db: opened.client,
          botId: bot.botId,
          skills: template.pack.skills,
          nowMs: Date.now(),
        });
      }
      opened.client
        .prepare("INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)")
        .run(bot.botId, "github.read_pr", "{}");
      expect(resolveBotAllowedMcpTools(opened.client, bot.botId)).toContain("github.read_pr");

      let registered: Array<{ id: string; name: string; rootPath: string }> = [
        { id: "proj-a", name: "App One", rootPath: rootA },
      ];
      const port: ProjectCatalogPort = {
        isProjectionInitialized: () => true,
        listRegisteredProjects: () => registered.map(({ id, name }) => ({ id, name })),
        getProjectStatus: (projectId) => {
          const hit = registered.find((p) => p.id === projectId);
          return hit
            ? {
                id: hit.id,
                name: hit.name,
                active: true,
                cardCounts: { RUNNING: 1 },
                totalCards: 1,
                activeRuns: 1,
                waitingHuman: 0,
                held: false,
                holdMode: null,
              }
            : null;
        },
        resolveProjectRoot: (projectId) => registered.find((p) => p.id === projectId) ?? null,
      };

      const list1 = executeListRegisteredProjects(port);
      expect(list1.projects).toEqual([{ id: "proj-a", name: "App One" }]);
      expect(JSON.stringify(list1)).not.toContain(rootA);

      registered = [
        { id: "proj-a", name: "App One", rootPath: rootA },
        { id: "proj-b", name: "App Two", rootPath: rootB },
      ];
      const list2 = executeListRegisteredProjects(port);
      expect(list2.projects).toEqual([
        { id: "proj-a", name: "App One" },
        { id: "proj-b", name: "App Two" },
      ]);

      const unpermittedRead = executeReadProjectFile({
        db: opened.client,
        port,
        botId: bot.botId,
        projectId: "proj-a",
        relativePath: "README.md",
      });
      expect(unpermittedRead.ok).toBe(false);
      if (!unpermittedRead.ok) expect(unpermittedRead.code).toBe("project_read_not_permitted");

      const negativeNoPermGuard = withBotTestFaults(
        { disableProjectReadPermissionCheck: true },
        () =>
          executeReadProjectFile({
            db: opened.client,
            port,
            botId: bot.botId,
            projectId: "proj-a",
            relativePath: "README.md",
          }),
      );
      expect(negativeNoPermGuard.ok).toBe(true);

      opened.client
        .prepare("INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)")
        .run(bot.botId, "project.read", JSON.stringify({ projectIds: ["proj-a", "proj-b"] }));

      const okReadA = executeReadProjectFile({
        db: opened.client,
        port,
        botId: bot.botId,
        projectId: "proj-a",
        relativePath: "README.md",
      });
      expect(okReadA.ok).toBe(true);
      if (okReadA.ok && okReadA.tool === "read_project_file") {
        expect(okReadA.content).toContain("# Project A");
        expect(okReadA.tainted).toBe(true);
      }

      for (const badPath of [
        "/etc/passwd",
        "../outside/secret.txt",
        "escape-link.txt",
        ".git/config",
        ".agent-flow/ledger.jsonl",
        "int-worker-1/note.txt",
        ".env",
      ]) {
        const blocked = executeReadProjectFile({
          db: opened.client,
          port,
          botId: bot.botId,
          projectId: "proj-a",
          relativePath: badPath,
        });
        expect(blocked.ok).toBe(false);
      }

      registered = [{ id: "proj-b", name: "App One", rootPath: rootB }];
      const removedStatus = executeInspectProjectStatus(port, "proj-a");
      expect(removedStatus.ok).toBe(false);
      if (!removedStatus.ok) expect(removedStatus.code).toBe("project_not_registered");

      const routes = createBotsRoutes({
        db: opened.client,
        projectCatalog: port,
        ownerInputExecutor: {
          execute: async (req) => `Skill ok: ${req.instructionsMd?.slice(0, 40) ?? ""}`,
        },
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-1" }),
      });
      const builtinSlashRes = await routes.request(`/${bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:pr-review-checklist check this PR" }),
      });
      expect(builtinSlashRes.status).toBe(201);

      const unknownSlashRes = await routes.request(`/${bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:definitely-does-not-exist hi" }),
      });
      expect(unknownSlashRes.status).toBe(404);
    } finally {
      opened.close();
    }
  });

  it("DC4: Home overview/digest sees projectionDb projects (no split-brain) and direct user project routing wakes stopped PM with inline workCard while message_pm keeps noSpawn", async () => {
    const prevLoginShellApplied = isLoginShellPathApplied();
    markLoginShellPathApplied();
    const h = await startHarness();
    harnesses.push(h);
    const repoDir = makeTempDir("af-desk-repo-");
    const projDbDir = makeTempDir("af-proj-db-");
    const pdb = ProjectionDb.forHome(projDbDir);
    try {
      pdb.applySnapshot({
        schema: "af-board/1",
        state_root: "/tmp/af-state",
        global: { hold: null, roles: [] },
        projects: [
          {
            id: "agentflow-desk",
            path: repoDir,
            board: {
              schema: "af-board/1",
              runs: [],
              requests: [],
              cards: [],
            },
          },
        ],
      });

      const catalog = createProjectCatalogPort({
        projects: h.server.services.projects,
        db: h.server.services.db,
        store: h.server.services.store,
        getProjectionDb: () => pdb,
      });
      expect(catalog.listRegisteredProjects().map((p) => p.id)).toContain("agentflow-desk");

      h.server.services.projectionDb.applySnapshot({
        schema: "af-board/1",
        state_root: "/tmp/af-state",
        global: { hold: null, roles: [] },
        projects: [
          {
            id: "agentflow-desk",
            path: repoDir,
            board: {
              schema: "af-board/1",
              runs: [],
              requests: [],
              cards: [],
            },
          },
        ],
      });

      const overview = h.server.services.orchestration.overview();
      expect(overview.projects.some((p) => p.project.id === "agentflow-desk")).toBe(true);

      const orch = await h.server.services.orchestration.roles.ensure("orchestrator", null);
      const digest = h.server.services.orchestration.digestFor(orch);
      expect(digest).toContain("agentflow-desk");

      expect(h.server.services.orchestration.roles.find("pm", "agentflow-desk")).toBeUndefined();

      const msgPmRes = await h.server.services.tools.call(
        "message_pm",
        { projectId: "agentflow-desk", text: "relay without spawning" },
        {
          role: "orchestrator",
          sessionId: orch.id,
          projectId: null,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      );
      expect(msgPmRes.text).toContain("PM이 없다");
      expect(h.server.services.orchestration.roles.find("pm", "agentflow-desk")).toBeUndefined();

      const directRes = await h.api("POST", "/orchestration/home/project-request", {
        projectId: "agentflow-desk",
        input: { text: "홈에서 직접 맡긴 작업입니다", attachments: [] },
      });
      expect(directRes.status).toBe(200);
      const directJson = directRes.body as {
        workCard: { projectId: string; sessionId: string; status: string; title: string };
      };
      expect(directJson.workCard.projectId).toBe("agentflow-desk");
      expect(directJson.workCard.sessionId).toBeTruthy();
      expect(h.server.services.orchestration.roles.find("pm", "agentflow-desk")).toBeDefined();
    } finally {
      pdb.close();
      if (!prevLoginShellApplied) resetLoginShellPathApplied();
    }
  });
});
