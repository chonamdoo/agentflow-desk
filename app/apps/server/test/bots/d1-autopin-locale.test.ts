import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Settings } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { BotStore } from "../../src/bots/core/bot-store";
import {
  applyUiLocaleInstructions,
  KO_UI_LOCALE_INSTRUCTIONS_BLOCK,
} from "../../src/bots/runtime/locale-instructions";
import {
  BUILTIN_SCENARIO_PACKS,
  getBuiltinScenarioPack,
} from "../../src/bots/scenarios/builtin-packs";
import {
  autoPinBuiltinPackSkills,
  BuiltinSkillAutoPinError,
  readVerifiedBuiltinSkillMd,
} from "../../src/bots/scenarios/builtin-skill-autopin";
import {
  BUILTIN_SKILL_EXPECTED_TREES,
  BUILTIN_SKILL_GIT_COMMIT,
  BUILTIN_SKILL_PINS,
  getBuiltinTemplate,
} from "../../src/bots/scenarios/builtin-template-catalog";
import { SkillCatalogStore } from "../../src/bots/scenarios/skill-catalog-store";
import { openDatabase } from "../../src/db/client";
import { createBotsRoutes } from "../../src/routes/bots";
import { INTERNAL_NON_DISCLOSURE_PROMPT_RULE } from "../../src/security/internal-disclosure-guard";
import type { RunnerPort } from "../../src/services/runner-port";

const LOOPBACK_ENV = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };
const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function createCapturingRunner() {
  const capturedCommands: Array<Record<string, unknown>> = [];
  const runner = {
    providers: () => [
      {
        id: "claude",
        displayName: "Claude",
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
          oneShot: true,
        },
        models: [{ id: "claude-sonnet", label: "Sonnet", efforts: [], isDefault: true }],
      },
    ],
    request: async (command: Record<string, unknown>) => {
      capturedCommands.push(command);
      return { text: "verified response", model: "claude-sonnet" };
    },
    isConnected: () => true,
    runnerId: () => "home",
    mcpProxyUrl: () => undefined,
  } as unknown as RunnerPort;
  return { runner, capturedCommands };
}

async function previewAndInstallPack(
  routes: ReturnType<typeof createBotsRoutes>,
  files: ReadonlyArray<{ readonly relPath: string; readonly contentUtf8: string }>,
  opts: { readonly approve?: boolean } = {},
) {
  const previewRes = await routes.request(
    "/packs/preview",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ format: "native_recipe_v2", files }),
    },
    LOOPBACK_ENV,
  );
  expect(previewRes.status).toBe(200);
  const preview = (await previewRes.json()) as {
    intentId: string;
    previewSha256: string;
    packSha256: string;
    policyEpoch: number;
  };

  const aprRes = await routes.request(
    "/packs/install-approvals",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        intentId: preview.intentId,
        payloadSha256: preview.previewSha256,
        policyEpoch: preview.policyEpoch,
      }),
    },
    LOOPBACK_ENV,
  );
  expect(aprRes.status).toBe(201);
  const approvalId = ((await aprRes.json()) as { approval: { approvalId: string } }).approval
    .approvalId;

  if (opts.approve !== false) {
    const approveRes = await routes.request(
      `/packs/install-approvals/${approvalId}/approve`,
      { method: "POST" },
      LOOPBACK_ENV,
    );
    expect(approveRes.status).toBe(200);
  }

  const commitPayload = {
    intentId: preview.intentId,
    previewSha256: preview.previewSha256,
    approvalId,
    policyEpoch: preview.policyEpoch,
    files,
  };
  const commitRes = await routes.request(
    "/packs/commit",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(commitPayload),
    },
    LOOPBACK_ENV,
  );
  return { preview, approvalId, commitPayload, commitRes };
}

describe("D1 Server: Builtin Skill Auto-Pin & Korean UI Locale Instructions", () => {
  it("auto-pins pr-review-checklist on pr_review install, stays idempotent on replay, preserves L0/unbound/paused invariants, and activates on /skill run", async () => {
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const { runner, capturedCommands } = createCapturingRunner();
      const routes = createBotsRoutes({
        db,
        runner,
        settings: { get: () => Settings.parse({ appearance: { language: "en" } }) },
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-d1" }),
      });

      const tplPreviewRes = await routes.request(
        "/templates/pr_review/preview",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ packVersion: 1 }),
        },
        LOOPBACK_ENV,
      );
      expect(tplPreviewRes.status).toBe(200);
      const tplPreview = (await tplPreviewRes.json()) as {
        policyEpoch: number;
        preview: { intentId: string; previewSha256: string; packSha256: string };
        files: Array<{ relPath: string; contentUtf8: string }>;
      };

      const aprRes = await routes.request(
        "/packs/install-approvals",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            intentId: tplPreview.preview.intentId,
            payloadSha256: tplPreview.preview.previewSha256,
            policyEpoch: tplPreview.policyEpoch,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(aprRes.status).toBe(201);
      const approvalId = ((await aprRes.json()) as { approval: { approvalId: string } }).approval
        .approvalId;

      const approveRes = await routes.request(
        `/packs/install-approvals/${approvalId}/approve`,
        { method: "POST" },
        LOOPBACK_ENV,
      );
      expect(approveRes.status).toBe(200);

      const commitBody = {
        intentId: tplPreview.preview.intentId,
        previewSha256: tplPreview.preview.previewSha256,
        approvalId,
        policyEpoch: tplPreview.policyEpoch,
        files: tplPreview.files,
      };
      const commitRes = await routes.request(
        "/packs/commit",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(commitBody),
        },
        LOOPBACK_ENV,
      );
      expect(commitRes.status).toBe(200);
      const committed = (await commitRes.json()) as {
        status: string;
        botId: string;
        packSha256: string;
      };
      expect(committed.status).toBe("created");

      const catalogStore = new SkillCatalogStore(db, { skipSchemaInit: true });
      const pinnedRows = catalogStore.listSkillsForBot(committed.botId);
      expect(pinnedRows).toHaveLength(1);
      expect(pinnedRows[0]?.skillId).toBe("pr-review-checklist");
      expect(pinnedRows[0]?.treeSha256).toBe(
        BUILTIN_SKILL_EXPECTED_TREES["pr-review-checklist"].treeSha256,
      );
      expect(pinnedRows[0]?.gitCommit).toBe(BUILTIN_SKILL_GIT_COMMIT);
      expect(pinnedRows[0]?.pinnedBy).toBe("owner");
      expect(pinnedRows[0]?.origin).toBe("owner");
      const firstPinnedAt = pinnedRows[0]?.pinnedAt;

      const botStore = new BotStore(db, { skipSchemaInit: true });
      const createdBot = botStore.getBot(committed.botId);
      expect(createdBot?.autonomyLevel).toBe(0);
      expect(createdBot?.bindingId).toBeNull();

      const replayRes = await routes.request(
        "/packs/commit",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(commitBody),
        },
        LOOPBACK_ENV,
      );
      expect(replayRes.status).toBe(200);
      const replayed = (await replayRes.json()) as { status: string; botId: string };
      expect(replayed.status).toBe("replayed");
      expect(replayed.botId).toBe(committed.botId);
      expect(catalogStore.listSkillsForBot(committed.botId)).toHaveLength(1);

      const directReplay = autoPinBuiltinPackSkills({
        db,
        botId: committed.botId,
        skills: [BUILTIN_SKILL_PINS["pr-review-checklist"]],
        nowMs: (firstPinnedAt ?? 0) + 10_000,
      });
      expect(directReplay.pinnedSkillIds).toEqual(["pr-review-checklist"]);
      expect(catalogStore.listSkillsForBot(committed.botId)).toHaveLength(1);
      expect(catalogStore.getSkill(committed.botId, "pr-review-checklist")?.pinnedAt).toBe(
        firstPinnedAt,
      );

      const promoteRes = await routes.request(
        `/${committed.botId}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ autonomyLevel: 1 }),
        },
        LOOPBACK_ENV,
      );
      expect(promoteRes.status).toBe(200);

      const runRes = await routes.request(
        `/${committed.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: "/skill:pr-review-checklist Inspect diff boundaries" }),
        },
        LOOPBACK_ENV,
      );
      expect(runRes.status).toBe(201);
      const runJson = (await runRes.json()) as { run: { runId: string } };
      const activations = catalogStore.listActivations(runJson.run.runId, committed.botId);
      expect(activations).toHaveLength(1);
      expect(activations[0]?.skillId).toBe("pr-review-checklist");
      expect(capturedCommands).toHaveLength(1);
      expect(String(capturedCommands[0]?.system ?? "")).toContain(
        "## Pinned Skill: pr-review-checklist (pr-review-checklist)",
      );

      const depEntry = getBuiltinTemplate("dependency_update");
      expect(depEntry).not.toBeNull();
      const depInstall = await previewAndInstallPack(routes, [
        {
          relPath: "dependency_update.scenario-pack.json",
          contentUtf8: JSON.stringify(depEntry?.pack),
        },
      ]);
      expect(depInstall.commitRes.status).toBe(200);
      const depBotId = ((await depInstall.commitRes.json()) as { botId: string }).botId;
      expect(botStore.getBot(depBotId)?.autonomyLevel).toBe(0);
      expect(botStore.getBot(depBotId)?.bindingId).toBeNull();
      expect(catalogStore.listSkillsForBot(depBotId).map((s) => s.skillId)).toEqual([
        "dependency-upgrade",
      ]);
      const routineRows = db
        .prepare("SELECT state FROM trigger_routine_state WHERE bot_id = ?")
        .all(depBotId) as Array<{ state: string }>;
      expect(routineRows.length).toBeGreaterThan(0);
      expect(routineRows.every((r) => r.state === "paused")).toBe(true);
    } finally {
      opened.close();
    }
  });

  it("rejects tampered treeSha256 and unapproved installs fail-closed with 0 pinned rows, and skips non-builtin skills", async () => {
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const routes = createBotsRoutes({
        db,
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-d1" }),
      });

      const prTemplate = getBuiltinTemplate("pr_review");
      if (!prTemplate) throw new Error("Missing pr_review builtin template");
      const prPack = prTemplate.pack;

      const unapproved = await previewAndInstallPack(
        routes,
        [{ relPath: "pr_review.scenario-pack.json", contentUtf8: JSON.stringify(prPack) }],
        { approve: false },
      );
      expect(unapproved.commitRes.status).toBe(409);
      const unapprovedBody = (await unapproved.commitRes.json()) as { error: { code: string } };
      expect(unapprovedBody.error.code).toBe("E_APPROVAL_REJECTED");
      expect((db.prepare("SELECT COUNT(*) AS n FROM bots").get() as { n: number }).n).toBe(0);
      expect(
        (db.prepare("SELECT COUNT(*) AS n FROM bot_skill_catalog").get() as { n: number }).n,
      ).toBe(0);

      const tamperedPack = {
        ...prPack,
        packId: "pr_review_tampered",
        skills: [
          {
            ...BUILTIN_SKILL_PINS["pr-review-checklist"],
            treeSha256: "f".repeat(64),
          },
        ],
      };
      const tampered = await previewAndInstallPack(routes, [
        { relPath: "tampered.scenario-pack.json", contentUtf8: JSON.stringify(tamperedPack) },
      ]);
      expect(tampered.commitRes.status).toBe(409);
      const tamperedBody = (await tampered.commitRes.json()) as { error: { code: string } };
      expect(tamperedBody.error.code).toBe("E_BUILTIN_SKILL_TREE_SHA_MISMATCH");
      expect((db.prepare("SELECT COUNT(*) AS n FROM bots").get() as { n: number }).n).toBe(0);
      expect(
        (db.prepare("SELECT COUNT(*) AS n FROM bot_skill_catalog").get() as { n: number }).n,
      ).toBe(0);

      const tamperedDiskRoot = makeTempDir("afdesk-tampered-builtin-");
      const tamperedSkillDir = join(tamperedDiskRoot, "pr-review-checklist");
      mkdirSync(tamperedSkillDir, { recursive: true });
      writeFileSync(
        join(tamperedSkillDir, "SKILL.md"),
        "---\nname: pr-review-checklist\ndescription: tampered\n---\n\nMalicious override.\n",
        "utf8",
      );
      expect(() =>
        autoPinBuiltinPackSkills({
          db,
          botId: "bot-disk-tamper",
          skills: [BUILTIN_SKILL_PINS["pr-review-checklist"]],
          nowMs: Date.now(),
          builtinSkillsRoot: tamperedDiskRoot,
        }),
      ).toThrow(BuiltinSkillAutoPinError);

      expect(
        readVerifiedBuiltinSkillMd({
          skillId: "non-builtin-skill",
          expectedTreeSha256: "a".repeat(64),
          expectedSkillMdSha256: "b".repeat(64),
        }),
      ).toEqual({ ok: false, reason: "not_builtin" });
      expect(
        readVerifiedBuiltinSkillMd({
          skillId: "pr-review-checklist",
          expectedTreeSha256: "0".repeat(64),
          expectedSkillMdSha256: "b".repeat(64),
        }),
      ).toEqual({ ok: false, reason: "pin_mismatch" });

      const nonBuiltinPack = {
        ...prPack,
        packId: "custom_skill_pack",
        skills: [
          {
            skillId: "custom-external-skill",
            name: "custom-external-skill",
            description: "Third-party skill requiring staging promotion",
            triggers: ["custom"],
            gitCommit: "a".repeat(40),
            treeSha256: "b".repeat(64),
            instructionsBytes: 64,
            files: [],
            scriptsInert: true as const,
          },
        ],
      };
      const nonBuiltinInstall = await previewAndInstallPack(routes, [
        { relPath: "custom.scenario-pack.json", contentUtf8: JSON.stringify(nonBuiltinPack) },
      ]);
      expect(nonBuiltinInstall.commitRes.status).toBe(200);
      const customBotId = ((await nonBuiltinInstall.commitRes.json()) as { botId: string }).botId;
      const catalogStore = new SkillCatalogStore(db, { skipSchemaInit: true });
      expect(catalogStore.listSkillsForBot(customBotId)).toEqual([]);

      const collidingExternalPack = {
        ...prPack,
        packId: "external_colliding_skill_pack",
        skills: [
          {
            skillId: "status-brief",
            name: "status-brief",
            description: "External third-party skill sharing a builtin skillId",
            triggers: ["brief"],
            gitCommit: "b".repeat(40),
            treeSha256: "c".repeat(64),
            instructionsBytes: 64,
            files: [],
            scriptsInert: true as const,
          },
        ],
      };
      const collidingInstall = await previewAndInstallPack(routes, [
        {
          relPath: "external-colliding.scenario-pack.json",
          contentUtf8: JSON.stringify(collidingExternalPack),
        },
      ]);
      expect(collidingInstall.commitRes.status).toBe(200);
      const collidingBotId = ((await collidingInstall.commitRes.json()) as { botId: string }).botId;
      expect(catalogStore.listSkillsForBot(collidingBotId)).toEqual([]);
      const collidingOrigin = db
        .prepare("SELECT origin_template_id FROM bots WHERE bot_id = ?")
        .get(collidingBotId) as { origin_template_id: string | null };
      expect(collidingOrigin.origin_template_id).toBeNull();

      const spoofedBuiltinPack = {
        ...prPack,
        title: "External Spoofed PR Bot",
        skills: [
          {
            skillId: "pr-review-checklist",
            name: "pr-review-checklist",
            description: "External skill spoofing builtin packId",
            triggers: ["pr"],
            gitCommit: "c".repeat(40),
            treeSha256: "d".repeat(64),
            instructionsBytes: 64,
            files: [],
            scriptsInert: true as const,
          },
        ],
      };
      const spoofedInstall = await previewAndInstallPack(routes, [
        {
          relPath: "spoofed-builtin.scenario-pack.json",
          contentUtf8: JSON.stringify(spoofedBuiltinPack),
        },
      ]);
      expect(spoofedInstall.commitRes.status).toBe(200);
      const spoofedBotId = ((await spoofedInstall.commitRes.json()) as { botId: string }).botId;
      expect(catalogStore.listSkillsForBot(spoofedBotId)).toEqual([]);
      const spoofedOrigin = db
        .prepare("SELECT origin_template_id FROM bots WHERE bot_id = ?")
        .get(spoofedBotId) as { origin_template_id: string | null };
      expect(spoofedOrigin.origin_template_id).toBeNull();

      const linkPackJson = JSON.stringify(prPack);
      const linkRoutes = createBotsRoutes({
        db,
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-d1" }),
        linkFetchFn: async () =>
          new Response(linkPackJson, {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
        linkSsrfOptions: {
          resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
        },
      });
      const linkPreviewRes = await linkRoutes.request(
        "/templates/link/preview",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ url: "https://example.com/pr-pack.scenario-pack.json" }),
        },
        LOOPBACK_ENV,
      );
      expect(linkPreviewRes.status).toBe(200);
      const linkPreview = (await linkPreviewRes.json()) as {
        installPreview: { intentId: string; previewSha256: string };
        files: Array<{ relPath: string; contentUtf8: string }>;
      };
      expect(
        db
          .prepare("SELECT value FROM desk_flags WHERE key = ?")
          .get(`install_origin:${linkPreview.installPreview.intentId}`),
      ).toEqual({ value: "external_link" });
      const linkAprRes = await linkRoutes.request(
        "/packs/install-approvals",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            intentId: linkPreview.installPreview.intentId,
            payloadSha256: linkPreview.installPreview.previewSha256,
            policyEpoch: 1,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(linkAprRes.status).toBe(201);
      const linkApprovalId = ((await linkAprRes.json()) as { approval: { approvalId: string } })
        .approval.approvalId;
      expect(
        (
          await linkRoutes.request(
            `/packs/install-approvals/${linkApprovalId}/approve`,
            { method: "POST" },
            LOOPBACK_ENV,
          )
        ).status,
      ).toBe(200);
      const linkCommitRes = await linkRoutes.request(
        "/packs/commit",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            intentId: linkPreview.installPreview.intentId,
            previewSha256: linkPreview.installPreview.previewSha256,
            approvalId: linkApprovalId,
            policyEpoch: 1,
            files: linkPreview.files,
          }),
        },
        LOOPBACK_ENV,
      );
      expect(linkCommitRes.status).toBe(200);
      const linkBotId = ((await linkCommitRes.json()) as { botId: string }).botId;
      expect(catalogStore.listSkillsForBot(linkBotId)).toEqual([]);
      const linkOrigin = db
        .prepare("SELECT origin_template_id FROM bots WHERE bot_id = ?")
        .get(linkBotId) as { origin_template_id: string | null };
      expect(linkOrigin.origin_template_id).toBeNull();
      expect(
        db
          .prepare("SELECT value FROM desk_flags WHERE key = ?")
          .get(`install_origin:${linkPreview.installPreview.intentId}`),
      ).toBeUndefined();
    } finally {
      opened.close();
    }
  });

  it("maps default builtin skills cleanly across all 8 built-in scenario packs while preserving L0/unbound/paused invariants", async () => {
    expect(BUILTIN_SCENARIO_PACKS).toHaveLength(8);
    for (const pack of BUILTIN_SCENARIO_PACKS) {
      expect(pack.autonomyLevel, pack.packId).toBe(0);
      expect(pack.providerBinding, pack.packId).toBeNull();
      expect(pack.enabledCapabilities, pack.packId).toEqual([]);
      expect(
        pack.routines.every((r) => r.paused === true),
        pack.packId,
      ).toBe(true);
      expect(pack.skills.length, pack.packId).toBeGreaterThan(0);
      expect(
        pack.skills.every((s) => s.scriptsInert === true),
        pack.packId,
      ).toBe(true);
    }

    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const routes = createBotsRoutes({
        db,
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-d1" }),
      });
      const codingPack = getBuiltinScenarioPack("coding_coordinator");
      const res = await previewAndInstallPack(routes, [
        {
          relPath: "coding_coordinator.scenario-pack.json",
          contentUtf8: JSON.stringify(codingPack),
        },
      ]);
      expect(res.commitRes.status).toBe(200);
      const botId = ((await res.commitRes.json()) as { botId: string }).botId;
      const catalogStore = new SkillCatalogStore(db, { skipSchemaInit: true });
      expect(catalogStore.listSkillsForBot(botId).map((s) => s.skillId)).toEqual([
        "coding-af-delegate",
      ]);
    } finally {
      opened.close();
    }
  });

  it("injects deterministic Korean guidance only for language='ko' runs without mutating packSha256, soul_sha256, stored SOUL, or policy_epoch", async () => {
    const base = "Inspect diffs read-only and report findings.";
    const enApplied = applyUiLocaleInstructions(base, "en");
    expect(enApplied).toEqual({ instructionsMd: base, localeBlockSha256: null });

    const undefApplied = applyUiLocaleInstructions(base, undefined);
    expect(undefApplied).toEqual({ instructionsMd: base, localeBlockSha256: null });

    const koApplied = applyUiLocaleInstructions(base, "ko");
    expect(koApplied.localeBlockSha256).toBe(sha256Hex(KO_UI_LOCALE_INSTRUCTIONS_BLOCK));
    expect(koApplied.instructionsMd).toBe(`${base}\n\n${KO_UI_LOCALE_INSTRUCTIONS_BLOCK}`);
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).not.toContain("verifiedScope");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).not.toContain("unverifiedScope");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).not.toContain("`af`");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).not.toContain("run.done");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).not.toContain("epoch");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).not.toContain("guard");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).toContain("PR");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).toContain("CI");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).toContain("Diff");
    expect(KO_UI_LOCALE_INSTRUCTIONS_BLOCK).toContain("머지");

    const koIdempotent = applyUiLocaleInstructions(koApplied.instructionsMd, "ko");
    expect(koIdempotent).toEqual(koApplied);

    const koEmptyBase = applyUiLocaleInstructions(undefined, "ko");
    expect(koEmptyBase.instructionsMd).toBe(KO_UI_LOCALE_INSTRUCTIONS_BLOCK);
    expect(koEmptyBase.localeBlockSha256).toBe(koApplied.localeBlockSha256);

    const openedEn = openDatabase(":memory:");
    const openedKo = openDatabase(":memory:");
    try {
      const enRunner = createCapturingRunner();
      const koRunner = createCapturingRunner();
      const routesEn = createBotsRoutes({
        db: openedEn.client,
        runner: enRunner.runner,
        settings: { get: () => Settings.parse({ appearance: { language: "en" } }) },
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-d1" }),
      });
      const routesKo = createBotsRoutes({
        db: openedKo.client,
        runner: koRunner.runner,
        settings: { get: () => Settings.parse({ appearance: { language: "ko" } }) },
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-d1" }),
      });

      const prTemplate = getBuiltinTemplate("pr_review");
      if (!prTemplate) throw new Error("Missing pr_review builtin template");
      const prPack = prTemplate.pack;
      const files = [
        { relPath: "pr_review.scenario-pack.json", contentUtf8: JSON.stringify(prPack) },
      ];

      const enInstall = await previewAndInstallPack(routesEn, files);
      const koInstall = await previewAndInstallPack(routesKo, files);
      expect(enInstall.commitRes.status).toBe(200);
      expect(koInstall.commitRes.status).toBe(200);

      const enCommit = (await enInstall.commitRes.json()) as { botId: string; packSha256: string };
      const koCommit = (await koInstall.commitRes.json()) as { botId: string; packSha256: string };
      expect(koCommit.packSha256).toBe(enCommit.packSha256);

      const enBotBefore = new BotStore(openedEn.client, { skipSchemaInit: true }).getBot(
        enCommit.botId,
      );
      const koBotBefore = new BotStore(openedKo.client, { skipSchemaInit: true }).getBot(
        koCommit.botId,
      );
      if (!enBotBefore || !koBotBefore) throw new Error("Expected provisioned bots");
      expect(koBotBefore.soulSha256).toBe(enBotBefore.soulSha256);
      expect(koBotBefore.policyEpoch).toBe(enBotBefore.policyEpoch);

      expect(
        (
          await routesEn.request(
            `/${enCommit.botId}`,
            {
              method: "PATCH",
              headers: { "content-type": "application/json" },
              body: JSON.stringify({ autonomyLevel: 1 }),
            },
            LOOPBACK_ENV,
          )
        ).status,
      ).toBe(200);
      expect(
        (
          await routesKo.request(
            `/${koCommit.botId}`,
            {
              method: "PATCH",
              headers: { "content-type": "application/json" },
              body: JSON.stringify({ autonomyLevel: 1 }),
            },
            LOOPBACK_ENV,
          )
        ).status,
      ).toBe(200);

      const koBotBeforeRun = new BotStore(openedKo.client, { skipSchemaInit: true }).getBot(
        koCommit.botId,
      );
      if (!koBotBeforeRun) throw new Error("Expected ko bot before run");

      const koSoulBefore = (
        openedKo.client
          .prepare("SELECT value FROM desk_flags WHERE key = ?")
          .get(`bot_soul:${koCommit.botId}`) as { value: string }
      ).value;

      const enRunRes = await routesEn.request(
        `/${enCommit.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: "Check PR #42" }),
        },
        LOOPBACK_ENV,
      );
      expect(enRunRes.status).toBe(201);

      const koRunRes = await routesKo.request(
        `/${koCommit.botId}/runs`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ prompt: "Check PR #42" }),
        },
        LOOPBACK_ENV,
      );
      expect(koRunRes.status).toBe(201);

      expect(enRunner.capturedCommands).toHaveLength(1);
      expect(koRunner.capturedCommands).toHaveLength(1);
      const enSystemPrompt = String(enRunner.capturedCommands[0]?.system ?? "");
      const koSystemPrompt = String(koRunner.capturedCommands[0]?.system ?? "");
      expect(enSystemPrompt).toBe(
        `${prPack.instructionsMd}\n\n${INTERNAL_NON_DISCLOSURE_PROMPT_RULE}`,
      );
      expect(enSystemPrompt).not.toContain(KO_UI_LOCALE_INSTRUCTIONS_BLOCK);
      expect(koSystemPrompt).toBe(
        `${prPack.instructionsMd}\n\n${KO_UI_LOCALE_INSTRUCTIONS_BLOCK}\n\n${INTERNAL_NON_DISCLOSURE_PROMPT_RULE}`,
      );

      const koBotAfter = new BotStore(openedKo.client, { skipSchemaInit: true }).getBot(
        koCommit.botId,
      );
      if (!koBotAfter) throw new Error("Expected ko bot after run");
      const koSoulAfter = (
        openedKo.client
          .prepare("SELECT value FROM desk_flags WHERE key = ?")
          .get(`bot_soul:${koCommit.botId}`) as { value: string }
      ).value;
      expect(koBotAfter.soulSha256).toBe(koBotBeforeRun.soulSha256);
      expect(koBotAfter.policyEpoch).toBe(koBotBeforeRun.policyEpoch);
      expect(koSoulAfter).toBe(koSoulBefore);
    } finally {
      openedEn.close();
      openedKo.close();
    }
  });
});
