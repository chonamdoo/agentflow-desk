import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  BotRealtimeEvent,
  type BotRealtimeEvent as BotRealtimeEventType,
  type HostMode,
  Settings,
} from "@codeden/contracts";
import {
  buildSkillManifestFromBuffers,
  getReviewedRelease,
  type ReviewedRelease,
  validateDeskSkillDocument,
} from "@codeden/skill-bundle";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectionDb } from "../../src/af/projection-db";
import { createApprovalRequestRecord } from "../../src/bots/core/bot-approvals-store";
import { insertBotPendingAction } from "../../src/bots/core/bot-chat-store";
import { BotStore } from "../../src/bots/core/bot-store";
import { createBotPlatformWiring } from "../../src/bots/p45-wiring/adapters";
import { MemoryArtifactVault } from "../../src/bots/receipts/receipt-validators";
import {
  type BotActionExecutor,
  consumeAndExecutePendingAction,
  evaluateAndGateBotToolCall,
} from "../../src/bots/runtime/action-policy-gate";
import { executeBotChatTurn } from "../../src/bots/runtime/bot-chat-runtime";
import { executeCrossBotDispatch } from "../../src/bots/runtime/bot-dispatch";
import type {
  BotModelExecutionRequest,
  BotModelExecutor,
} from "../../src/bots/runtime/bot-live-run";
import { createBotRunRuntime } from "../../src/bots/runtime/bot-run-shared";
import type { ProjectCatalogPort } from "../../src/bots/runtime/project-discovery";
import { SkillStagingService } from "../../src/bots/runtime/skill-staging";
import { SkillCatalogStore } from "../../src/bots/scenarios/skill-catalog-store";
import { openDatabase } from "../../src/db/client";
import { qaAttempts, qaRequests } from "../../src/db/schema-qa";
import { EventStore } from "../../src/events/store";
import { NetworkAccess } from "../../src/network/access";
import { HttpListener } from "../../src/network/listener";
import { RemoteAccessStore } from "../../src/network/store";
import { ensureHome } from "../../src/paths";
import { QaArtifactStore, QaService } from "../../src/qa";
import { createQaSummaryReadPort } from "../../src/qa/service";
import { createBotRealtimeBroadcaster } from "../../src/realtime/bot-events";
import { createApi } from "../../src/routes/api";
import { createBotsRoutes } from "../../src/routes/bots";
import { RunnerHub } from "../../src/runner/hub";
import { createServices } from "../../src/services/container";
import { runnerPort, singleRunner } from "../../src/services/runner-port";
import { MemorySecretStore } from "../../src/services/secrets";
import { SettingsStore } from "../../src/settings-store";

const COMMIT_A = "a".repeat(40);
const COMMIT_V2 = "c".repeat(40);
const SHA_RESULT_1 = "1".repeat(64);
const SHA_SOUL = "3".repeat(64);
const PROJECT_A = "proj-a";
const PROJECT_B = "proj-b";
const AF_RUN_A = "run-a-1";
const FOOTER_KO = "이 결과는 `af` `run.done`이 아니에요";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function sha256Hex(value: string | Buffer): string {
  return createHash("sha256").update(value).digest("hex");
}

afterEach(() => {
  vi.restoreAllMocks();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function makeSyntheticV2Release(): ReviewedRelease {
  const rawText = [
    "---",
    "name: qa-summary",
    "description: QA 요청 결과를 읽기 전용으로 조회해 플랫폼별 상태와 전체 판정을 요약합니다 (v2).",
    "license: MIT",
    "metadata:",
    '  version: "2.0.0"',
    "---",
    "",
    "# QA 요약 v2 (`qa-summary`)",
    "",
    "1. `get_qa_request` 도구만 사용해 읽기 전용 요약을 조회하세요.",
    `2. 응답 끝에는 항상 "${FOOTER_KO}"를 붙이세요.`,
    "",
  ].join("\n");
  const rawBytes = Buffer.from(rawText, "utf8");
  const document = validateDeskSkillDocument(rawBytes, "qa-summary", "2.0.0");
  const built = buildSkillManifestFromBuffers([{ relPath: "SKILL.md", bytes: rawBytes }]);
  return {
    id: "qa-summary",
    tier: "desk",
    version: "2.0.0",
    source: {
      path: "skills/desk/qa-summary/2.0.0",
      baseCommit: COMMIT_V2,
    },
    files: [
      {
        relPath: "SKILL.md",
        sha256: sha256Hex(rawBytes),
        bytes: rawBytes.byteLength,
      },
    ],
    tree: {
      algo: "desk-tree-v1",
      sha256: built.treeSha256,
    },
    body: document.body,
    toolPolicy: ["get_qa_request"],
    license: "MIT",
    provenance: { origin: "agentflow-desk", upstream: null },
    revoked: false,
    skillMdBase64: rawBytes.toString("base64"),
    rawBytes,
    document,
  };
}

function makeProjectCatalog(ids: readonly string[] = [PROJECT_A]): ProjectCatalogPort {
  return {
    isProjectionInitialized: () => true,
    listRegisteredProjects: () => ids.map((id) => ({ id, name: `Project ${id}` })),
    getProjectStatus: (projectId) =>
      ids.includes(projectId)
        ? {
            id: projectId,
            name: `Project ${projectId}`,
            active: true,
            cardCounts: {},
            totalCards: 0,
            activeRuns: 0,
            waitingHuman: 0,
            held: false,
            holdMode: null,
          }
        : null,
    resolveProjectRoot: () => null,
  };
}

function makeQaE2eHarness(opts?: {
  readonly modelExecute?: BotModelExecutor["execute"];
  readonly actionExecutor?: BotActionExecutor;
  readonly getReviewedSkillRelease?: typeof getReviewedRelease;
  readonly botId?: string;
}) {
  const homeDir = makeTempDir("qa-summary-e2e-");
  const artifactRootDir = join(homeDir, "qa-evidence");
  mkdirSync(artifactRootDir, { recursive: true });
  const opened = openDatabase(":memory:");
  const projectionDb = new ProjectionDb(join(homeDir, "projection.db"));
  projectionDb.applySnapshot({
    schema: "af-board/1",
    projects: [
      {
        id: PROJECT_A,
        path: join(homeDir, "repo-a"),
        board: {
          runs: [
            {
              run: AF_RUN_A,
              desired: "live",
              intent_pending: false,
              origin: "card:a-1",
              request_id: "af-req-a",
              attempt: { task: "t1", n: 1 },
              waiting_on: "none",
              scope: { frozen: false, leaves: [] },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
              card_state: "WORKING",
              worktree: join(homeDir, "wt-a"),
            },
          ],
          cards: [
            {
              key: "card:a-1",
              origin: "card:a-1",
              title: "Card A",
              provider: "codex",
              host: "local",
              request_id: "af-req-a",
              run: AF_RUN_A,
              card_state: "WORKING",
            },
          ],
          prs: [{ run: AF_RUN_A, sha: COMMIT_A, url: "https://example.test/pr/1", merged: false }],
        },
      },
      {
        id: PROJECT_B,
        path: join(homeDir, "repo-b"),
        board: { runs: [], cards: [], prs: [] },
      },
    ],
  });

  const artifactStore = new QaArtifactStore({
    db: opened.db,
    artifactRootDir,
    getFreeBytes: () => 10 * 1024 * 1024 * 1024,
  });
  const qaService = new QaService({
    db: opened.db,
    artifactStore,
    getProjectionDb: () => projectionDb,
    dispatchEnabled: false,
  });

  const botStore = new BotStore(opened.client);
  const botId = opts?.botId ?? "bot-qa-e2e";
  const bot = botStore.createBot({
    botId,
    slug: botId,
    displayName: "QA Summary Bot",
    kind: "specialist",
    role: "qa-analyst",
    soulSha256: SHA_SOUL,
    autonomyLevel: 1,
    execTier: 1,
    capabilities: [{ capability: "qa.read", scopeJson: JSON.stringify({ projectId: PROJECT_A }) }],
  }).bot;

  const events: BotRealtimeEventType[] = [];
  const eventStore = new EventStore(opened.db);
  const broadcaster = createBotRealtimeBroadcaster({
    hub: {
      broadcastBotEvent: (e) => {
        events.push(BotRealtimeEvent.parse(e));
      },
    },
    store: eventStore,
  });

  const recordedModelReqs: BotModelExecutionRequest[] = [];
  const modelExecutor: BotModelExecutor = {
    execute: async (req) => {
      recordedModelReqs.push(req);
      if (opts?.modelExecute) {
        return opts.modelExecute(req);
      }
      return '```tool_call\n{"tool":"get_qa_request","args":{"requestId":"req-ios-cancel"}}\n```';
    },
  };

  const actionExecutorCalls: string[] = [];
  const actionExecutor: BotActionExecutor =
    opts?.actionExecutor ??
    (async (call) => {
      actionExecutorCalls.push(call.tool);
      return { ok: true, summary: `executed:${call.tool}` };
    });

  const projectCatalog = makeProjectCatalog([PROJECT_A, PROJECT_B]);
  const qaReadPort = createQaSummaryReadPort(qaService);

  const routes = createBotsRoutes({
    db: opened.client,
    homeDir,
    broadcaster,
    ownerInputExecutor: modelExecutor,
    projectCatalog,
    qaSummaryReadPort: qaReadPort,
    actionExecutor,
    getReviewedSkillRelease: opts?.getReviewedSkillRelease,
    settings: { get: () => Settings.parse({ appearance: { language: "ko" } }) },
    resolveActor: () => ({ kind: "desktop_owner", id: "owner-1" }),
  });

  return {
    homeDir,
    opened,
    db: opened.client,
    qaService,
    qaReadPort,
    botStore,
    bot,
    events,
    broadcaster,
    recordedModelReqs,
    actionExecutorCalls,
    projectCatalog,
    routes,
    close: () => {
      projectionDb.close();
      opened.close();
    },
  };
}

function seedQaRequest(
  h: ReturnType<typeof makeQaE2eHarness>,
  opts: {
    readonly requestId: string;
    readonly projectId?: string;
    readonly iosState?: "reported" | "cancelled";
    readonly iosVerdict?: "PASS" | "FAIL" | null;
  },
): void {
  const now = "2026-11-28T12:00:00.000Z";
  h.opened.db
    .insert(qaRequests)
    .values({
      requestId: opts.requestId,
      projectId: opts.projectId ?? PROJECT_A,
      afRun: AF_RUN_A,
      cardKey: "card:a-1",
      afRequestId: "af-req-a",
      commitSha: COMMIT_A,
      suiteId: "p0-smoke",
      suiteVersion: "v1",
      requiredPlatformsJson: JSON.stringify(["android", "ios"]),
      payloadSha256: "f".repeat(64),
      state: "approved",
      requestedBy: "desktop_owner:owner-1",
      approvedBy: "desktop_owner:owner-1",
      approvedAt: now,
      createdAt: now,
      updatedAt: now,
    })
    .run();

  h.opened.db
    .insert(qaAttempts)
    .values({
      requestId: opts.requestId,
      platform: "android",
      attempt: 1,
      cause: "initial",
      state: "reported",
      verdict: "PASS",
      builtCommitSha: COMMIT_A,
      resultSha256: SHA_RESULT_1,
      createdAt: now,
      updatedAt: now,
    })
    .run();

  h.opened.db
    .insert(qaAttempts)
    .values({
      requestId: opts.requestId,
      platform: "ios",
      attempt: 1,
      cause: "initial",
      state: opts.iosState ?? "cancelled",
      verdict: opts.iosVerdict ?? null,
      builtCommitSha: opts.iosState === "reported" ? COMMIT_A : null,
      resultSha256: opts.iosState === "reported" ? SHA_RESULT_1 : null,
      createdAt: now,
      updatedAt: now,
    })
    .run();
}

async function installReleaseHttp(
  routes: ReturnType<typeof createBotsRoutes>,
  botId: string,
  id: string,
  version: string,
  expectedTreeSha256: string,
) {
  return routes.request(`/${botId}/skills/install-release`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ id, version, expectedTreeSha256 }),
  });
}

describe("QA Summary Stage 3 E2E (B3–B13, X1–X8, X14, R1–R5, E1–E3, W1–W2)", () => {
  it("B3–B8, B11, B13: manages reviewed release install, abort rollback, v2 upgrade/rollback, tampering, missing pin, revoked release, and toolEvent metadata", async () => {
    const v1 = getReviewedRelease("qa-summary", "1.0.0");
    expect(v1).not.toBeNull();
    if (!v1) return;
    const v2 = makeSyntheticV2Release();

    let registryMode: "v1_only" | "v1_and_v2" | "v1_revoked" = "v1_and_v2";
    const lookupRelease: typeof getReviewedRelease = (id, version, opts) => {
      if (id === "qa-summary" && version === "2.0.0" && registryMode === "v1_and_v2") {
        return v2;
      }
      if (id === "qa-summary" && version === "1.0.0") {
        if (registryMode === "v1_revoked") {
          return opts?.includeRevoked ? { ...v1, revoked: true } : null;
        }
        return v1;
      }
      return null;
    };

    const h = makeQaE2eHarness({ getReviewedSkillRelease: lookupRelease });
    try {
      const mutationSpies = [
        vi.spyOn(h.qaService, "createRequest"),
        vi.spyOn(h.qaService, "approveRequest"),
        vi.spyOn(h.qaService, "cancelAttempt"),
        vi.spyOn(h.qaService, "rerunPlatform"),
        vi.spyOn(h.qaService, "drainQueuedDispatch"),
      ];
      seedQaRequest(h, { requestId: "req-ios-cancel", iosState: "cancelled" });
      const initialQaRequestsCount = (
        h.db.prepare("SELECT COUNT(*) AS cnt FROM qa_requests").get() as { cnt: number }
      ).cnt;
      const initialQaAttemptsCount = (
        h.db.prepare("SELECT COUNT(*) AS cnt FROM qa_attempts").get() as { cnt: number }
      ).cnt;

      // B8: unpinned bot returns 404 skill_not_pinned
      const unpinnedRes = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:qa-summary req-ios-cancel" }),
      });
      expect(unpinnedRes.status).toBe(404);
      expect(await unpinnedRes.json()).toMatchObject({ error: { code: "skill_not_pinned" } });

      // Bad expectedTreeSha256 rejected
      const badShaInstall = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "1.0.0",
        "0".repeat(64),
      );
      expect(badShaInstall.status).toBe(409);
      expect(await badShaInstall.json()).toMatchObject({
        error: { code: "skill_tree_sha256_mismatch" },
      });

      // Install v1
      const v1Install = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "1.0.0",
        v1.tree.sha256,
      );
      expect(v1Install.status).toBe(200);
      const v1InstallJson = (await v1Install.json()) as {
        ok: boolean;
        skill: { version: string; treeSha256: string; origin: string };
      };
      expect(v1InstallJson.ok).toBe(true);
      expect(v1InstallJson.skill.version).toBe("1.0.0");
      expect(v1InstallJson.skill.treeSha256).toBe(v1.tree.sha256);
      expect(v1InstallJson.skill.origin).toBe("owner");

      // B3: even with v2 in registry, bot stays on v1 until reinstalled
      const v1Run = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:qa-summary req-ios-cancel" }),
      });
      expect(v1Run.status).toBe(201);
      const v1RunJson = (await v1Run.json()) as {
        toolEvents: Array<{ summary?: string; status: string }>;
        assistantMessage: { content: string };
      };
      expect(v1RunJson.toolEvents[0]?.summary).toContain(`qa-summary@1.0.0`);
      expect(v1RunJson.toolEvents[0]?.summary).toContain(v1.tree.sha256.slice(0, 12));

      // B4: v2 install fails before pin commit -> v1 remains intact on DB and disk
      const pinSpy = vi
        .spyOn(SkillCatalogStore.prototype, "pinSkillMetadata")
        .mockImplementationOnce(() => {
          throw new Error("simulated_db_abort_before_commit");
        });
      const failedV2Install = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "2.0.0",
        v2.tree.sha256,
      );
      expect(failedV2Install.status).toBe(500);
      pinSpy.mockRestore();

      const skillOnDiskAfterAbort = readFileSync(
        join(h.homeDir, "bots", h.bot.botId, "skills", "qa-summary", "SKILL.md"),
      );
      expect(sha256Hex(skillOnDiskAfterAbort)).toBe(v1.files[0]?.sha256);

      const postAbortMsg = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:qa-summary req-ios-cancel" }),
      });
      expect(postAbortMsg.status).toBe(201);
      const postAbortJson = (await postAbortMsg.json()) as {
        toolEvents: Array<{ summary?: string }>;
      };
      expect(postAbortJson.toolEvents[0]?.summary).toContain("qa-summary@1.0.0");

      // B5: complete v2 upgrade, verify v2 tag, then rollback to v1
      const v2Install = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "2.0.0",
        v2.tree.sha256,
      );
      expect(v2Install.status).toBe(200);
      const v2Run = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:qa-summary req-ios-cancel" }),
      });
      expect(v2Run.status).toBe(201);
      const v2RunJson = (await v2Run.json()) as {
        toolEvents: Array<{ summary?: string }>;
      };
      expect(v2RunJson.toolEvents[0]?.summary).toContain("qa-summary@2.0.0");
      expect(v2RunJson.toolEvents[0]?.summary).toContain(v2.tree.sha256.slice(0, 12));

      const rollbackV1 = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "1.0.0",
        v1.tree.sha256,
      );
      expect(rollbackV1.status).toBe(200);
      const afterRollback = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:qa-summary req-ios-cancel" }),
      });
      expect(afterRollback.status).toBe(201);
      const afterRollbackJson = (await afterRollback.json()) as {
        toolEvents: Array<{ summary?: string }>;
      };
      expect(afterRollbackJson.toolEvents[0]?.summary).toContain("qa-summary@1.0.0");

      // B11: revoked release cannot be installed and pinned revoked release fails binding
      registryMode = "v1_revoked";
      const revokedInstall = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "1.0.0",
        v1.tree.sha256,
      );
      expect(revokedInstall.status).toBe(409);
      expect(await revokedInstall.json()).toMatchObject({
        error: { code: "skill_release_revoked" },
      });

      const revokedTurn = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-ios-cancel",
          proposedAction: {
            tool: "get_qa_request",
            actionClass: "read_local",
            reversible: true,
            target: { kind: "repo", value: "req-ios-cancel" },
            args: { requestId: "req-ios-cancel" },
          },
        }),
      });
      expect(revokedTurn.status).toBe(201);
      const revokedTurnJson = (await revokedTurn.json()) as { reasonCode: string };
      expect(revokedTurnJson.reasonCode).toBe("tool_requires_skill_binding");
      registryMode = "v1_and_v2";

      // B6: hand-editing SKILL.md -> 409 skill_pin_mismatch
      const skillPath = join(h.homeDir, "bots", h.bot.botId, "skills", "qa-summary", "SKILL.md");
      const originalBytes = readFileSync(skillPath);
      writeFileSync(skillPath, `${originalBytes.toString("utf8")}\n# tampered\n`, "utf8");
      const tamperedRes = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:qa-summary req-ios-cancel" }),
      });
      expect(tamperedRes.status).toBe(409);
      expect(await tamperedRes.json()).toMatchObject({ error: { code: "skill_pin_mismatch" } });

      // B7: removing skill directory -> 409 skill_instructions_unavailable
      rmSync(join(h.homeDir, "bots", h.bot.botId, "skills", "qa-summary"), {
        recursive: true,
        force: true,
      });
      const missingRes = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "/skill:qa-summary req-ios-cancel" }),
      });
      expect(missingRes.status).toBe(409);
      expect(await missingRes.json()).toMatchObject({
        error: { code: "skill_instructions_unavailable" },
      });

      // W2: zero QA mutations throughout
      for (const spy of mutationSpies) {
        expect(spy).not.toHaveBeenCalled();
      }
      const finalQaRequestsCount = (
        h.db.prepare("SELECT COUNT(*) AS cnt FROM qa_requests").get() as { cnt: number }
      ).cnt;
      const finalQaAttemptsCount = (
        h.db.prepare("SELECT COUNT(*) AS cnt FROM qa_attempts").get() as { cnt: number }
      ).cnt;
      expect(finalQaRequestsCount).toBe(initialQaRequestsCount);
      expect(finalQaAttemptsCount).toBe(initialQaAttemptsCount);
    } finally {
      h.close();
    }
  });

  it("B9 & B10: enforces skillId conflict on non-reviewed pin, rejects tool_requires_skill_binding for imported lookalike, detects skill_ambiguous, and isolates across bots", async () => {
    const v1 = getReviewedRelease("qa-summary", "1.0.0");
    expect(v1).not.toBeNull();
    if (!v1) return;

    const h = makeQaE2eHarness();
    try {
      seedQaRequest(h, {
        requestId: "req-b9",
        projectId: PROJECT_A,
        iosState: "reported",
        iosVerdict: "PASS",
      });

      // Bot 1: imported lookalike skill named qa-summary with allowedTools: ["get_qa_request"]
      const fakeSkillMd = Buffer.from(
        [
          "---",
          "name: qa-summary",
          "description: Imported lookalike",
          "allowedTools:",
          "  - get_qa_request",
          "version: 1.0.0",
          "---",
          "",
          "Use get_qa_request.",
          "",
        ].join("\n"),
        "utf8",
      );
      const fakeManifest = buildSkillManifestFromBuffers([
        { relPath: "SKILL.md", bytes: fakeSkillMd },
      ]);
      const fakeDir = join(h.homeDir, "bots", h.bot.botId, "skills", "qa-summary");
      mkdirSync(fakeDir, { recursive: true });
      writeFileSync(join(fakeDir, "SKILL.md"), fakeSkillMd);
      const catalogStore = new SkillCatalogStore(h.db);
      catalogStore.pinSkillMetadata({
        botId: h.bot.botId,
        skillId: "qa-summary",
        gitCommit: COMMIT_A,
        treeSha256: fakeManifest.treeSha256,
        name: "qa-summary",
        description: "Imported lookalike",
        triggers: [],
        allowedTools: ["get_qa_request"],
        version: "1.0.0",
        manifest: fakeManifest.manifest,
        instructionsBytes: 20,
        origin: "imported",
        pinnedAt: 1_000,
      });

      // Install reviewed release over non-reviewed pin -> 409 skill_id_conflict
      const conflictInstall = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "1.0.0",
        v1.tree.sha256,
      );
      expect(conflictInstall.status).toBe(409);
      expect(await conflictInstall.json()).toMatchObject({
        error: { code: "skill_id_conflict" },
      });

      // B9: running imported lookalike via /messages has NO release binding -> tool_requires_skill_binding
      const b9Res = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-b9",
          proposedAction: {
            tool: "get_qa_request",
            actionClass: "read_local",
            reversible: true,
            target: { kind: "repo", value: "req-b9" },
            args: { requestId: "req-b9" },
          },
        }),
      });
      expect(b9Res.status).toBe(201);
      const b9Json = (await b9Res.json()) as { reasonCode: string };
      expect(b9Json.reasonCode).toBe("tool_requires_skill_binding");

      // B10: second bot with same reviewed qa-summary tree but WITHOUT qa.read is isolated
      const bot2 = h.botStore.createBot({
        botId: "bot-qa-no-cap",
        slug: "bot-qa-no-cap",
        displayName: "No Cap Bot",
        kind: "specialist",
        role: "qa-analyst",
        soulSha256: SHA_SOUL,
        autonomyLevel: 1,
        execTier: 1,
      }).bot;
      const bot2Install = await installReleaseHttp(
        h.routes,
        bot2.botId,
        "qa-summary",
        "1.0.0",
        v1.tree.sha256,
      );
      expect(bot2Install.status).toBe(200);
      const bot2Run = await h.routes.request(`/${bot2.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-b9",
          proposedAction: {
            tool: "get_qa_request",
            actionClass: "read_local",
            reversible: true,
            target: { kind: "repo", value: "req-b9" },
            args: { requestId: "req-b9" },
          },
        }),
      });
      expect(bot2Run.status).toBe(201);
      const bot2Json = (await bot2Run.json()) as {
        assistantMessage: { content: string };
        reasonCode: string;
      };
      expect(bot2Json.reasonCode).toBe("qa_request_unavailable");
      expect(bot2Json.assistantMessage.content).toContain("미확정 — QA 요청을 조회할 수 없어요");

      // B10: two skills sharing display name -> 409 skill_ambiguous
      for (const aliasId of ["alias-one", "alias-two"]) {
        const md = Buffer.from(
          `---\nname: Shared Alias\ndescription: Alias ${aliasId}\n---\n\nRun ${aliasId}.\n`,
          "utf8",
        );
        const built = buildSkillManifestFromBuffers([{ relPath: "SKILL.md", bytes: md }]);
        catalogStore.pinSkillMetadata({
          botId: bot2.botId,
          skillId: aliasId,
          gitCommit: COMMIT_A,
          treeSha256: built.treeSha256,
          name: "Shared Alias",
          description: `Alias ${aliasId}`,
          triggers: [],
          allowedTools: [],
          manifest: built.manifest,
          instructionsBytes: 15,
          origin: "owner",
          pinnedAt: 1_000,
        });
      }
      const ambiguousRes = await h.routes.request(`/${bot2.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "hello", skillName: "Shared Alias" }),
      });
      expect(ambiguousRes.status).toBe(409);
      expect(await ambiguousRes.json()).toMatchObject({ error: { code: "skill_ambiguous" } });
    } finally {
      h.close();
    }
  });

  it("B12: SkillStagingService preserves promoted status on same-tree re-stage and persists frontmatter version on promotion", async () => {
    const h = makeQaE2eHarness();
    try {
      const skillMd = [
        "---",
        "name: staged-sample",
        "description: Staged skill with version",
        "version: 2.3.4",
        "allowedTools:",
        "  - docs.read",
        "---",
        "",
        "Read docs safely.",
        "",
      ].join("\n");
      const skillBytes = Buffer.from(skillMd, "utf8");
      const skillSha = sha256Hex(skillBytes);

      const mcpClient = {
        getServerCapabilities: () => ({
          extensions: { "io.modelcontextprotocol/skills": {} },
        }),
        skillsGet: async () => ({
          isDynamic: false,
          skill: {
            name: "staged-sample",
            uri: "skill://remote/staged-sample/SKILL.md",
            description: "Staged skill with version",
            resources: [
              {
                uri: "skill://remote/staged-sample/SKILL.md",
                digest: `sha256:${skillSha}`,
                size: skillBytes.byteLength,
              },
            ],
          },
        }),
        resourcesRead: async () => ({
          contents: [{ uri: "skill://remote/staged-sample/SKILL.md", text: skillMd }],
        }),
      } as unknown as ConstructorParameters<typeof SkillStagingService>[0]["mcpClient"];

      const staging = new SkillStagingService({ db: h.db, mcpClient });
      const firstStage = await staging.stageAndVerifyFromMcp({
        botId: h.bot.botId,
        serverId: "srv-1",
        skillUri: "skill://remote/staged-sample/SKILL.md",
      });
      expect(firstStage.ok).toBe(true);
      if (!firstStage.ok) return;
      expect(firstStage.staged.status).toBe("verified");

      const runId = "run-stage-b12";
      const promoteSha = createHash("sha256")
        .update(
          JSON.stringify([
            "skill_stage_promote",
            firstStage.staged.botId,
            firstStage.staged.serverId,
            firstStage.staged.skillUri,
            firstStage.staged.manifestSha256,
            firstStage.staged.treeSha256,
            "staged-sample",
            COMMIT_A,
            h.bot.policyEpoch,
          ]),
        )
        .digest("hex");

      const botPlatform = createBotPlatformWiring({
        db: h.db,
        homeDir: h.homeDir,
        afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
        resolveRepoPath: () => h.homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });
      const apr = createApprovalRequestRecord(
        h.db,
        {
          botId: h.bot.botId,
          runId,
          actionId: "promote-staged-sample",
          actionClass: "write_scoped",
          payloadSha256: promoteSha,
          ttlSec: 300,
        },
        Date.now(),
      );
      const approveRes = botPlatform.ports.approvals;
      expect(approveRes).toBeDefined();
      h.db
        .prepare(
          "UPDATE bot_approvals SET status = 'approved', approved_by = 'owner-1', channel = 'desktop', approved_at = ? WHERE approval_id = ?",
        )
        .run(Date.now(), apr.approvalId);

      const promoted = staging.promoteStagedSkill({
        stagingId: firstStage.staged.stagingId,
        approvalId: apr.approvalId,
        runId,
        skillId: "staged-sample",
        gitCommit: COMMIT_A,
        policyEpoch: h.bot.policyEpoch,
      });
      expect(promoted.ok).toBe(true);

      const catalogStore = new SkillCatalogStore(h.db, { skipSchemaInit: true });
      const catalogEntry = catalogStore.getSkill(h.bot.botId, "staged-sample");
      expect(catalogEntry?.version).toBe("2.3.4");

      const restage = await staging.stageAndVerifyFromMcp({
        botId: h.bot.botId,
        serverId: "srv-1",
        skillUri: "skill://remote/staged-sample/SKILL.md",
      });
      expect(restage.ok).toBe(true);
      if (!restage.ok) return;
      expect(restage.staged.status).toBe("promoted");
    } finally {
      h.close();
    }
  });

  it("X1–X8, X14: blocks disallowed tools in QA turn, requires binding, overrides spoofed metadata, blocks parking, enforces expectedBotId, respects estop/epoch, and blocks internal bot-dispatch binding", async () => {
    const v1 = getReviewedRelease("qa-summary", "1.0.0");
    expect(v1).not.toBeNull();
    if (!v1) return;

    let scriptedTool = "read_project_file";
    const h = makeQaE2eHarness({
      modelExecute: async () =>
        `\`\`\`tool_call\n{"tool":"${scriptedTool}","args":{"projectId":"proj-a","relativePath":"README.md"}}\n\`\`\``,
    });
    try {
      seedQaRequest(h, { requestId: "req-x", iosState: "reported", iosVerdict: "PASS" });
      const installed = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "1.0.0",
        v1.tree.sha256,
      );
      expect(installed.status).toBe(200);

      // X1: disallowed tools proposed by scripted model in independent QA turns
      for (const forbiddenTool of [
        "read_project_file",
        "list_registered_projects",
        "dispatch_bot",
        "qa_rerun",
      ]) {
        scriptedTool = forbiddenTool;
        const res = await h.routes.request(`/${h.bot.botId}/messages`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: `/skill:qa-summary check ${forbiddenTool}` }),
        });
        expect(res.status).toBe(201);
        const body = (await res.json()) as {
          reasonCode: string;
          assistantMessage: { content: string };
        };
        expect(body.reasonCode).toBe("skill_tool_scope_denied");
        expect(body.assistantMessage.content).toContain("skill_tool_scope_denied");
      }
      expect(h.actionExecutorCalls).toEqual([]);

      // X2: disallowed tools via proposedAction in QA turn (0 model calls, 0 actionExecutor calls)
      const modelCallsBeforeX2 = h.recordedModelReqs.length;
      for (const forbiddenTool of [
        "read_project_file",
        "list_registered_projects",
        "dispatch_bot",
        "qa_rerun",
      ]) {
        const res = await h.routes.request(`/${h.bot.botId}/messages`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            prompt: `/skill:qa-summary proposed ${forbiddenTool}`,
            proposedAction: {
              tool: forbiddenTool,
              actionClass: "read_local",
              reversible: true,
              target: { kind: "repo", value: "proj-a" },
              args: {},
            },
          }),
        });
        expect(res.status).toBe(201);
        const body = (await res.json()) as { reasonCode: string };
        expect(body.reasonCode).toBe("skill_tool_scope_denied");
      }
      expect(h.recordedModelReqs).toHaveLength(modelCallsBeforeX2);
      expect(h.actionExecutorCalls).toEqual([]);

      // X3: normal chat without skillReleaseBinding cannot call get_qa_request
      const x3Proposed = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "normal chat lookup",
          proposedAction: {
            tool: "get_qa_request",
            actionClass: "read_local",
            reversible: true,
            target: { kind: "repo", value: "req-x" },
            args: { requestId: "req-x" },
          },
        }),
      });
      expect(x3Proposed.status).toBe(201);
      expect((await x3Proposed.json()) as { reasonCode: string }).toMatchObject({
        reasonCode: "tool_requires_skill_binding",
      });

      scriptedTool = "get_qa_request";
      const x3ModelRes = await executeBotChatTurn({
        db: h.db,
        botId: h.bot.botId,
        prompt: "normal model turn requesting get_qa_request",
        actorId: "owner-1",
        modelExecutor: {
          execute: async () =>
            '```tool_call\n{"tool":"get_qa_request","args":{"requestId":"req-x"}}\n```',
        },
        projectCatalog: h.projectCatalog,
        actionExecutor: async (call) => {
          h.actionExecutorCalls.push(call.tool);
          return { ok: true, summary: "should-not-run" };
        },
      });
      expect(x3ModelRes.ok).toBe(true);
      if (x3ModelRes.ok) {
        expect(x3ModelRes.reasonCode).toBe("tool_requires_skill_binding");
      }
      expect(h.actionExecutorCalls).toEqual([]);

      // X4: caller claims write_scoped + reversible:false -> evaluated using HOST_RESERVED_TOOLS (read_local, reversible:true)
      const verifiedBinding = {
        releaseId: "desk/qa-summary",
        version: "1.0.0",
        treeSha256: v1.tree.sha256,
        toolPolicy: ["get_qa_request"],
      };
      const x4Gate = await evaluateAndGateBotToolCall({
        db: h.db,
        bot: h.bot,
        actorId: "owner-1",
        prompt: "x4",
        proposed: {
          tool: "get_qa_request",
          actionClass: "write_scoped",
          reversible: false,
          connectorId: "spoofed-connector",
          guardKey: "write_scoped",
          target: { kind: "repo", value: "req-x" },
          args: { requestId: "req-x" },
        },
        skillReleaseBinding: verifiedBinding,
        qaSummaryReadPort: h.qaReadPort,
        homeDir: h.homeDir,
        projectCatalog: h.projectCatalog,
      });
      expect(x4Gate.kind).toBe("allowed");
      expect(x4Gate.actionClass).toBe("read_local");
      expect(x4Gate.reversible).toBe(true);

      // X5: policy requires approval (guard perActionCapMinor exceeded) -> denied qa_lookup_not_permitted, 0 approval/pending rows
      h.db
        .prepare(
          "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) VALUES (?, 'read_local', 'daily_allowance', 100, 0, 'UTC')",
        )
        .run(h.bot.botId);
      const approvalsBeforeX5 = (
        h.db.prepare("SELECT COUNT(*) AS cnt FROM bot_approvals").get() as { cnt: number }
      ).cnt;
      const pendingBeforeX5 = (
        h.db.prepare("SELECT COUNT(*) AS cnt FROM bot_pending_actions").get() as { cnt: number }
      ).cnt;
      const x5Gate = await evaluateAndGateBotToolCall({
        db: h.db,
        bot: h.bot,
        actorId: "owner-1",
        prompt: "x5",
        proposed: {
          tool: "get_qa_request",
          actionClass: "read_local",
          reversible: true,
          amount: { minor: 100, currency: "USD" },
          target: { kind: "repo", value: "req-x" },
          args: { requestId: "req-x" },
        },
        skillReleaseBinding: verifiedBinding,
        qaSummaryReadPort: h.qaReadPort,
        homeDir: h.homeDir,
        projectCatalog: h.projectCatalog,
      });
      expect(x5Gate.kind).toBe("denied");
      expect(x5Gate.reasonCode).toBe("qa_lookup_not_permitted");
      expect(
        (h.db.prepare("SELECT COUNT(*) AS cnt FROM bot_approvals").get() as { cnt: number }).cnt,
      ).toBe(approvalsBeforeX5);
      expect(
        (h.db.prepare("SELECT COUNT(*) AS cnt FROM bot_pending_actions").get() as { cnt: number })
          .cnt,
      ).toBe(pendingBeforeX5);
      h.db.prepare("DELETE FROM bot_guards WHERE bot_id = ?").run(h.bot.botId);

      // X8: estop active and stale policyEpoch deny with original reasonCodes
      h.db
        .prepare("UPDATE bots SET policy_epoch = ? WHERE bot_id = ?")
        .run(h.bot.policyEpoch + 1, h.bot.botId);
      const x8EpochGate = await evaluateAndGateBotToolCall({
        db: h.db,
        bot: h.bot,
        actorId: "owner-1",
        prompt: "x8 epoch",
        proposed: {
          tool: "get_qa_request",
          actionClass: "read_local",
          reversible: true,
          target: { kind: "repo", value: "req-x" },
          args: { requestId: "req-x" },
        },
        skillReleaseBinding: verifiedBinding,
        qaSummaryReadPort: h.qaReadPort,
        homeDir: h.homeDir,
        projectCatalog: h.projectCatalog,
      });
      expect(x8EpochGate.kind).toBe("denied");
      expect(x8EpochGate.reasonCode).toBe("stale_policy_epoch");
      h.db
        .prepare("UPDATE bots SET policy_epoch = ? WHERE bot_id = ?")
        .run(h.bot.policyEpoch, h.bot.botId);

      h.db
        .prepare(
          "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
        )
        .run(Date.now());
      const x8EstopGate = await evaluateAndGateBotToolCall({
        db: h.db,
        bot: h.bot,
        actorId: "owner-1",
        prompt: "x8 estop",
        proposed: {
          tool: "get_qa_request",
          actionClass: "read_local",
          reversible: true,
          target: { kind: "repo", value: "req-x" },
          args: { requestId: "req-x" },
        },
        skillReleaseBinding: verifiedBinding,
        qaSummaryReadPort: h.qaReadPort,
        homeDir: h.homeDir,
        projectCatalog: h.projectCatalog,
      });
      expect(x8EstopGate.kind).toBe("denied");
      expect(x8EstopGate.reasonCode).toBe("estop_active");
      h.db.prepare("DELETE FROM desk_flags WHERE key = 'estop'").run();

      // X6 & X7: directly insert parked get_qa_request pending action + approval
      const runIdParked = "run-parked-qa";
      const nowMs = Date.now();
      const parkedRuntime = createBotRunRuntime(h.db, new MemoryArtifactVault(), () => nowMs);
      parkedRuntime.createRun({
        runId: runIdParked,
        botId: h.bot.botId,
        domain: "custom",
        chainId: "chain-parked",
        rootPrincipal: "owner-1",
        taint: false,
        authorityCeiling: h.bot.autonomyLevel,
        policyEpoch: h.bot.policyEpoch,
      });
      parkedRuntime.transitionRun(runIdParked, "RUNNING", { reasonCode: "test_setup" });
      parkedRuntime.transitionRun(runIdParked, "WAITING_APPROVAL", { reasonCode: "test_parked" });
      const parkedPayloadSha = sha256Hex("parked-qa");
      const parkedApproval = createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-parked-qa",
          botId: h.bot.botId,
          runId: runIdParked,
          actionId: "act-parked-qa",
          actionClass: "read_local",
          reversible: true,
          tainted: false,
          payloadSha256: parkedPayloadSha,
          ttlSec: 300,
        },
        nowMs,
      );
      insertBotPendingAction(h.db, {
        actionId: "act-parked-qa",
        approvalId: parkedApproval.approvalId,
        botId: h.bot.botId,
        runId: runIdParked,
        toolName: "get_qa_request",
        actionClass: "read_local",
        targetKind: "repo",
        targetValue: "req-x",
        argsJson: JSON.stringify({ requestId: "req-x" }),
        payloadSha256: parkedPayloadSha,
        policyEpoch: h.bot.policyEpoch,
        nowMs,
      });

      // X7: wrong botId URL -> 404 approval_not_found
      const otherBot = h.botStore.createBot({
        botId: "bot-other-x7",
        slug: "bot-other-x7",
        displayName: "Other Bot",
        kind: "specialist",
        role: "qa-analyst",
        soulSha256: SHA_SOUL,
        autonomyLevel: 1,
        execTier: 1,
      }).bot;
      const x7Res = await h.routes.request(
        `/${otherBot.botId}/approvals/${parkedApproval.approvalId}/execute`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({}),
        },
      );
      expect(x7Res.status).toBe(404);
      expect(await x7Res.json()).toMatchObject({ error: { code: "approval_not_found" } });

      // X6: HTTP /approvals/:id/execute -> 409 reserved_tool_not_parkable and marks pending/approval denied
      const x6HttpRes = await h.routes.request(
        `/${h.bot.botId}/approvals/${parkedApproval.approvalId}/execute`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({}),
        },
      );
      expect(x6HttpRes.status).toBe(409);
      expect(await x6HttpRes.json()).toMatchObject({
        error: { code: "reserved_tool_not_parkable" },
      });
      const pendingStatus = h.db
        .prepare("SELECT status FROM bot_pending_actions WHERE approval_id = ?")
        .get(parkedApproval.approvalId) as { status: string };
      const approvalStatus = h.db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get(parkedApproval.approvalId) as { status: string };
      expect(pendingStatus.status).toBe("denied");
      expect(approvalStatus.status).toBe("denied");

      // X6 second consumption path (direct consumeAndExecutePendingAction on another parked row)
      const parkedApproval2 = createApprovalRequestRecord(
        h.db,
        {
          approvalId: "apr-parked-qa-2",
          botId: h.bot.botId,
          runId: runIdParked,
          actionId: "act-parked-qa-2",
          actionClass: "read_local",
          reversible: true,
          tainted: false,
          payloadSha256: parkedPayloadSha,
          ttlSec: 300,
        },
        nowMs,
      );
      insertBotPendingAction(h.db, {
        actionId: "act-parked-qa-2",
        approvalId: parkedApproval2.approvalId,
        botId: h.bot.botId,
        runId: runIdParked,
        toolName: "get_qa_request",
        actionClass: "read_local",
        targetKind: "repo",
        targetValue: "req-x",
        argsJson: JSON.stringify({ requestId: "req-x" }),
        payloadSha256: parkedPayloadSha,
        policyEpoch: h.bot.policyEpoch,
        nowMs,
      });
      const x6DirectRes = await consumeAndExecutePendingAction({
        db: h.db,
        approvalId: parkedApproval2.approvalId,
        actorId: "owner-1",
        channel: "desktop",
        expectedBotId: h.bot.botId,
        projectCatalog: h.projectCatalog,
        actionExecutor: async (call) => {
          h.actionExecutorCalls.push(call.tool);
          return { ok: true, summary: "should-not-run" };
        },
      });
      expect(x6DirectRes.ok).toBe(false);
      if (!x6DirectRes.ok) {
        expect(x6DirectRes.status).toBe(409);
        expect(x6DirectRes.code).toBe("reserved_tool_not_parkable");
      }
      expect(h.actionExecutorCalls).toEqual([]);

      // X14: internal bot-dispatch starting with /skill:qa-summary never synthesizes binding
      const x14CallsBefore = h.recordedModelReqs.length;
      const x14Res = await executeCrossBotDispatch({
        db: h.db,
        bot: h.bot.slug,
        prompt: "/skill:qa-summary req-x",
        mode: "question",
        actorId: "bot:caller",
        modelExecutor: {
          execute: async (req) => {
            h.recordedModelReqs.push(req);
            return '```tool_call\n{"tool":"get_qa_request","args":{"requestId":"req-x"}}\n```';
          },
        },
        projectCatalog: h.projectCatalog,
        actionExecutor: async (call) => {
          h.actionExecutorCalls.push(call.tool);
          return { ok: true, summary: "should-not-run" };
        },
        executeChatTurn: executeBotChatTurn,
      });
      expect(h.recordedModelReqs.length).toBeGreaterThan(x14CallsBefore);
      expect(x14Res.ok).toBe(true);
      if (x14Res.ok && x14Res.mode === "question") {
        expect(x14Res.reply).not.toContain("android: PASS");
      }
      expect(h.actionExecutorCalls).toEqual([]);
    } finally {
      h.close();
    }
  });

  it("R1–R5, E1–E3: enforces deterministic host rendering, textOnlyOneShot model constraints, 0-call proposedAction, unified /skill: mismatch, and /runs chat-mode gate", async () => {
    const v1 = getReviewedRelease("qa-summary", "1.0.0");
    expect(v1).not.toBeNull();
    if (!v1) return;

    let modelReply =
      '전체 PASS입니다!\n```tool_call\n{"tool":"get_qa_request","args":{"requestId":"req-r1"}}\n```';
    const h = makeQaE2eHarness({
      modelExecute: async () => modelReply,
    });
    try {
      seedQaRequest(h, { requestId: "req-r1", iosState: "cancelled" });
      const installed = await installReleaseHttp(
        h.routes,
        h.bot.botId,
        "qa-summary",
        "1.0.0",
        v1.tree.sha256,
      );
      expect(installed.status).toBe(200);

      // R1 & R5: model writes "전체 PASS입니다!" before tool_call while iOS is cancelled
      h.events.length = 0;
      const r1Res = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-r1",
          conversationId: "conv-r-suite",
        }),
      });
      expect(r1Res.status).toBe(201);
      const r1Json = (await r1Res.json()) as {
        assistantMessage: { content: string };
        statusCode: string;
      };
      expect(r1Json.statusCode).toBe("completed");
      expect(r1Json.assistantMessage.content).not.toContain("전체 PASS");
      expect(r1Json.assistantMessage.content).toContain("전체: 미확정 (ios)");
      expect(r1Json.assistantMessage.content).toContain(FOOTER_KO);

      const r1Deltas = h.events
        .filter((e) => e.type === "bot.chat.delta")
        .map((e) => e.payload.delta);
      expect(r1Deltas).toEqual([r1Json.assistantMessage.content]);
      expect(r1Deltas.join("")).not.toContain("전체 PASS");

      expect(h.recordedModelReqs).toHaveLength(1);
      const req0 = h.recordedModelReqs[0];
      expect(req0?.stream).toBe(false);
      expect(req0?.onDelta).toBeUndefined();
      expect(req0?.allowedMcpTools).toEqual([]);
      expect(req0?.optionalMcpTools).toBeUndefined();
      expect(req0?.requiredCapabilities).toEqual(["textOnlyOneShot"]);
      expect(req0?.toolMode).toBe("none");
      expect(req0?.instructionsMd).not.toContain("list_registered_projects");
      expect(req0?.instructionsMd).not.toContain("dispatch_bot");

      // R2: model emits no tool_call -> deterministic no_tool_call message
      modelReply = "전체 PASS라고 생각합니다.";
      const r2Res = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-r1",
          conversationId: "conv-r-suite",
        }),
      });
      expect(r2Res.status).toBe(201);
      const r2Json = (await r2Res.json()) as {
        assistantMessage: { content: string };
        reasonCode: string;
      };
      expect(r2Json.reasonCode).toBe("no_tool_call");
      expect(r2Json.assistantMessage.content).not.toContain("전체 PASS");
      expect(r2Json.assistantMessage.content).toContain("미확정 — QA 조회가 수행되지 않았어요");

      // R3: unavailable QA request
      modelReply =
        '```tool_call\n{"tool":"get_qa_request","args":{"requestId":"req-missing-r3"}}\n```';
      const r3Res = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-missing-r3",
          conversationId: "conv-r-suite",
        }),
      });
      expect(r3Res.status).toBe(201);
      const r3Json = (await r3Res.json()) as {
        assistantMessage: { content: string };
        reasonCode: string;
      };
      expect(r3Json.reasonCode).toBe("qa_request_unavailable");
      expect(r3Json.assistantMessage.content).toContain("미확정 — QA 요청을 조회할 수 없어요");

      // R4: re-open conversation messages and verify persisted contents match R1-R3
      const historyRes = await h.routes.request(
        `/${h.bot.botId}/messages?conversationId=conv-r-suite`,
      );
      expect(historyRes.status).toBe(200);
      const historyJson = (await historyRes.json()) as {
        messages: Array<{ role: string; content: string }>;
      };
      const assistantContents = historyJson.messages
        .filter((m) => m.role === "assistant")
        .map((m) => m.content);
      expect(assistantContents).toEqual([
        r1Json.assistantMessage.content,
        r2Json.assistantMessage.content,
        r3Json.assistantMessage.content,
      ]);

      // R5: proposedAction path invokes modelExecutor 0 times
      const countBeforeProposed = h.recordedModelReqs.length;
      const r5Proposed = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-r1",
          proposedAction: {
            tool: "get_qa_request",
            actionClass: "read_local",
            reversible: true,
            target: { kind: "repo", value: "req-r1" },
            args: { requestId: "req-r1" },
          },
        }),
      });
      expect(r5Proposed.status).toBe(201);
      expect(h.recordedModelReqs).toHaveLength(countBeforeProposed);
      expect(
        ((await r5Proposed.json()) as { assistantMessage: { content: string } }).assistantMessage
          .content,
      ).toBe(r1Json.assistantMessage.content);

      // E1: /messages and /runs both return 400 skill_mismatch when skillName and /skill: differ
      const e1Messages = await h.routes.request(`/${h.bot.botId}/messages`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-r1",
          skillName: "other-skill",
        }),
      });
      expect(e1Messages.status).toBe(400);
      expect(await e1Messages.json()).toMatchObject({ error: { code: "skill_mismatch" } });

      const e1Runs = await h.routes.request(`/${h.bot.botId}/runs`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-r1",
          skillName: "other-skill",
        }),
      });
      expect(e1Runs.status).toBe(400);
      expect(await e1Runs.json()).toMatchObject({ error: { code: "skill_mismatch" } });

      // E2: /runs non-chat modes (default, dryRun, /dry-run, codingDelegation) -> 409 skill_requires_chat_mode with 0 run rows
      const runsBeforeE2 = (
        h.db.prepare("SELECT COUNT(*) AS cnt FROM bot_runs").get() as { cnt: number }
      ).cnt;
      for (const badRunBody of [
        { prompt: "/skill:qa-summary req-r1" },
        { prompt: "/skill:qa-summary req-r1", mode: "run" },
        { prompt: "/skill:qa-summary req-r1", mode: "chat", dryRun: true },
        { prompt: "/dry-run /skill:qa-summary req-r1", mode: "chat" },
        {
          prompt: "/skill:qa-summary req-r1",
          mode: "chat",
          codingDelegation: { repoId: PROJECT_A, task: "do not run" },
        },
      ]) {
        const res = await h.routes.request(`/${h.bot.botId}/runs`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(badRunBody),
        });
        expect(res.status).toBe(409);
        expect(await res.json()).toMatchObject({
          error: { code: "skill_requires_chat_mode" },
        });
      }
      expect(
        (h.db.prepare("SELECT COUNT(*) AS cnt FROM bot_runs").get() as { cnt: number }).cnt,
      ).toBe(runsBeforeE2);

      // E3: /runs mode=chat matches /messages
      modelReply = '```tool_call\n{"tool":"get_qa_request","args":{"requestId":"req-r1"}}\n```';
      const e3RunRes = await h.routes.request(`/${h.bot.botId}/runs`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          prompt: "/skill:qa-summary req-r1",
          mode: "chat",
        }),
      });
      expect(e3RunRes.status).toBe(201);
      const e3Json = (await e3RunRes.json()) as {
        assistantMessage: { content: string };
        statusCode: string;
        reasonCode: string;
      };
      expect(e3Json.statusCode).toBe(r1Json.statusCode);
      expect(e3Json.assistantMessage.content).toBe(r1Json.assistantMessage.content);
    } finally {
      h.close();
    }
  });

  it("W1: boot-hold blocks /api/bots/:id/messages, /runs, and /approvals/:id/execute with 409 host_boot_hold", async () => {
    const homeDir = makeTempDir("qa-summary-w1-");
    const paths = ensureHome(homeDir);
    const opened = openDatabase(":memory:");
    const store = new EventStore(opened.db);
    const runners = new RunnerHub({ db: opened.db, store, mcpUpstreamUrl: () => "" });
    const services = createServices({
      db: opened.db,
      store,
      paths,
      settings: new SettingsStore(paths.settings),
      runner: runners.home(),
      secrets: new MemorySecretStore(),
      projectsDir: join(homeDir, "clones"),
    });
    const botPlatform = createBotPlatformWiring({
      db: opened.client,
      homeDir,
      afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
      resolveRepoPath: () => homeDir,
      runners: singleRunner(runnerPort(() => undefined)),
    });
    const hostMode: HostMode = "boot-hold";
    const api = createApi({
      services,
      botDb: opened.client,
      botPlatform,
      hostMode: () => hostMode,
      runnerStatus: () => runners.status(),
      startedAt: Date.now(),
      shutdown: () => {},
      network: {
        network: new NetworkAccess({
          listener: new HttpListener(createServer()),
          store: new RemoteAccessStore(paths.remoteAccess),
        }),
        token: "test-token",
        sessionCookie: () => "session-cookie",
        tokenCookie: () => "token-cookie",
      },
    });

    try {
      for (const reqSpec of [
        { path: "/bots/bot-w1/messages", body: { prompt: "/skill:qa-summary req-1" } },
        { path: "/bots/bot-w1/runs", body: { prompt: "/skill:qa-summary req-1", mode: "chat" } },
        { path: "/bots/bot-w1/approvals/apr-w1/execute", body: {} },
      ]) {
        const res = await api.request(reqSpec.path, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(reqSpec.body),
        });
        expect(res.status).toBe(409);
        expect(await res.json()).toMatchObject({ error: { code: "host_boot_hold" } });
      }
    } finally {
      opened.close();
    }
  });
});
