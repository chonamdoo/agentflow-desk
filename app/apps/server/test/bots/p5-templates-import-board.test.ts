import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { SCOPE_TIER_BY_PROVIDER } from "@codeden/providers";
import { afterEach, describe, expect, it } from "vitest";
import { BotStore } from "../../src/bots/core/bot-store";
import { registerRemoteExecHost } from "../../src/bots/hosts/exec-hosts";
import {
  type BringItOverFsPort,
  createDefaultBringItOverFsPort,
} from "../../src/bots/import/bring-it-over";
import { MemoryArtifactVault } from "../../src/bots/receipts/receipt-validators";
import { BotRunRuntime } from "../../src/bots/runtime/run-fsm";
import { BUILTIN_SCENARIO_PACKS } from "../../src/bots/scenarios/builtin-packs";
import {
  BUILTIN_ROLE_PACKS,
  BUILTIN_TEMPLATE_CATALOG,
  BUILTIN_TEMPLATE_CATEGORIES,
} from "../../src/bots/scenarios/builtin-template-catalog";
import { ScenarioImporter } from "../../src/bots/scenarios/scenario-importer";
import { ScenarioStore } from "../../src/bots/scenarios/scenario-store";
import { createBotsRoutes } from "../../src/routes/bots";
import { createBotsTemplatesRoutes } from "../../src/routes/bots-templates";

const LOOPBACK = { remoteAddr: "127.0.0.1" };
const TEST_SKILLS_PIN = {
  commit: "162f571a2c182c12b76cd82c65f566887df8bc5f",
};

function createTestBotDb(): DatabaseSync {
  const db = new DatabaseSync(":memory:");
  new BotStore(db);
  new ScenarioStore(db);
  new BotRunRuntime(db, {
    vault: new MemoryArtifactVault(),
    approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
  });
  db.exec(`
    CREATE TABLE IF NOT EXISTS bot_watch_cursors (
      watch_id TEXT PRIMARY KEY,
      bot_id TEXT NOT NULL,
      routine_id TEXT NOT NULL,
      baseline_recorded INTEGER NOT NULL DEFAULT 0,
      change_seq INTEGER NOT NULL DEFAULT 0,
      last_digest_sha256 TEXT,
      watermark_json TEXT NOT NULL DEFAULT '{}',
      consecutive_errors INTEGER NOT NULL DEFAULT 0,
      needs_you_card_id TEXT,
      watch_disabled INTEGER NOT NULL DEFAULT 0,
      updated_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS trigger_routine_state (
      routine_id TEXT PRIMARY KEY,
      bot_id TEXT,
      last_precheck_sha256 TEXT,
      consecutive_precheck_failures INTEGER NOT NULL DEFAULT 0,
      state TEXT NOT NULL DEFAULT 'paused'
    );
    CREATE TABLE IF NOT EXISTS af_delegations (
      delegation_id TEXT PRIMARY KEY,
      bot_id TEXT NOT NULL,
      step_id TEXT NOT NULL,
      repo_id TEXT NOT NULL,
      af_run_id TEXT,
      status TEXT NOT NULL,
      observed_at INTEGER
    );
    CREATE TABLE IF NOT EXISTS bot_exec_hosts (
      host_id TEXT PRIMARY KEY,
      kind TEXT NOT NULL CHECK (kind IN ('local', 'ssh', 'remote_agentflow')),
      label TEXT NOT NULL,
      address TEXT,
      state TEXT NOT NULL CHECK (state IN ('ready', 'server_required', 'unreachable')),
      created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL
    );
  `);
  const botCols = db.prepare("PRAGMA table_info(bots)").all() as Array<{ name: string }>;
  if (!botCols.some((c) => c.name === "exec_host_id")) {
    db.exec("ALTER TABLE bots ADD COLUMN exec_host_id TEXT NOT NULL DEFAULT 'local'");
  }
  if (!botCols.some((c) => c.name === "origin_template_id")) {
    db.exec("ALTER TABLE bots ADD COLUMN origin_template_id TEXT");
  }
  if (!botCols.some((c) => c.name === "avatar_seed")) {
    db.exec("ALTER TABLE bots ADD COLUMN avatar_seed TEXT");
  }
  return db;
}

function buildRoutes(db: DatabaseSync, actorId = "owner-local") {
  return createBotsRoutes({
    db,
    resolveActor: () => ({ kind: "desktop_owner", id: actorId }),
  });
}

describe("P5 Working Bots 2.0 Templates, Import, Hosts, Routine Dry-Run & Board", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0, tempDirs.length)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("D-T1..D-T5: exposes 17 Korean templates + empty support_triage while preserving 8 legacy packs and 6 role packs", async () => {
    expect(BUILTIN_TEMPLATE_CATALOG).toHaveLength(17);
    expect(BUILTIN_SCENARIO_PACKS).toHaveLength(8);
    expect(BUILTIN_ROLE_PACKS).toHaveLength(6);

    const byCategory = new Map<string, number>();
    for (const entry of BUILTIN_TEMPLATE_CATALOG) {
      const cat = entry.listing.galleryCategory;
      byCategory.set(cat, (byCategory.get(cat) ?? 0) + 1);
      expect(entry.pack.autonomyLevel).toBe(0);
      expect(entry.pack.skills.every((s) => s.gitCommit === TEST_SKILLS_PIN.commit)).toBe(true);
      for (const rt of entry.pack.routines) {
        expect(rt.paused).toBe(true);
      }
    }
    expect(byCategory.get("coding")).toBe(6);
    expect(byCategory.get("releases_ci")).toBe(3);
    expect(byCategory.get("support_triage") ?? 0).toBe(0);
    expect(byCategory.get("planning_docs")).toBe(2);
    expect(byCategory.get("ops")).toBe(2);
    expect(byCategory.get("personal_assistant")).toBe(4);
    expect(BUILTIN_TEMPLATE_CATEGORIES.some((c) => c.id === "support_triage")).toBe(true);

    const db = createTestBotDb();
    const routes = buildRoutes(db);

    const packsRes = await routes.request("/packs", {}, LOOPBACK);
    expect(packsRes.status).toBe(200);
    const packsBody = (await packsRes.json()) as { packs: Array<{ packId: string }> };
    expect(packsBody.packs).toHaveLength(8);

    const tplRes = await routes.request("/templates", {}, LOOPBACK);
    expect(tplRes.status).toBe(200);
    const tplBody = (await tplRes.json()) as {
      templates: Array<{
        templateId: string;
        galleryCategory: string;
        integrations: Array<{ requirement: string; groupId?: string; state?: string }>;
        needsSetup?: boolean;
      }>;
    };
    expect(tplBody.templates).toHaveLength(17);

    const roleRes = await routes.request("/role-packs", {}, LOOPBACK);
    expect(roleRes.status).toBe(200);
    const roleBody = (await roleRes.json()) as { packs: unknown[] };
    expect(roleBody.packs).toHaveLength(6);

    const ciFailure = tplBody.templates.find((t) => t.templateId === "ci_failure");
    expect(ciFailure?.integrations.some((s) => s.requirement === "any_of" && s.groupId)).toBe(true);
    expect(ciFailure?.needsSetup).toBe(true);
  });

  it("N-TPL-1: From a link fails closed before/during fetch, produces 0 DB rows on rejection, and commits without re-fetching URL", async () => {
    const db = createTestBotDb();
    let fetchCalls = 0;

    const validRecipe = JSON.stringify({
      schema: "agentflow.bot-recipe/2",
      name: "링크 테스트 봇",
      role: "PR 요약을 돕습니다",
      category: "coding",
      soulTemplate: "# 링크 테스트 봇\n\n읽기 전용 요약을 작성합니다.",
      capabilityRequests: ["fs.read"],
      routines: [
        {
          name: "morning-brief",
          triggerKind: "cron",
          cron: "0 9 * * *",
          instruction: "변경점을 요약합니다.",
          paused: true,
        },
      ],
    });
    const validSha = createHash("sha256").update(validRecipe, "utf8").digest("hex");

    const fakeFetch = async (url: string) => {
      fetchCalls += 1;
      if (url.includes("redirect")) {
        return new Response("", {
          status: 302,
          headers: { location: "https://other.example/x.json" },
        });
      }
      if (url.includes("oversize")) {
        return new Response("x".repeat(600 * 1024), { status: 200 });
      }
      return new Response(validRecipe, { status: 200 });
    };

    const app = createBotsTemplatesRoutes({
      db,
      resolveActor: () => ({ kind: "desktop_owner", id: "owner-local" }),
      buildImporter: (d) =>
        new ScenarioImporter({
          db: d,
          store: new ScenarioStore(d, { skipSchemaInit: true }),
          approvals: { consume: () => ({ ok: true }) },
          provision: {
            provisionFromPack: () => ({ botId: "bot-link-test", replayed: false }),
            listConnectorSlots: () => [],
          },
          estop: { isEstopped: () => false },
          clock: { nowMs: () => Date.now() },
        }),
      linkFetchFn: fakeFetch,
      linkSsrfOptions: {
        resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
      },
    });

    const badScheme = await app.request(
      "/templates/link/preview",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ url: "http://example.com/pack.json" }),
      },
      LOOPBACK,
    );
    expect(badScheme.status).toBe(400);
    expect(((await badScheme.json()) as { code: string }).code).toBe("scheme_not_allowed");
    expect(fetchCalls).toBe(0);

    const loopbackSsrf = await app.request(
      "/templates/link/preview",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ url: "https://127.0.0.1/pack.json" }),
      },
      LOOPBACK,
    );
    expect(loopbackSsrf.status).toBe(400);
    expect(((await loopbackSsrf.json()) as { code: string }).code).toBe("non_public_host");
    expect(fetchCalls).toBe(0);

    const redirectRes = await app.request(
      "/templates/link/preview",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ url: "https://example.com/redirect.json" }),
      },
      LOOPBACK,
    );
    expect(redirectRes.status).toBe(400);
    expect(((await redirectRes.json()) as { code: string }).code).toBe("redirect_blocked");

    const badSha = await app.request(
      "/templates/link/preview",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          url: "https://example.com/valid.json",
          expectedSha256: "0".repeat(64),
        }),
      },
      LOOPBACK,
    );
    expect(badSha.status).toBe(400);
    expect(((await badSha.json()) as { code: string }).code).toBe("sha256_mismatch");

    const intentsAfterRejects = db
      .prepare("SELECT COUNT(*) AS cnt FROM p45_install_intents")
      .get() as {
      cnt: number;
    };
    expect(intentsAfterRejects.cnt).toBe(0);

    const okPreviewRes = await app.request(
      "/templates/link/preview",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          url: "https://example.com/valid.json",
          expectedSha256: validSha,
        }),
      },
      LOOPBACK,
    );
    expect(okPreviewRes.status).toBe(200);
    const previewJson = (await okPreviewRes.json()) as {
      ok: true;
      intentId: string;
      previewSha256: string;
      autonomyLevel: number;
      routinesPaused: boolean;
      scriptsInert: boolean;
      files: Array<{ relPath: string; contentUtf8: string }>;
    };
    expect(previewJson.autonomyLevel).toBe(0);
    expect(previewJson.routinesPaused).toBe(true);
    expect(previewJson.scriptsInert).toBe(true);

    const callsAtPreview = fetchCalls;
    const routes = buildRoutes(db);
    const apprRes = await routes.request(
      "/packs/install-approvals",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          intentId: previewJson.intentId,
          payloadSha256: previewJson.previewSha256,
          policyEpoch: 1,
        }),
      },
      LOOPBACK,
    );
    expect(apprRes.status).toBe(201);
    const apprJson = (await apprRes.json()) as { approval: { approvalId: string } };

    const approveRes = await routes.request(
      `/packs/install-approvals/${apprJson.approval.approvalId}/approve`,
      { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({}) },
      LOOPBACK,
    );
    expect(approveRes.status).toBe(200);

    const commitRes = await routes.request(
      "/packs/commit",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          intentId: previewJson.intentId,
          previewSha256: previewJson.previewSha256,
          approvalId: apprJson.approval.approvalId,
          policyEpoch: 1,
          files: previewJson.files,
        }),
      },
      LOOPBACK,
    );
    expect(commitRes.status).toBe(200);
    expect(fetchCalls).toBe(callsAtPreview);
  });

  it("N-TPL-2: Bring it over never reads canary secrets or symlinks during stat discovery or preview", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "af-bring-over-"));
    tempDirs.push(homeDir);
    const hermesDir = join(homeDir, ".hermes");
    mkdirSync(join(hermesDir, "credentials"), { recursive: true });
    mkdirSync(join(hermesDir, ".claude"), { recursive: true });
    writeFileSync(join(hermesDir, "SOUL.md"), "# Imported Helper\n\nHelps summarize docs.");
    writeFileSync(join(hermesDir, ".env"), "CANARY_ENV_SECRET=do_not_read");
    writeFileSync(join(hermesDir, "auth.json"), '{"token":"CANARY_AUTH_SECRET"}');
    writeFileSync(join(hermesDir, "config.yaml"), "api_key: CANARY_YAML_SECRET");
    writeFileSync(join(hermesDir, "credentials", "key.pem"), "CANARY_PEM_SECRET");
    writeFileSync(join(hermesDir, ".claude", "settings.json"), '{"secret":"CANARY_CLAUDE"}');

    const outsideSecret = join(homeDir, "outside-canary.txt");
    writeFileSync(outsideSecret, "CANARY_SYMLINK_ESCAPE");
    symlinkSync(outsideSecret, join(hermesDir, "escape.md"));

    try {
      chmodSync(join(hermesDir, ".env"), 0o000);
    } catch {
      void 0;
    }

    const canaryReads: string[] = [];
    const baseFs = createDefaultBringItOverFsPort();
    const wrappedFs: BringItOverFsPort = {
      lstat: baseFs.lstat,
      realpath: baseFs.realpath,
      readdir: baseFs.readdir,
      readRegularFileNoFollow: (rootReal, candidatePath, maxBytes) => {
        if (
          candidatePath.endsWith(".env") ||
          candidatePath.endsWith("auth.json") ||
          candidatePath.endsWith("config.yaml") ||
          candidatePath.includes("credentials") ||
          candidatePath.endsWith(".pem") ||
          candidatePath.includes(".claude") ||
          candidatePath.includes("outside-canary") ||
          candidatePath.includes("escape.md")
        ) {
          canaryReads.push(candidatePath);
        }
        return baseFs.readRegularFileNoFollow(rootReal, candidatePath, maxBytes);
      },
    };

    const db = createTestBotDb();
    const app = createBotsTemplatesRoutes({
      db,
      homeDir,
      resolveActor: () => ({ kind: "desktop_owner", id: "owner-local" }),
      buildImporter: (d) =>
        new ScenarioImporter({
          db: d,
          store: new ScenarioStore(d, { skipSchemaInit: true }),
          approvals: { consume: () => ({ ok: true }) },
          provision: {
            provisionFromPack: () => ({ botId: "bot-imp", replayed: false }),
            listConnectorSlots: () => [],
          },
          estop: { isEstopped: () => false },
          clock: { nowMs: () => Date.now() },
        }),
      bringItOverFsPort: wrappedFs,
    });

    const optsRes = await app.request("/create-options", {}, LOOPBACK);
    expect(optsRes.status).toBe(200);
    expect(canaryReads).toEqual([]);

    const prevRes = await app.request(
      "/import/local/preview",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ sourceId: "hermes" }),
      },
      LOOPBACK,
    );
    expect(prevRes.status).toBe(200);
    const bodyText = await prevRes.text();
    expect(canaryReads).toEqual([]);
    expect(bodyText).not.toContain("CANARY_");
    const body = JSON.parse(bodyText) as {
      importedFiles: string[];
      skippedPaths: string[];
      autonomyLevel: number;
      routinesPaused: boolean;
      scriptsInert: boolean;
    };
    expect(body.importedFiles).toContain("SOUL.md");
    expect(body.skippedPaths.length).toBeGreaterThanOrEqual(4);
    expect(body.autonomyLevel).toBe(0);
    expect(body.routinesPaused).toBe(true);
    expect(body.scriptsInert).toBe(true);
  });

  it("N-TPL-3: excludes external-tier harnesses from create-options and rejects external harness or unavailable host on POST /api/bots", async () => {
    const db = createTestBotDb();
    const routes = buildRoutes(db);

    const optsRes = await routes.request("/create-options", {}, LOOPBACK);
    expect(optsRes.status).toBe(200);
    const opts = (await optsRes.json()) as {
      hosts: Array<{ hostId: string; selectable: boolean; state: string }>;
      agents: Array<{ harness: string }>;
    };
    for (const agent of opts.agents) {
      expect(SCOPE_TIER_BY_PROVIDER[agent.harness]).not.toBe("external");
    }
    expect(opts.hosts.some((h) => h.hostId === "local" && h.selectable)).toBe(true);

    const extHarness = Object.entries(SCOPE_TIER_BY_PROVIDER).find(
      ([, tier]) => tier === "external",
    )?.[0];
    expect(extHarness).toBeTruthy();

    const rejectedExternal = await routes.request(
      "/",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          slug: "blocked-ext",
          displayName: "차단된 봇",
          role: "외부 에이전트 차단 검증",
          agentHarness: extHarness,
        }),
      },
      LOOPBACK,
    );
    expect(rejectedExternal.status).toBe(403);
    expect(((await rejectedExternal.json()) as { error: { code: string } }).error.code).toBe(
      "external_only_policy",
    );

    const remoteHost = registerRemoteExecHost(db, {
      kind: "remote_agentflow",
      label: "사내 원격 서버",
      address: "remote.internal:4040",
    });
    expect(remoteHost.selectable).toBe(false);
    expect(remoteHost.state).toBe("server_required");

    const rejectedHost = await routes.request(
      "/",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          slug: "blocked-host",
          displayName: "원격 차단 봇",
          role: "미연결 호스트 거부",
          execHostId: remoteHost.hostId,
        }),
      },
      LOOPBACK,
    );
    expect(rejectedHost.status).toBe(400);
    expect(((await rejectedHost.json()) as { error: { code: string } }).error.code).toBe(
      "host_unavailable",
    );

    const botCount = db.prepare("SELECT COUNT(*) AS cnt FROM bots").get() as { cnt: number };
    expect(botCount.cnt).toBe(0);
  });

  it("N-TPL-4 & Routine Dry-Run: scopes routines per bot and executes safe dry-run without unpausing or external writes", async () => {
    const db = createTestBotDb();
    const routes = buildRoutes(db);

    const installTemplate = async (templateId: string, actorId = "owner-local") => {
      const actorRoutes = buildRoutes(db, actorId);
      const prevRes = await actorRoutes.request(
        `/templates/${templateId}/preview`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ packVersion: 1 }),
        },
        LOOPBACK,
      );
      expect(prevRes.status).toBe(200);
      const prevJson = (await prevRes.json()) as {
        preview: { intentId: string; previewSha256: string };
        files: Array<{ relPath: string; contentUtf8: string }>;
      };

      const apprRes = await actorRoutes.request(
        "/packs/install-approvals",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            intentId: prevJson.preview.intentId,
            payloadSha256: prevJson.preview.previewSha256,
            policyEpoch: 1,
          }),
        },
        LOOPBACK,
      );
      const apprJson = (await apprRes.json()) as { approval: { approvalId: string } };
      await actorRoutes.request(
        `/packs/install-approvals/${apprJson.approval.approvalId}/approve`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({}),
        },
        LOOPBACK,
      );

      const commitRes = await actorRoutes.request(
        "/packs/commit",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            intentId: prevJson.preview.intentId,
            previewSha256: prevJson.preview.previewSha256,
            approvalId: apprJson.approval.approvalId,
            policyEpoch: 1,
            files: prevJson.files,
          }),
        },
        LOOPBACK,
      );
      expect(commitRes.status).toBe(200);
      return ((await commitRes.json()) as { botId: string }).botId;
    };

    const firstChatBot = await installTemplate("pr_review", "owner-fc");
    const firstChatDetail = (await (
      await routes.request(`/${firstChatBot}`, {}, LOOPBACK)
    ).json()) as {
      routines: unknown[];
    };
    expect(firstChatDetail.routines).toHaveLength(0);

    const botA = await installTemplate("unreviewed_agent_work", "owner-a");
    const botB = await installTemplate("unreviewed_agent_work", "owner-b");
    expect(botA).not.toBe(botB);

    const detailA = (await (await routes.request(`/${botA}`, {}, LOOPBACK)).json()) as {
      bot: { autonomyLevel: number; bindingId: string | null };
      capabilities: unknown[];
      routines: Array<{ routineId: string; state: string; watchDisabled: boolean }>;
    };
    expect(detailA.bot.autonomyLevel).toBe(0);
    expect(detailA.bot.bindingId).toBeNull();
    expect(detailA.capabilities).toEqual([]);
    expect(detailA.routines).toHaveLength(1);
    expect(detailA.routines[0]?.routineId.startsWith(`${botA}:`)).toBe(true);
    expect(detailA.routines[0]?.watchDisabled).toBe(true);

    const routine0 = detailA.routines[0];
    expect(routine0).toBeDefined();
    if (!routine0) return;

    const dryRes = await routes.request(
      `/${botA}/routines/${encodeURIComponent(routine0.routineId)}/run`,
      { method: "POST" },
      LOOPBACK,
    );
    expect(dryRes.status).toBe(201);
    const dryBody = (await dryRes.json()) as {
      ok: boolean;
      routineRemainedPaused: boolean;
      externalWritesAttempted: number;
      state: string;
    };
    expect(dryBody.ok).toBe(true);
    expect(dryBody.routineRemainedPaused).toBe(true);
    expect(dryBody.externalWritesAttempted).toBe(0);
    expect(dryBody.state).toBe("NEEDS_YOU");

    const cursorAfter = db
      .prepare("SELECT watch_disabled FROM bot_watch_cursors WHERE bot_id = ?")
      .get(botA) as { watch_disabled: number };
    expect(cursorAfter.watch_disabled).toBe(1);

    const boardRes = await routes.request("/board?limit=10", {}, LOOPBACK);
    expect(boardRes.status).toBe(200);
    const board = (await boardRes.json()) as {
      needsYouCount: number;
      rows: Array<{ truth: string; bucket: string; done?: unknown }>;
    };
    expect(board.needsYouCount).toBe(1);
    expect(board.rows[0]?.truth).toBe("bot");
    expect("done" in (board.rows[0] ?? {})).toBe(false);
  });

  it("Board snapshot merges af_delegations and bot_runs with discriminated truth union and cursor pagination", async () => {
    const db = createTestBotDb();
    const store = new BotStore(db, { skipSchemaInit: true });
    const bot = store.createBot({
      botId: "bot-board-1",
      slug: "board-bot",
      displayName: "보드 봇",
      kind: "specialist",
      role: "Board Tester",
      soulSha256: "a".repeat(64),
      autonomyLevel: 1,
      execTier: 1,
    });
    const runtime = new BotRunRuntime(db, {
      vault: new MemoryArtifactVault(),
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
    });
    runtime.createRun({
      runId: "run-board-1",
      botId: bot.bot.botId,
      domain: "research",
      chainId: "c1",
      rootPrincipal: "owner",
      taint: false,
      authorityCeiling: 1,
      policyEpoch: 1,
    });
    db.prepare(
      `INSERT INTO af_delegations (delegation_id, bot_id, step_id, repo_id, af_run_id, status, observed_at)
       VALUES (?, ?, ?, ?, ?, ?, ?)`,
    ).run("del-1", bot.bot.botId, "step-1", "repo-core", "af-run-1", "WORKING", Date.now());

    const routes = buildRoutes(db);
    const res = await routes.request("/board?limit=1", {}, LOOPBACK);
    expect(res.status).toBe(200);
    const page1 = (await res.json()) as {
      workingCount: number;
      rows: Array<{ truth: "af" | "bot"; rowId: string; done?: unknown }>;
      nextCursor: string | null;
    };
    expect(page1.workingCount).toBe(1);
    expect(page1.rows).toHaveLength(1);
    expect(page1.nextCursor).not.toBeNull();
    expect("done" in (page1.rows[0] ?? {})).toBe(false);

    const res2 = await routes.request(
      `/board?limit=5&cursor=${encodeURIComponent(page1.nextCursor ?? "")}`,
      {},
      LOOPBACK,
    );
    expect(res2.status).toBe(200);
    const page2 = (await res2.json()) as { rows: Array<{ truth: "af" | "bot"; rowId: string }> };
    expect(page2.rows).toHaveLength(1);
    expect(new Set([page1.rows[0]?.truth, page2.rows[0]?.truth])).toEqual(new Set(["af", "bot"]));
  });
});
