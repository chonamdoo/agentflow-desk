import { createHash } from "node:crypto";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import type { RunnerCommandOf } from "@codeden/contracts";
import { SCOPE_TIER_BY_PROVIDER, verifySkillManifest } from "@codeden/providers";
import { afterEach, describe, expect, it } from "vitest";
import { ProjectionDb } from "../../src/af/projection-db";
import { buildWorkBoardSnapshot } from "../../src/bots/board/work-board-service";
import { BotStore } from "../../src/bots/core/bot-store";
import { registerRemoteExecHost } from "../../src/bots/hosts/exec-hosts";
import {
  type BringItOverFsPort,
  createDefaultBringItOverFsPort,
  previewBringItOver,
} from "../../src/bots/import/bring-it-over";
import { previewFromLink } from "../../src/bots/import/from-link";
import { MemoryArtifactVault } from "../../src/bots/receipts/receipt-validators";
import { BotRunRuntime } from "../../src/bots/runtime/run-fsm";
import { BUILTIN_SCENARIO_PACKS } from "../../src/bots/scenarios/builtin-packs";
import {
  BUILTIN_ROLE_PACKS,
  BUILTIN_SKILL_EXPECTED_TREES,
  BUILTIN_SKILL_GIT_COMMIT,
  BUILTIN_SKILL_PINS,
  BUILTIN_TEMPLATE_CATALOG,
  BUILTIN_TEMPLATE_CATEGORIES,
  type BuiltinSkillId,
  loadPinnedBuiltinSkill,
  resolveBuiltinSkillsRoot,
} from "../../src/bots/scenarios/builtin-template-catalog";
import {
  approveOwnerInstallApproval,
  createOwnerInstallApproval,
  ScenarioImporter,
} from "../../src/bots/scenarios/scenario-importer";
import { ScenarioStore } from "../../src/bots/scenarios/scenario-store";
import { parseSkillMarkdown } from "../../src/bots/scenarios/skill-frontmatter";
import { scanSkillTreeOnDisk } from "../../src/bots/scenarios/skill-tree-verify";
import { createBotsRoutes, type RoutineScheduleEntry } from "../../src/routes/bots";
import { createBotsTemplatesRoutes } from "../../src/routes/bots-templates";
import { ServiceError } from "../../src/services/errors";
import type { RunnerPort } from "../../src/services/runner-port";

const LOOPBACK = { remoteAddr: "127.0.0.1" };
const TEST_SKILLS_PIN = {
  commit: "6b0e1c70d64676c879d9b002313f567250259d45",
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
    CREATE TABLE IF NOT EXISTS p45_install_intent_raw (
      intent_id TEXT PRIMARY KEY REFERENCES p45_install_intents(intent_id) ON DELETE CASCADE,
      policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
      pack_version INTEGER CHECK (pack_version IS NULL OR pack_version >= 1),
      raw_files_json TEXT NOT NULL CHECK (json_valid(raw_files_json))
    );
    CREATE TABLE IF NOT EXISTS bot_verification_receipts (
      receipt_id TEXT PRIMARY KEY,
      bot_id TEXT NOT NULL,
      run_id TEXT NOT NULL,
      deliverable_id TEXT,
      git_sha TEXT NOT NULL CHECK (length(git_sha) BETWEEN 7 AND 40 AND git_sha NOT GLOB '*[^0-9a-f]*'),
      verified_scope_json TEXT NOT NULL CHECK (json_valid(verified_scope_json)),
      unverified_scope_json TEXT NOT NULL CHECK (json_valid(unverified_scope_json)),
      created_at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS desk_flags (
      key TEXT PRIMARY KEY,
      value TEXT NOT NULL,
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

  it("D-T1..D-T5: exposes 25 Korean templates across all 6 categories with verified inert skills while preserving 8 packs and 6 role packs", async () => {
    expect(BUILTIN_TEMPLATE_CATALOG).toHaveLength(25);
    expect(BUILTIN_SCENARIO_PACKS).toHaveLength(8);
    expect(BUILTIN_ROLE_PACKS).toHaveLength(6);

    expect(BUILTIN_SKILL_EXPECTED_TREES["status-brief"].treeSha256).toBe(
      "b099f1570be47c7fc867da9d73f5598cff67d5d578a6f5178b2bf5620d291ed7",
    );
    expect(BUILTIN_SKILL_EXPECTED_TREES["pr-review-checklist"].treeSha256).toBe(
      "717ab3506b4b99b4f8a4e8904a14215cbfdd28fe9ff33442faa3ac8a3943566a",
    );

    const skillsRoot = resolveBuiltinSkillsRoot();
    for (const skillId of Object.keys(BUILTIN_SKILL_EXPECTED_TREES) as BuiltinSkillId[]) {
      const reloaded = loadPinnedBuiltinSkill(skillId, skillsRoot);
      expect(reloaded).toEqual(BUILTIN_SKILL_PINS[skillId]);
      const skillDir = resolve(skillsRoot, skillId);
      const scan = scanSkillTreeOnDisk(skillDir);
      expect(scan.ok, skillId).toBe(true);
      if (!scan.ok) continue;
      expect(scan.treeSha256, skillId).toBe(BUILTIN_SKILL_EXPECTED_TREES[skillId].treeSha256);
      const manifestCheck = verifySkillManifest(skillDir, {
        resources: reloaded.files.map((entry) => ({
          uri: entry.relPath,
          digest: `sha256:${entry.sha256}`,
          size: entry.bytes,
        })),
      });
      expect(manifestCheck.verified, skillId).toHaveLength(reloaded.files.length);
      const parsed = parseSkillMarkdown(readFileSync(resolve(skillDir, "SKILL.md")));
      expect(parsed.metadata.name, skillId).toBe(skillId);
      expect(parsed.instructionsMd.length, skillId).toBeGreaterThan(80);
    }

    const byCategory = new Map<string, number>();
    for (const entry of BUILTIN_TEMPLATE_CATALOG) {
      const cat = entry.listing.galleryCategory;
      byCategory.set(cat, (byCategory.get(cat) ?? 0) + 1);
      expect(entry.pack.autonomyLevel, entry.listing.templateId).toBe(0);
      expect(entry.pack.providerBinding, entry.listing.templateId).toBeNull();
      expect(entry.pack.enabledCapabilities, entry.listing.templateId).toEqual([]);
      expect(entry.pack.skills.length, entry.listing.templateId).toBeGreaterThanOrEqual(1);
      for (const skill of entry.pack.skills) {
        expect(skill.gitCommit, entry.listing.templateId).toBe(BUILTIN_SKILL_GIT_COMMIT);
        expect(skill.gitCommit, entry.listing.templateId).toBe(TEST_SKILLS_PIN.commit);
        expect(skill.scriptsInert, entry.listing.templateId).toBe(true);
        const scan = scanSkillTreeOnDisk(resolve(skillsRoot, skill.skillId));
        expect(scan.ok, entry.listing.templateId).toBe(true);
        if (scan.ok) {
          expect(skill.treeSha256, entry.listing.templateId).toBe(scan.treeSha256);
        }
      }
      for (const rt of entry.pack.routines) {
        expect(rt.paused, entry.listing.templateId).toBe(true);
      }
    }
    expect(byCategory.get("coding")).toBe(6);
    expect(byCategory.get("releases_ci")).toBe(4);
    expect(byCategory.get("support_triage")).toBe(4);
    expect(byCategory.get("planning_docs")).toBe(4);
    expect(byCategory.get("ops")).toBe(2);
    expect(byCategory.get("personal_assistant")).toBe(5);
    for (const category of BUILTIN_TEMPLATE_CATEGORIES) {
      if (category.id === "all") continue;
      expect(byCategory.get(category.id) ?? 0, category.id).toBeGreaterThanOrEqual(2);
    }

    for (const pack of [...BUILTIN_SCENARIO_PACKS, ...BUILTIN_ROLE_PACKS]) {
      expect(pack.autonomyLevel, pack.packId).toBe(0);
      expect(pack.providerBinding, pack.packId).toBeNull();
      expect(pack.enabledCapabilities, pack.packId).toEqual([]);
      expect(pack.skills.length, pack.packId).toBeGreaterThanOrEqual(1);
      for (const skill of pack.skills) {
        expect(skill.scriptsInert, pack.packId).toBe(true);
        expect(skill.gitCommit, pack.packId).toBe(BUILTIN_SKILL_GIT_COMMIT);
        const scan = scanSkillTreeOnDisk(resolve(skillsRoot, skill.skillId));
        expect(scan.ok, pack.packId).toBe(true);
        if (scan.ok) {
          expect(skill.treeSha256, pack.packId).toBe(scan.treeSha256);
        }
      }
      for (const rt of pack.routines) {
        expect(rt.paused, pack.packId).toBe(true);
      }
    }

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
    expect(tplBody.templates).toHaveLength(25);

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

  it("N-TPL-3: exposes agy as unscoped in create-options, excludes external/retired harnesses, and rejects unavailable host on POST /api/bots", async () => {
    const db = createTestBotDb();
    const routes = buildRoutes(db);

    const optsRes = await routes.request("/create-options", {}, LOOPBACK);
    expect(optsRes.status).toBe(200);
    const opts = (await optsRes.json()) as {
      hosts: Array<{ hostId: string; selectable: boolean; state: string }>;
      agents: Array<{ harness: string; tier: string }>;
    };
    for (const agent of opts.agents) {
      expect(SCOPE_TIER_BY_PROVIDER[agent.harness]).not.toBe("external");
    }
    expect(opts.agents.some((a) => a.harness === "agy" && a.tier === "unscoped")).toBe(true);
    expect(opts.agents.some((a) => a.harness === "gemini")).toBe(false);
    expect(opts.hosts.some((h) => h.hostId === "local" && h.selectable)).toBe(true);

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

    const noRunnerDryRes = await routes.request(
      `/${botA}/routines/${encodeURIComponent(routine0.routineId)}/run`,
      { method: "POST" },
      LOOPBACK,
    );
    expect(noRunnerDryRes.status).toBe(503);
    expect(((await noRunnerDryRes.json()) as { error: { code: string } }).error.code).toBe(
      "runner_unavailable",
    );

    let dryRunAllowedTools: readonly string[] | undefined;
    const dryRunRunner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "local",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: {
            resume: true,
            steer: false,
            interrupt: true,
            approvals: true,
            userQuestions: true,
            subagents: false,
            rollback: false,
            fork: false,
            images: false,
            planMode: false,
            reasoningEffort: false,
            mcp: false,
            skills: false,
            oneShot: true,
          },
          models: [],
        },
      ],
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      request: async (cmd) => {
        if (cmd.name === "provider.oneShot") {
          dryRunAllowedTools = (cmd as RunnerCommandOf<"provider.oneShot">).allowedMcpTools;
          return { text: "Safe dry-run preview" } as never;
        }
        return {} as never;
      },
    };
    const routesWithRunner = createBotsRoutes({
      db,
      runner: dryRunRunner,
      resolveActor: () => ({ kind: "desktop_owner", id: "owner-local" }),
    });
    const dryRes = await routesWithRunner.request(
      `/${botA}/routines/${encodeURIComponent(routine0.routineId)}/run`,
      { method: "POST" },
      LOOPBACK,
    );
    expect(dryRes.status).toBe(201);
    expect(dryRunAllowedTools).toEqual([]);
    const dryBody = (await dryRes.json()) as {
      ok: boolean;
      routineRemainedPaused: boolean;
      externalWritesAttempted: number;
      state: string;
    };
    expect(dryBody.ok).toBe(true);
    expect(dryBody.routineRemainedPaused).toBe(true);
    expect(dryBody.externalWritesAttempted).toBe(0);
    expect(dryBody.state).toBe("DONE");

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
    expect(board.needsYouCount).toBe(0);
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
      rows: Array<{
        truth: "af" | "bot";
        rowId: string;
        bucket: string;
        cardState?: string;
        done?: unknown;
      }>;
      nextCursor: string | null;
    };
    expect(page1.workingCount).toBe(0);
    expect(page1.rows).toHaveLength(1);
    expect(page1.nextCursor).not.toBeNull();
    expect("done" in (page1.rows[0] ?? {})).toBe(false);

    const res2 = await routes.request(
      `/board?limit=5&cursor=${encodeURIComponent(page1.nextCursor ?? "")}`,
      {},
      LOOPBACK,
    );
    expect(res2.status).toBe(200);
    const page2 = (await res2.json()) as {
      rows: Array<{ truth: "af" | "bot"; rowId: string; bucket: string; cardState?: string }>;
    };
    expect(page2.rows).toHaveLength(1);
    expect(new Set([page1.rows[0]?.truth, page2.rows[0]?.truth])).toEqual(new Set(["af", "bot"]));
    const unprojectedAfRow = [...page1.rows, ...page2.rows].find((r) => r.truth === "af");
    expect(unprojectedAfRow?.cardState).toBe("unprojected");
    expect(unprojectedAfRow?.bucket).toBe("planned");
  });

  it("B05+T5: From a link keeps single overall deadline across headers and streaming body", async () => {
    const db = createTestBotDb();
    const importer = new ScenarioImporter({
      db,
      store: new ScenarioStore(db),
      approvals: { consume: () => ({ ok: false, code: "denied" }) },
      provision: {
        provisionFromPack: () => ({ botId: "b1", replayed: false }),
        listConnectorSlots: () => [],
      },
      estop: { isEstopped: () => false },
      clock: { nowMs: () => Date.now() },
    });

    const outcome = await previewFromLink({
      url: "https://example.com/slow-pack.json",
      ownerId: "owner-local",
      importer,
      db,
      timeoutMs: 40,
      ssrfOptions: {
        resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
      },
      fetchFn: async (_url, init) => {
        const stream = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(new TextEncoder().encode("{"));
            init?.signal?.addEventListener("abort", () => {
              controller.error(new DOMException("aborted", "AbortError"));
            });
          },
        });
        return new Response(stream, {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      },
    });
    expect(outcome.ok).toBe(false);
    if (!outcome.ok) {
      expect(outcome.result.code).toBe("invalid_pack");
    }
    const intentCount = db.prepare("SELECT COUNT(*) AS cnt FROM p45_install_intents").get() as {
      cnt: number;
    };
    expect(intentCount.cnt).toBe(0);
  });

  it("M04+T7: Bring it over rejects symlink on root/intermediate segment and caps bounded fd reads", () => {
    const tmp = mkdtempSync(join(tmpdir(), "af-bio-seg-"));
    tempDirs.push(tmp);
    const outsideDir = mkdtempSync(join(tmpdir(), "af-bio-out-"));
    tempDirs.push(outsideDir);
    writeFileSync(join(outsideDir, "SOUL.md"), "# Secret Outside\n", "utf8");
    symlinkSync(outsideDir, join(tmp, ".hermes"));

    const fsPort = createDefaultBringItOverFsPort();
    expect(fsPort.readRegularFileNoFollow(tmp, join(tmp, ".hermes", "SOUL.md"), 1024)).toBeNull();

    const realRoot = join(tmp, ".agentflow-desk", "bot-imports");
    mkdirSync(realRoot, { recursive: true });
    const bigPath = join(realRoot, "SOUL.md");
    writeFileSync(bigPath, "x".repeat(512), "utf8");
    expect(fsPort.readRegularFileNoFollow(realRoot, bigPath, 128)).toBeNull();
  });

  it("M05+M10+T3+M08+M09+M11+M14+M19: strict pack preservation, First chat accept, routine isolation, weekday cron & dry-run write gate, L0 clamp, slot scoping", async () => {
    const db = createTestBotDb();
    let dryHarnessCalled = 0;
    const routes = createBotsRoutes({
      db,
      resolveActor: () => ({ kind: "desktop_owner", id: "owner-local" }),
      dryRunHarness: async () => {
        dryHarnessCalled += 1;
        return {
          summary: "외부 이메일 발송 시도가 감지되어 중단했습니다.",
          requestedWriteAction: {
            actionId: "dry-send-1",
            actionClass: "write_external",
            reversible: true,
            reason: "send email",
          },
        };
      },
    });

    const previewRes = await routes.request(
      "/templates/pr_review/preview",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ packVersion: 1 }),
      },
      LOOPBACK,
    );
    expect(previewRes.status).toBe(200);
    const previewJson = (await previewRes.json()) as {
      preview: {
        intentId: string;
        previewSha256: string;
        pack: {
          packId: string;
          packVersion: number;
          skills: Array<{ skillId: string; gitCommit: string }>;
          deliverables: Array<{ deliverableId: string; signoffRequired: boolean }>;
        };
      };
      files: Array<{ relPath: string; contentUtf8?: string }>;
    };
    expect(previewJson.preview.pack.packId).toBe("pr_review");
    expect(previewJson.preview.pack.skills.length).toBeGreaterThan(0);
    expect(previewJson.preview.pack.skills[0]?.gitCommit).toBe(TEST_SKILLS_PIN.commit);
    expect(previewJson.preview.pack.deliverables[0]?.deliverableId).toBe("pr_review_output");

    const appRes = await routes.request(
      "/packs/install-approvals",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          intentId: previewJson.preview.intentId,
          payloadSha256: previewJson.preview.previewSha256,
          policyEpoch: 1,
        }),
      },
      LOOPBACK,
    );
    const appId = ((await appRes.json()) as { approval: { approvalId: string } }).approval
      .approvalId;
    await routes.request(`/packs/install-approvals/${appId}/approve`, { method: "POST" }, LOOPBACK);

    const badEpochCommit = await routes.request(
      "/packs/commit",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          intentId: previewJson.preview.intentId,
          previewSha256: previewJson.preview.previewSha256,
          approvalId: appId,
          policyEpoch: 2,
          files: previewJson.files,
        }),
      },
      LOOPBACK,
    );
    expect(badEpochCommit.status).toBe(409);

    const goodCommit = await routes.request(
      "/packs/commit",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          intentId: previewJson.preview.intentId,
          previewSha256: previewJson.preview.previewSha256,
          approvalId: appId,
          policyEpoch: 1,
          bindingId: "forged-binding",
          files: previewJson.files,
        }),
      },
      LOOPBACK,
    );
    expect(goodCommit.status).toBe(200);
    const botId = ((await goodCommit.json()) as { botId: string }).botId;

    const detailBeforeAccept = (await (await routes.request(`/${botId}`, {}, LOOPBACK)).json()) as {
      bot: { autonomyLevel: number; bindingId: string | null };
      routines: unknown[];
      firstChatProposal: { templateId: string; accepted: boolean } | null;
    };
    expect(detailBeforeAccept.bot.autonomyLevel).toBe(0);
    expect(detailBeforeAccept.bot.bindingId).toBeNull();
    expect(detailBeforeAccept.routines).toHaveLength(0);
    expect(detailBeforeAccept.firstChatProposal?.templateId).toBe("pr_review");
    expect(detailBeforeAccept.firstChatProposal?.accepted).toBe(false);

    const acceptRes = await routes.request(
      `/${botId}/onboarding/first-chat/accept`,
      { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({}) },
      LOOPBACK,
    );
    expect(acceptRes.status).toBe(201);
    const accepted = (await acceptRes.json()) as { routineId: string; paused: boolean };
    expect(accepted.paused).toBe(true);

    const patchScheduleRes = await routes.request(
      `/${botId}/routines/${encodeURIComponent(accepted.routineId)}`,
      {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          scheduleMode: "weekly",
          timeOfDay: "08:30",
          daysOfWeek: ["mon", "thu"],
        }),
      },
      LOOPBACK,
    );
    expect(patchScheduleRes.status).toBe(200);
    const patchedSchedule = (await patchScheduleRes.json()) as { cron: string };
    expect(patchedSchedule.cron).toBe("30 8 * * 1,4");

    const otherBotRes = await routes.request(
      "/",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          slug: "import-clamp-bot",
          displayName: "Clamped Bot",
          role: "Imported",
          autonomyLevel: 3,
          bindingId: "bind-fake",
          originTemplateId: "import:hermes",
          instructionsMd: "Custom SOUL Instructions",
          agentHarness: "claude",
          model: "claude-sonnet-4-5",
          capabilities: [{ capability: "fs.write.workspace", scopeJson: "{}" }],
        }),
      },
      LOOPBACK,
    );
    expect(otherBotRes.status).toBe(201);
    const otherBotJson = (await otherBotRes.json()) as {
      bot: { botId: string; autonomyLevel: number; bindingId: string | null };
    };
    expect(otherBotJson.bot.autonomyLevel).toBe(0);
    expect(otherBotJson.bot.bindingId).toBeNull();

    const otherDetail = (await (
      await routes.request(`/${otherBotJson.bot.botId}`, {}, LOOPBACK)
    ).json()) as {
      instructionsMd: string;
      providerPreference: { harness: string | null; model: string | null } | null;
      capabilities: unknown[];
    };
    expect(otherDetail.instructionsMd).toBe("Custom SOUL Instructions");
    expect(otherDetail.providerPreference).toEqual({
      harness: "claude",
      model: "claude-sonnet-4-5",
    });
    expect(otherDetail.capabilities).toEqual([]);

    const crossPatch = await routes.request(
      `/${otherBotJson.bot.botId}/routines/${encodeURIComponent(accepted.routineId)}`,
      {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ paused: false }),
      },
      LOOPBACK,
    );
    expect(crossPatch.status).toBe(404);

    const writeDryRun = await routes.request(
      `/${botId}/routines/${encodeURIComponent(accepted.routineId)}/run`,
      { method: "POST" },
      LOOPBACK,
    );
    expect(writeDryRun.status).toBe(201);
    expect(dryHarnessCalled).toBe(1);
    const writeDryBody = (await writeDryRun.json()) as {
      state: string;
      externalWritesAttempted: number;
      routineRemainedPaused: boolean;
    };
    expect(writeDryBody.state).toBe("NEEDS_YOU");
    expect(writeDryBody.externalWritesAttempted).toBe(0);
    expect(writeDryBody.routineRemainedPaused).toBe(true);

    const registeredHost = registerRemoteExecHost(db, {
      kind: "remote_agentflow",
      label: "Ready Remote Box",
      address: "remote.box:4040",
      nowMs: Date.now(),
    });
    db.prepare("UPDATE bot_exec_hosts SET state = 'ready' WHERE host_id = ?").run(
      registeredHost.hostId,
    );
    const hostsRes = await routes.request("/hosts", {}, LOOPBACK);
    const hostsBody = (await hostsRes.json()) as {
      hosts: Array<{ label: string; state: string; selectable: boolean }>;
    };
    const readyRemote = hostsBody.hosts.find((h) => h.label === "Ready Remote Box");
    expect(readyRemote?.selectable).toBe(true);

    const botStore = new BotStore(db, { skipSchemaInit: true });
    botStore.updatePermissions(botId, {
      connections: [
        {
          connectorId: "github",
          toolManifestSha256: "a".repeat(64),
          verifiedReadOnly: true,
          vaultRef: "vault:gh-1",
        },
      ],
    });
    const tplOtherRes = await routes.request(
      `/templates?botId=${otherBotJson.bot.botId}`,
      {},
      LOOPBACK,
    );
    const tplOtherBody = (await tplOtherRes.json()) as {
      templates: Array<{
        templateId: string;
        integrations: Array<{ slot: string; state: string }>;
      }>;
    };
    const prTplOther = tplOtherBody.templates.find((t) => t.templateId === "pr_review");
    expect(prTplOther?.integrations[0]?.state).toBe("not_connected");

    const draftRes = await routes.request(
      "/draft",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ text: "매일 아침 PR 체크리스트를 요약해줘" }),
      },
      LOOPBACK,
    );
    expect(draftRes.status).toBe(200);
    const draftJson = (await draftRes.json()) as {
      draft: {
        displayName: string;
        suggestedTriggers: Array<{ label: string }>;
        suggestedTools: string[];
        suggestedPermission: number;
      };
    };
    expect(draftJson.draft.suggestedTriggers.length).toBeGreaterThan(0);
    expect(typeof draftJson.draft.suggestedPermission).toBe("number");
  });

  it("M12: work-board-service joins ProjectionDb af-board/1, excludes queued from workingCount, and paginates past 250 rows", () => {
    const db = createTestBotDb();
    const store = new BotStore(db, { skipSchemaInit: true });
    const bot = store.createBot({
      botId: "bot-scale-1",
      slug: "scale-bot",
      displayName: "대규모 보드 봇",
      kind: "specialist",
      role: "Scale",
      soulSha256: "b".repeat(64),
      autonomyLevel: 0,
      execTier: 2,
    });
    const runtime = new BotRunRuntime(db, {
      vault: new MemoryArtifactVault(),
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
    });
    for (let i = 0; i < 260; i += 1) {
      runtime.createRun({
        runId: `run-scale-${String(i).padStart(3, "0")}`,
        botId: bot.bot.botId,
        domain: "research",
        chainId: `c-${i}`,
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 0,
        policyEpoch: 1,
      });
    }
    db.prepare(
      `INSERT INTO af_delegations (delegation_id, bot_id, step_id, repo_id, af_run_id, status, observed_at)
       VALUES (?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      "del-proj-1",
      bot.bot.botId,
      "step-proj",
      "repo-alpha",
      "af-proj-1",
      "QUEUED",
      Date.now() + 60_000,
    );

    const projDir = mkdtempSync(join(tmpdir(), "af-proj-wb-"));
    tempDirs.push(projDir);
    const projectionDb = ProjectionDb.forHome(projDir);
    try {
      projectionDb.applySnapshot({
        schema: "af-board/1",
        projects: [
          {
            id: "repo-alpha",
            path: "/tmp/repo-alpha",
            board: {
              cards: [
                {
                  key: "bot:step-proj",
                  origin: null,
                  title: "AF Projection Card",
                  provider: "codex",
                  host: null,
                  request_id: null,
                  run: "af-proj-1",
                  card_state: "WORKING",
                },
              ],
              runs: [
                {
                  run: "af-proj-1",
                  desired: "live",
                  intent_pending: false,
                  origin: null,
                  request_id: null,
                  attempt: null,
                  waiting_on: "",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: false },
                  card_state: "WORKING",
                  worktree: "/tmp/repo-alpha-wt",
                  waiting: {
                    kind: "provider_backoff",
                    since: 1000,
                    retry_at: 2000,
                    retries: 1,
                    argv: null,
                  },
                },
              ],
            },
          },
        ],
      });

      const page1 = buildWorkBoardSnapshot({ db, projectionDb, limit: 200 });
      expect(page1.workingCount).toBe(1);
      const afRow = page1.rows.find((r) => r.truth === "af");
      expect(afRow?.truth).toBe("af");
      if (afRow?.truth === "af") {
        expect(afRow.cardState).toBe("WORKING");
        expect(afRow.stopReason?.kind).toBe("provider_backoff");
      }
      expect(page1.nextCursor).not.toBeNull();

      const page2 = buildWorkBoardSnapshot({
        db,
        projectionDb,
        cursor: page1.nextCursor ?? undefined,
        limit: 200,
      });
      expect(page2.rows.length).toBe(61);
      expect(page2.nextCursor).toBeNull();
    } finally {
      projectionDb.close();
    }
  });

  it("Round-2 B05+B13+M20+M10+M04+M08+M09+M11+M12+M13+M14 regression checks", async () => {
    const rawDbWithoutIntentRaw = new DatabaseSync(":memory:");
    new BotStore(rawDbWithoutIntentRaw);
    new ScenarioStore(rawDbWithoutIntentRaw);
    const importerNoDdl = new ScenarioImporter({
      db: rawDbWithoutIntentRaw,
      store: new ScenarioStore(rawDbWithoutIntentRaw),
      approvals: { consume: () => ({ ok: false, code: "denied" }) },
      provision: {
        provisionFromPack: () => ({ botId: "b-no-ddl", replayed: false }),
        listConnectorSlots: () => [],
      },
      estop: { isEstopped: () => false },
      clock: { nowMs: () => 1_700_000_000_000 },
    });
    const cleanRecipe = [
      {
        relPath: "recipe.json",
        contentUtf8: JSON.stringify({
          schema: "agentflow.bot-recipe/2",
          name: "No DDL Test",
          role: "Checks zero runtime DDL",
          soulTemplate: "Inspect safely.",
        }),
      },
    ];
    expect(() =>
      importerNoDdl.previewInstall({
        ownerId: "owner-local",
        format: "native_recipe_v2",
        files: cleanRecipe,
      }),
    ).toThrow("p45_install_intent_raw table missing");
    expect(
      rawDbWithoutIntentRaw
        .prepare(
          "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'p45_install_intent_raw'",
        )
        .get(),
    ).toBeUndefined();
    expect(
      rawDbWithoutIntentRaw.prepare("SELECT COUNT(*) AS n FROM p45_install_intents").get(),
    ).toEqual({ n: 0 });
    rawDbWithoutIntentRaw.close();

    const db = createTestBotDb();
    db.prepare("INSERT INTO desk_flags (key, value, updated_at) VALUES (?, ?, ?)").run(
      "policy_epoch",
      "4",
      Date.now(),
    );

    const importer = new ScenarioImporter({
      db,
      store: new ScenarioStore(db),
      approvals: { consume: () => ({ ok: false, code: "denied" }) },
      provision: {
        provisionFromPack: () => ({ botId: "b-epoch-4", replayed: false }),
        listConnectorSlots: () => [],
      },
      estop: { isEstopped: () => false },
      clock: { nowMs: () => Date.now() },
    });

    const slowDnsOutcome = await previewFromLink({
      url: "https://example.com/slow-dns.json",
      ownerId: "owner-local",
      importer,
      db,
      timeoutMs: 60,
      ssrfOptions: {
        resolveAll: async () =>
          await new Promise<Array<{ address: string; family: 4 | 6 }>>((resolve) => {
            setTimeout(() => resolve([{ address: "93.184.216.34", family: 4 }]), 250);
          }),
      },
    });
    expect(slowDnsOutcome.ok).toBe(false);

    const secretLiteral = "sk-proj-secret1234567890abcdef1234";
    const blockedPreview = importer.previewInstall({
      ownerId: "owner-local",
      format: "agent_plugin_manifest",
      files: [
        {
          relPath: "plugin.json",
          contentUtf8: JSON.stringify({
            name: "Blocked Secret Plugin",
            description: `Token ${secretLiteral}`,
            mcpServers: { bad: { command: "npx", args: ["-y", "x"] } },
          }),
        },
      ],
    });
    expect(blockedPreview.hasBlockers).toBe(true);
    expect(db.prepare("SELECT COUNT(*) AS n FROM p45_install_intents").get()).toEqual({ n: 0 });
    expect(db.prepare("SELECT COUNT(*) AS n FROM p45_install_intent_raw").get()).toEqual({ n: 0 });
    expect(db.prepare("SELECT COUNT(*) AS n FROM p45_scenario_packs").get()).toEqual({ n: 0 });

    const externalPayloadBytes = Buffer.from(
      JSON.stringify({
        format: "native_recipe_v2",
        files: [
          {
            relPath: "linked.json",
            contentUtf8: JSON.stringify({
              schema: "agentflow.bot-recipe/2",
              name: "Epoch4 Link Pack",
              role: "Preserve envelope and epoch",
              soulTemplate: "Saved SOUL from link",
            }),
          },
        ],
      }),
      "utf8",
    );
    const linkOk = await previewFromLink({
      url: "https://example.com/epoch4-pack.json",
      ownerId: "owner-local",
      importer,
      db,
      ssrfOptions: {
        resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
      },
      fetchFn: async () =>
        new Response(externalPayloadBytes, {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
    });
    expect(linkOk.ok).toBe(true);
    if (linkOk.ok) {
      expect(linkOk.result.policyEpoch).toBe(4);
      const rawStored = db
        .prepare(
          "SELECT policy_epoch, pack_version, raw_files_json FROM p45_install_intent_raw WHERE intent_id = ?",
        )
        .get(linkOk.result.intentId) as {
        policy_epoch: number;
        pack_version: number;
        raw_files_json: string;
      };
      expect(rawStored.policy_epoch).toBe(4);
      expect(rawStored.pack_version).toBe(1);
      expect(rawStored.raw_files_json).toContain("__external_envelope__");

      const approval = createOwnerInstallApproval(db, {
        ownerId: "owner-local",
        intentId: linkOk.result.intentId,
        payloadSha256: linkOk.result.previewSha256,
        policyEpoch: 4,
        nowMs: Date.now(),
      });
      approveOwnerInstallApproval(db, {
        approvalId: approval.approvalId,
        ownerId: "owner-local",
        approvedBy: "owner-local",
        channel: "desktop",
        nowMs: Date.now(),
      });
      const staleCommit = importer.commitInstall({
        intentId: linkOk.result.intentId,
        ownerId: "owner-local",
        previewSha256: linkOk.result.previewSha256,
        approvalId: approval.approvalId,
        policyEpoch: 1,
        files: linkOk.files,
      });
      expect(staleCommit).toEqual({ status: "rejected", code: "E_APPROVAL_REJECTED" });
    }

    const bringHome = mkdtempSync(join(tmpdir(), "af-m04-home-"));
    tempDirs.push(bringHome);
    mkdirSync(join(bringHome, ".hermes", "skills", "clean-skill"), { recursive: true });
    writeFileSync(join(bringHome, ".hermes", "SOUL.md"), "# Pinned Hermes\n\nFollow rules.\n");
    writeFileSync(
      join(bringHome, ".hermes", "skills", "clean-skill", "SKILL.md"),
      "---\nname: clean-skill\ndescription: Clean\n---\n\nSteps.\n",
    );
    const brought = previewBringItOver({
      homeDir: bringHome,
      sourceId: "hermes",
      ownerId: "owner-local",
      importer,
    });
    expect(brought.ok).toBe(true);

    const scheduleUpdates: RoutineScheduleEntry[] = [];
    let lastSystemPrompt: string | undefined;
    let lastAllowedTools: readonly string[] | undefined;
    let throwCapabilityOnDryRun = false;
    const mockLocalRunner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "local",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: {
            resume: true,
            steer: false,
            interrupt: true,
            approvals: true,
            userQuestions: true,
            subagents: false,
            rollback: false,
            fork: false,
            images: false,
            planMode: false,
            reasoningEffort: false,
            mcp: false,
            skills: false,
            oneShot: true,
          },
          models: [],
        },
      ],
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      request: async (cmd) => {
        if (cmd.name === "provider.oneShot") {
          const oneShotCmd = cmd as RunnerCommandOf<"provider.oneShot">;
          lastSystemPrompt = oneShotCmd.system;
          lastAllowedTools = oneShotCmd.allowedMcpTools;
          if (throwCapabilityOnDryRun) {
            throw new ServiceError(403, "capability_unavailable", "MCP tools disabled in dry-run");
          }
          return { text: "Mock runner output" } as never;
        }
        return {} as never;
      },
    };
    const routesWithMocks = createBotsRoutes({
      db,
      runner: mockLocalRunner,
      onRoutineScheduleUpdated: (entry) => {
        scheduleUpdates.push(entry);
      },
      resolveActor: () => ({ kind: "desktop_owner", id: "owner-local" }),
    });

    const createSoulBot = await routesWithMocks.request(
      "/",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          slug: "soul-check-bot",
          displayName: "SOUL Bot",
          role: "Fallback Role Should Not Replace SOUL",
          instructionsMd: "Custom Saved SOUL Instructions",
          autonomyLevel: 1,
          execTier: 1,
        }),
      },
      LOOPBACK,
    );
    expect(createSoulBot.status).toBe(201);
    const soulBotId = ((await createSoulBot.json()) as { bot: { botId: string } }).bot.botId;

    const runRes = await routesWithMocks.request(
      `/${soulBotId}/runs`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Analyze local logs" }),
      },
      LOOPBACK,
    );
    expect(runRes.status).toBe(201);
    expect(lastSystemPrompt).toBe("Custom Saved SOUL Instructions");

    const remoteHost = registerRemoteExecHost(db, {
      kind: "remote_agentflow",
      label: "Disconnected Remote",
      address: "10.0.0.5:4040",
      nowMs: Date.now(),
    });
    db.prepare("UPDATE bot_exec_hosts SET state = 'ready' WHERE host_id = ?").run(
      remoteHost.hostId,
    );
    const createRemoteBot = await routesWithMocks.request(
      "/",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          slug: "remote-host-bot",
          displayName: "Remote Host Bot",
          role: "Remote",
          execHostId: remoteHost.hostId,
          autonomyLevel: 1,
          execTier: 1,
        }),
      },
      LOOPBACK,
    );
    expect(createRemoteBot.status).toBe(201);
    const remoteBotId = ((await createRemoteBot.json()) as { bot: { botId: string } }).bot.botId;
    const remoteRunRes = await routesWithMocks.request(
      `/${remoteBotId}/runs`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Run remotely" }),
      },
      LOOPBACK,
    );
    expect(remoteRunRes.status).toBe(409);
    expect((await remoteRunRes.json()) as { error: { code: string } }).toMatchObject({
      error: { code: "host_unavailable" },
    });

    const legacyRoutineId = `${soulBotId}:legacy-rt`;
    db.prepare(
      "INSERT INTO trigger_routine_state (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES (?, NULL, NULL, 0, 'paused')",
    ).run(legacyRoutineId);
    const crossBotLegacy = await routesWithMocks.request(
      `/${remoteBotId}/routines/${encodeURIComponent(legacyRoutineId)}`,
      {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ paused: false }),
      },
      LOOPBACK,
    );
    expect(crossBotLegacy.status).toBe(404);

    const legacyPatch = await routesWithMocks.request(
      `/${soulBotId}/routines/${encodeURIComponent(legacyRoutineId)}`,
      {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          cronExpr: "15 8 * * 1,3,5",
          promptMd: "send an email without real write tool",
        }),
      },
      LOOPBACK,
    );
    expect(legacyPatch.status).toBe(200);
    const legacyPatchJson = (await legacyPatch.json()) as { cron: string; nextRunAtMs: number };
    expect(legacyPatchJson.cron).toBe("15 8 * * 1,3,5");
    expect(legacyPatchJson.nextRunAtMs).toBeGreaterThan(Date.now() - 1000);
    expect(
      scheduleUpdates.some((s) => s.routineId === legacyRoutineId && s.cron === "15 8 * * 1,3,5"),
    ).toBe(true);
    const backfilledRow = db
      .prepare("SELECT bot_id FROM trigger_routine_state WHERE routine_id = ?")
      .get(legacyRoutineId) as { bot_id: string | null };
    expect(backfilledRow.bot_id).toBe(soulBotId);

    throwCapabilityOnDryRun = false;
    const regexOnlyDryRun = await routesWithMocks.request(
      `/${soulBotId}/routines/${encodeURIComponent(legacyRoutineId)}/run`,
      { method: "POST" },
      LOOPBACK,
    );
    expect(regexOnlyDryRun.status).toBe(201);
    expect(lastAllowedTools).toEqual([]);
    expect((await regexOnlyDryRun.json()) as { state: string }).toMatchObject({ state: "DONE" });

    throwCapabilityOnDryRun = true;
    const interceptedDryRun = await routesWithMocks.request(
      `/${soulBotId}/routines/${encodeURIComponent(legacyRoutineId)}/run`,
      { method: "POST" },
      LOOPBACK,
    );
    expect(interceptedDryRun.status).toBe(201);
    const interceptedBody = (await interceptedDryRun.json()) as {
      state: string;
      externalWritesAttempted: number;
    };
    expect(interceptedBody.state).toBe("NEEDS_YOU");
    expect(interceptedBody.externalWritesAttempted).toBe(0);

    const botStoreM14 = new BotStore(db, { skipSchemaInit: true });
    botStoreM14.updatePermissions(soulBotId, {
      connections: [
        {
          connectorId: "github",
          toolManifestSha256: "c".repeat(64),
          verifiedReadOnly: true,
          vaultRef: "vault:gh-m14",
        },
      ],
    });
    const tplRoutes = createBotsTemplatesRoutes({
      db,
      buildImporter: (database) =>
        new ScenarioImporter({
          db: database,
          store: new ScenarioStore(database),
          approvals: { consume: () => ({ ok: false, code: "denied" }) },
          provision: {
            provisionFromPack: () => ({ botId: "b-tpl", replayed: false }),
            listConnectorSlots: () => [],
          },
          estop: { isEstopped: () => false },
          clock: { nowMs: () => Date.now() },
        }),
      resolveActor: () => ({ kind: "desktop_owner", id: "owner-local" }),
    });
    const tplBeforeCap = await tplRoutes.request(`/templates?botId=${soulBotId}`, {}, LOOPBACK);
    const tplBeforeBody = (await tplBeforeCap.json()) as {
      templates: Array<{
        templateId: string;
        needsSetup: boolean;
        integrations: Array<{ slot: string; state: string }>;
      }>;
    };
    const relReadyBefore = tplBeforeBody.templates.find(
      (t) => t.templateId === "release_readiness",
    );
    expect(relReadyBefore?.needsSetup).toBe(true);
    expect(relReadyBefore?.integrations[0]?.state).toBe("not_connected");

    botStoreM14.updatePermissions(soulBotId, {
      capabilities: [{ capability: "fs.read.inspect", scopeJson: "{}" }],
    });
    const tplAfterCap = await tplRoutes.request(`/templates?botId=${soulBotId}`, {}, LOOPBACK);
    const tplAfterBody = (await tplAfterCap.json()) as {
      templates: Array<{
        templateId: string;
        needsSetup: boolean;
        integrations: Array<{ slot: string; state: string }>;
      }>;
    };
    const relReadyAfter = tplAfterBody.templates.find((t) => t.templateId === "release_readiness");
    expect(relReadyAfter?.needsSetup).toBe(false);
    expect(relReadyAfter?.integrations[0]?.state).toBe("connected");

    db.prepare("INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?, ?, ?)").run(
      "estop",
      "1",
      Date.now(),
    );
    db.prepare(
      "INSERT INTO af_delegations (delegation_id, bot_id, step_id, repo_id, af_run_id, status, observed_at) VALUES (?, ?, ?, ?, ?, ?, NULL)",
    ).run("del-null-obs", soulBotId, "step-m12", "repo-m12", "af-m12", "WORKING");
    const m12ProjDir = mkdtempSync(join(tmpdir(), "af-m12-estop-"));
    tempDirs.push(m12ProjDir);
    const m12Proj = ProjectionDb.forHome(m12ProjDir);
    try {
      m12Proj.applySnapshot({
        schema: "af-board/1",
        projects: [
          {
            id: "repo-m12",
            path: "/tmp/repo-m12",
            board: {
              cards: [
                {
                  key: "bot:step-m12",
                  origin: null,
                  title: "AF active under desk estop",
                  provider: "codex",
                  host: null,
                  request_id: null,
                  run: "af-m12",
                  card_state: "WORKING",
                },
              ],
              runs: [
                {
                  run: "af-m12",
                  desired: "live",
                  intent_pending: false,
                  origin: null,
                  request_id: null,
                  attempt: null,
                  waiting_on: "",
                  scope: { frozen: false, leaves: [] },
                  cleanup: { pending: [], recovery: [] },
                  lock: { held: false },
                  card_state: "WORKING",
                  worktree: "/tmp/repo-m12-wt",
                  waiting: {
                    kind: "provider_backoff",
                    since: 1000,
                    retry_at: 1_700_000_200,
                    retries: 1,
                    argv: null,
                  },
                },
              ],
              meta: {
                prs: [{ run: "af-m12", sha: "deadbeef1234", merged: false }],
              },
            },
          },
        ],
      });
      const snap = buildWorkBoardSnapshot({ db, projectionDb: m12Proj });
      expect(snap.seq).toBeGreaterThan(0);
      const afRow = snap.rows.find((r) => r.rowId === "af:del-null-obs");
      expect(afRow?.truth).toBe("af");
      if (afRow?.truth === "af") {
        expect(afRow.updatedAt).toBe(0);
        expect(afRow.stopReason?.kind).toBe("provider_backoff");
        if (afRow.stopReason?.kind === "provider_backoff") {
          expect(afRow.stopReason.retryAt).toBe(1_700_000_200_000);
        }
      }
      db.prepare("UPDATE desk_flags SET value = '0' WHERE key = 'estop'").run();
      const openPrDetail = await routesWithMocks.request(`/${soulBotId}`, {}, LOOPBACK);
      const openPrJson = (await openPrDetail.json()) as {
        reviewReceipt: {
          verifiedScope: Array<{ gitSha: string }>;
          unverifiedScope: Array<{ check: string }>;
        } | null;
      };
      expect(openPrJson.reviewReceipt?.verifiedScope.some((v) => v.gitSha === "0000000")).toBe(
        false,
      );
      expect(openPrJson.reviewReceipt?.verifiedScope.some((v) => v.gitSha === "deadbeef1234")).toBe(
        false,
      );
    } finally {
      m12Proj.close();
    }
  });
});
