import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

let server: E2eServer;

const auth = () => ({ authorization: `Bearer ${server.token}` });

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const b of bytes) {
    crc ^= b;
    for (let i = 0; i < 8; i += 1) {
      crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function buildStoredZip(
  entries: ReadonlyArray<{ readonly path: string; readonly content: string }>,
): Buffer {
  const localChunks: Buffer[] = [];
  const centralChunks: Buffer[] = [];
  let offset = 0;

  for (const entry of entries) {
    const nameBytes = Buffer.from(entry.path, "utf8");
    const dataBytes = Buffer.from(entry.content, "utf8");
    const crc = crc32(dataBytes);

    const localHeader = Buffer.alloc(30);
    localHeader.writeUInt32LE(0x04034b50, 0);
    localHeader.writeUInt16LE(20, 4);
    localHeader.writeUInt16LE(0, 6);
    localHeader.writeUInt16LE(0, 8);
    localHeader.writeUInt16LE(0, 10);
    localHeader.writeUInt16LE(0, 12);
    localHeader.writeUInt32LE(crc, 14);
    localHeader.writeUInt32LE(dataBytes.length, 18);
    localHeader.writeUInt32LE(dataBytes.length, 22);
    localHeader.writeUInt16LE(nameBytes.length, 26);
    localHeader.writeUInt16LE(0, 28);

    const centralHeader = Buffer.alloc(46);
    centralHeader.writeUInt32LE(0x02014b50, 0);
    centralHeader.writeUInt16LE(20, 4);
    centralHeader.writeUInt16LE(20, 6);
    centralHeader.writeUInt16LE(0, 8);
    centralHeader.writeUInt16LE(0, 10);
    centralHeader.writeUInt16LE(0, 12);
    centralHeader.writeUInt16LE(0, 14);
    centralHeader.writeUInt32LE(crc, 16);
    centralHeader.writeUInt32LE(dataBytes.length, 20);
    centralHeader.writeUInt32LE(dataBytes.length, 24);
    centralHeader.writeUInt16LE(nameBytes.length, 28);
    centralHeader.writeUInt16LE(0, 30);
    centralHeader.writeUInt16LE(0, 32);
    centralHeader.writeUInt16LE(0, 34);
    centralHeader.writeUInt16LE(0, 36);
    centralHeader.writeUInt32LE(0, 38);
    centralHeader.writeUInt32LE(offset, 42);

    localChunks.push(localHeader, nameBytes, dataBytes);
    centralChunks.push(centralHeader, nameBytes);
    offset += localHeader.length + nameBytes.length + dataBytes.length;
  }

  const centralSize = centralChunks.reduce((sum, chunk) => sum + chunk.length, 0);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralSize, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  return Buffer.concat([...localChunks, ...centralChunks, eocd]);
}

async function authenticatePage(page: Page) {
  await page.goto(server.launchUrl);
  const res = await page.request.fetch(`${server.url}/api/setup/complete`, {
    method: "POST",
    headers: auth(),
    data: {},
  });
  expect(res.status()).toBeLessThan(300);
}

async function createBot(page: Page, name: string, slug: string): Promise<string> {
  const res = await page.request.fetch(`${server.url}/api/bots`, {
    method: "POST",
    headers: auth(),
    data: {
      displayName: name,
      slug,
      role: "engineer",
      agentHarness: "claude",
      model: "offline-model",
      writeMode: "read_only",
    },
  });
  expect(res.status()).toBe(201);
  return ((await res.json()) as { bot: { botId: string } }).bot.botId;
}

async function pairDevice(
  page: Page,
  scope: "mobile:readonly" | "mobile:standard",
  deviceName: string,
): Promise<{
  readonly sessionId: string;
  readonly sessionToken: string;
  readonly baseUrl: string;
}> {
  const issueRes = await page.request.fetch(`${server.url}/api/network/mobile-pair`, {
    method: "POST",
    headers: auth(),
    data: { allowLoopback: true, scope },
  });
  expect(issueRes.status()).toBe(200);
  const issued = (await issueRes.json()) as { code: string };
  expect(issued.code).toBeTruthy();

  const exchangeRes = await page.request.fetch(`${server.url}/api/auth/pair/exchange`, {
    method: "POST",
    data: { code: issued.code, deviceName, scope },
  });
  expect(exchangeRes.status()).toBe(200);
  const exchanged = (await exchangeRes.json()) as {
    sessionId: string;
    sessionToken: string;
    scope: string;
    boundHost: string;
  };
  expect(exchanged.scope).toBe(scope);
  expect(exchanged.boundHost).toBeTruthy();
  return {
    sessionId: exchanged.sessionId,
    sessionToken: exchanged.sessionToken,
    baseUrl: `http://${exchanged.boundHost}`,
  };
}

async function ensureBotPinnedSkillsPanelOpen(page: Page) {
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  const inspector = page.getByTestId("bot-inspector");
  if (!(await inspector.isVisible())) {
    await page.getByTestId("toggle-inspector-btn").click();
  }
  await expect(inspector).toBeVisible();
  const disclosure = page.getByTestId("inspector-disclosure-skills");
  await expect(disclosure).toBeVisible();
  if ((await disclosure.getAttribute("open")) === null) {
    await disclosure.locator("summary").click();
  }
  await expect(page.getByTestId("inspector-panel-skills")).toBeVisible();
}

async function openBotPinnedSkillsPanel(page: Page, botId: string) {
  await page.goto(`${server.url}/bots/${botId}`);
  await ensureBotPinnedSkillsPanelOpen(page);
}

async function createPendingApproval(
  page: Page,
  botId: string,
  runId: string,
  stepId: string,
  prompt: string,
): Promise<{
  readonly approvalId: string;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
}> {
  const res = await page.request.fetch(`${server.url}/api/bots/${botId}/approvals`, {
    method: "POST",
    headers: auth(),
    data: {
      runId,
      stepId,
      actionClass: "write_external",
      tool: "audit-check",
      target: "repo:c32",
      prompt,
    },
  });
  expect(res.status()).toBe(201);
  return (await res.json()) as {
    approvalId: string;
    payloadSha256: string;
    policyEpoch: number;
  };
}

async function fetchApprovalStatus(
  page: Page,
  botId: string,
  approvalId: string,
): Promise<string | null> {
  const res = await page.request.fetch(`${server.url}/api/bots/${botId}/approvals`, {
    headers: auth(),
  });
  expect(res.status()).toBe(200);
  const body = (await res.json()) as {
    approvals?: Array<{ approvalId?: string; status?: string }>;
  };
  const found = (body.approvals ?? []).find((a) => a.approvalId === approvalId);
  return found?.status ?? null;
}

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

test("C32: 3-provider progressive discovery loads only selected SKILL.md, isolates project switches, and reports live sync state", async ({
  page,
}) => {
  const claudeDir = join(server.userHome, ".claude", "skills", "claude-c32-skill");
  const codexDir = join(server.userHome, ".codex", "skills", "codex-c32-skill");
  const agyDir = join(server.userHome, ".gemini", "antigravity-cli", "skills", "agy-c32-skill");
  const extraRoot = realpathSync.native(mkdtempSync(join(tmpdir(), "c32-projects-")));
  const projOneParent = join(extraRoot, "p1");
  const projTwoParent = join(extraRoot, "p2");
  mkdirSync(projOneParent, { recursive: true });
  mkdirSync(projTwoParent, { recursive: true });
  const projOneRepo = makeTempRepo(projOneParent);
  const projTwoRepo = makeTempRepo(projTwoParent);
  mkdirSync(join(projOneRepo, ".claude", "skills", "proj-one-only"), { recursive: true });
  mkdirSync(join(projTwoRepo, ".claude", "skills", "proj-two-only"), { recursive: true });
  writeFileSync(
    join(projOneRepo, ".claude", "skills", "proj-one-only", "SKILL.md"),
    "---\nname: proj-one-only\ndescription: Project one skill\n---\n\n# Project One\n",
  );
  writeFileSync(
    join(projTwoRepo, ".claude", "skills", "proj-two-only", "SKILL.md"),
    "---\nname: proj-two-only\ndescription: Project two skill\n---\n\n# Project Two\n",
  );
  mkdirSync(claudeDir, { recursive: true });
  mkdirSync(codexDir, { recursive: true });
  mkdirSync(agyDir, { recursive: true });
  writeFileSync(
    join(claudeDir, "SKILL.md"),
    "---\nname: claude-c32-skill\ndescription: Claude C32 skill\n---\n\n# Claude C32 Body\n",
  );
  writeFileSync(
    join(codexDir, "SKILL.md"),
    "---\nname: codex-c32-skill\ndescription: Codex C32 skill\n---\n\n# Codex C32 Body\n",
  );
  writeFileSync(
    join(agyDir, "SKILL.md"),
    "---\nname: agy-c32-skill\ndescription: AGY C32 skill\n---\n\n# AGY C32 Body\n",
  );

  try {
    await authenticatePage(page);

    const addProj1 = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: auth(),
      data: { name: "C32 Proj One", path: projOneRepo },
    });
    expect(addProj1.status()).toBe(201);

    const addProj2 = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: auth(),
      data: { name: "C32 Proj Two", path: projTwoRepo },
    });
    expect(addProj2.status()).toBe(201);

    const fileReadPaths: string[] = [];
    page.on("request", (req) => {
      const url = new URL(req.url());
      if (url.pathname === "/api/agent-config/file" && req.method() === "GET") {
        fileReadPaths.push(url.searchParams.get("path") ?? "");
      }
    });

    await page.goto(`${server.url}/agents?tab=skills&project=global`);
    await page.evaluate(() => {
      (window as unknown as { __c32SpaMarker?: string }).__c32SpaMarker = "alive";
    });
    await expect(
      page.locator('[data-config-path=".claude/skills/claude-c32-skill/SKILL.md"]'),
    ).toBeVisible();
    await expect(
      page.locator('[data-config-path=".codex/skills/codex-c32-skill/SKILL.md"]'),
    ).toBeVisible();
    await expect(
      page.locator('[data-config-path=".gemini/antigravity-cli/skills/agy-c32-skill/SKILL.md"]'),
    ).toBeVisible();

    expect(fileReadPaths).toHaveLength(0);

    await page.locator('[data-config-path=".claude/skills/claude-c32-skill/SKILL.md"]').click();
    await expect.poll(() => fileReadPaths.length).toBe(1);
    expect(fileReadPaths[0]).toBe(".claude/skills/claude-c32-skill/SKILL.md");

    await page.locator('[data-config-path=".codex/skills/codex-c32-skill/SKILL.md"]').click();
    await expect.poll(() => fileReadPaths.length).toBe(2);
    expect(fileReadPaths[1]).toBe(".codex/skills/codex-c32-skill/SKILL.md");

    await page
      .locator('[data-config-path=".gemini/antigravity-cli/skills/agy-c32-skill/SKILL.md"]')
      .click();
    await expect.poll(() => fileReadPaths.length).toBe(3);
    expect(fileReadPaths[2]).toBe(".gemini/antigravity-cli/skills/agy-c32-skill/SKILL.md");

    const projectCombobox = page.getByRole("combobox");
    await projectCombobox.click();
    await page.getByRole("option", { name: "C32 Proj One" }).click();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj-one-only/SKILL.md"]'),
    ).toBeVisible();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj-two-only/SKILL.md"]'),
    ).toHaveCount(0);
    await expect(
      page.getByText("Select a skill from the list to load its SKILL.md."),
    ).toBeVisible();
    expect(fileReadPaths).toHaveLength(3);

    await page.locator('[data-config-path=".claude/skills/proj-one-only/SKILL.md"]').click();
    await expect.poll(() => fileReadPaths.length).toBe(4);
    expect(fileReadPaths[3]).toBe(".claude/skills/proj-one-only/SKILL.md");

    await projectCombobox.click();
    await page.getByRole("option", { name: "C32 Proj Two" }).click();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj-two-only/SKILL.md"]'),
    ).toBeVisible();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj-one-only/SKILL.md"]'),
    ).toHaveCount(0);
    await expect(
      page.getByText("Select a skill from the list to load its SKILL.md."),
    ).toBeVisible();
    expect(fileReadPaths).toHaveLength(4);
    expect(
      await page.evaluate(
        () => (window as unknown as { __c32SpaMarker?: string }).__c32SpaMarker ?? null,
      ),
    ).toBe("alive");

    const syncStatusRes = await page.request.fetch(`${server.url}/api/skills/sync/status`, {
      headers: auth(),
    });
    const syncPanel = page.getByTestId("skills-sync-panel");
    await expect(syncPanel).toBeVisible();
    if (syncStatusRes.status() === 404) {
      await expect(page.getByTestId("skills-sync-state")).toContainText("빌드 미지원");
      await page.getByTestId("skills-sync-run-btn").click();
      await expect(page.getByTestId("skills-sync-feedback")).toContainText("feature_disabled");
    } else {
      await expect(page.getByTestId("skills-sync-state")).toContainText("disabled");
      await page.getByTestId("skills-sync-run-btn").click();
      await expect(page.getByTestId("skills-sync-feedback")).toContainText("sync_disabled");
    }
  } finally {
    rmSync(claudeDir, { recursive: true, force: true });
    rmSync(codexDir, { recursive: true, force: true });
    rmSync(agyDir, { recursive: true, force: true });
    rmSync(extraRoot, { recursive: true, force: true });
  }
});

test("C32: UI approval vs version swap/unpin/cancel rejection with control group, SPA bot-switch isolation, second-device UI & paired session revocation, and offline/retry 0 side effects", async ({
  browser,
}) => {
  const ctxOwner = await browser.newContext();
  const ctxDevice2 = await browser.newContext();
  const pageOwner = await ctxOwner.newPage();
  const pageDevice2 = await ctxDevice2.newPage();
  const pageApproval = await ctxDevice2.newPage();
  const pageApprovalSecond = await ctxOwner.newPage();

  try {
    await authenticatePage(pageOwner);
    await authenticatePage(pageDevice2);
    await authenticatePage(pageApproval);
    await authenticatePage(pageApprovalSecond);

    const botA = await createBot(pageOwner, "C32 Skills Bot A", "c32-skills-bot-a");
    const botB = await createBot(pageOwner, "C32 Skills Bot B", "c32-skills-bot-b");

    const readonlyDevice = await pairDevice(pageOwner, "mobile:readonly", "C32 Readonly Tablet");
    const standardDevice = await pairDevice(pageOwner, "mobile:standard", "C32 Paired Phone");
    const readonlyAuth = { authorization: `Bearer ${readonlyDevice.sessionToken}` };
    const standardAuth = { authorization: `Bearer ${standardDevice.sessionToken}` };

    const unpinnedExecRes = await pageOwner.request.fetch(
      `${server.url}/api/bots/${botA}/messages`,
      {
        method: "POST",
        headers: auth(),
        data: { content: "/skill:status-brief check unpinned catalog" },
      },
    );
    expect(unpinnedExecRes.status()).toBe(404);
    const unpinnedErr = (await unpinnedExecRes.json()) as {
      error?: { code?: string };
      code?: string;
    };
    expect(unpinnedErr.code ?? unpinnedErr.error?.code).toBe("skill_not_pinned");

    const zipV1 = buildStoredZip([
      {
        path: "SKILL.md",
        content:
          '---\nname: audit-check\ndescription: Audit check v1\nlicense: MIT\nmetadata:\n  version: "1.0.0"\n---\n\n# Audit Check v1\n\nInspect read-only status.\n',
      },
    ]);

    const readonlyImportRes = await pageOwner.request.fetch(
      `${readonlyDevice.baseUrl}/api/bots/${botA}/skills/import`,
      {
        method: "POST",
        headers: readonlyAuth,
        data: { zipBase64: zipV1.toString("base64"), fileName: "audit-check-v1.zip" },
      },
    );
    expect(readonlyImportRes.status()).toBe(403);

    const standardImportRes = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills/import`,
      {
        method: "POST",
        headers: standardAuth,
        data: { zipBase64: zipV1.toString("base64"), fileName: "audit-check-v1.zip" },
      },
    );
    expect(standardImportRes.status()).toBe(403);

    await openBotPinnedSkillsPanel(pageOwner, botA);
    await pageOwner.evaluate(() => {
      (window as unknown as { __c32BotSpaMarker?: string }).__c32BotSpaMarker = "alive";
    });
    await expect(pageOwner.getByTestId("bot-skills-catalog-guard-note")).toContainText(
      "카탈로그 공개만으로 실행되지 않습니다",
    );
    await expect(pageOwner.getByTestId("bot-recommended-skill-status-brief")).toBeVisible();
    await expect(pageOwner.getByTestId("bot-pinned-skills-list")).toContainText(
      "고정된 스킬이 없습니다",
    );

    let holdDelayedBotA = false;
    const delayedBotAGate: { release: (() => void) | null } = { release: null };
    const delayedBotAHit = new Promise<void>((resolve) => {
      void pageOwner.route(`**/api/bots/${botA}/skills`, async (route) => {
        if (!holdDelayedBotA || route.request().method() !== "GET") {
          await route.continue();
          return;
        }
        holdDelayedBotA = false;
        resolve();
        await new Promise<void>((done) => {
          delayedBotAGate.release = done;
        });
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({
            botId: botA,
            skills: [
              {
                botId: botA,
                skillId: "delayed-bot-a-only",
                name: "delayed-bot-a-only",
                description: "Delayed Bot A response",
                gitCommit: "",
                treeSha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                version: "0.0.1",
                origin: "owner",
                pinnedBy: "owner",
                pinnedAt: 1,
                triggers: [],
                allowedTools: [],
                instructionsBytes: 10,
              },
            ],
          }),
        });
      });
    });

    await pageOwner.getByTestId("bot-skill-id-input").fill("bot-a-draft-id");
    await pageOwner.getByTestId("bot-skill-zip-input").setInputFiles({
      name: "audit-check-v1.zip",
      mimeType: "application/zip",
      buffer: zipV1,
    });
    holdDelayedBotA = true;
    await pageOwner.getByTestId("bot-skills-refresh-btn").click();
    await delayedBotAHit;

    await pageOwner.locator(`a[href="/bots/${botB}"]`).first().click();
    await expect(pageOwner).toHaveURL(new RegExp(`/bots/${botB}$`));
    await ensureBotPinnedSkillsPanelOpen(pageOwner);
    await expect(pageOwner.getByTestId("bot-skill-id-input")).toHaveValue("");
    await expect(pageOwner.getByTestId("bot-skill-import-submit")).toBeDisabled();

    delayedBotAGate.release?.();
    await pageOwner.waitForTimeout(100);
    await expect(pageOwner.getByTestId("bot-pinned-skills-list")).toContainText(
      "고정된 스킬이 없습니다",
    );
    await expect(pageOwner.getByTestId("bot-pinned-skill-delayed-bot-a-only")).toHaveCount(0);
    expect(
      await pageOwner.evaluate(
        () => (window as unknown as { __c32BotSpaMarker?: string }).__c32BotSpaMarker ?? null,
      ),
    ).toBe("alive");

    await pageOwner.unroute(`**/api/bots/${botA}/skills`);
    await pageOwner.locator(`a[href="/bots/${botA}"]`).first().click();
    await expect(pageOwner).toHaveURL(new RegExp(`/bots/${botA}$`));
    await ensureBotPinnedSkillsPanelOpen(pageOwner);

    await openBotPinnedSkillsPanel(pageDevice2, botA);
    await expect(pageDevice2.getByTestId("bot-pinned-skills-list")).toContainText(
      "고정된 스킬이 없습니다",
    );

    await pageOwner.getByTestId("bot-skill-zip-input").setInputFiles({
      name: "audit-check-v1.zip",
      mimeType: "application/zip",
      buffer: zipV1,
    });
    await pageOwner.getByTestId("bot-skill-import-submit").click();
    await expect(pageOwner.getByTestId("bot-pinned-skill-audit-check")).toBeVisible();
    const metaV1 = await pageOwner.getByTestId("bot-pinned-skill-meta-audit-check").textContent();
    expect(metaV1).toContain("v1.0.0");

    await pageDevice2.getByTestId("bot-skills-refresh-btn").click();
    await expect(pageDevice2.getByTestId("bot-pinned-skill-audit-check")).toBeVisible();
    await expect(pageDevice2.getByTestId("bot-pinned-skill-meta-audit-check")).toContainText(
      "v1.0.0",
    );

    const pairedReadV1 = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills`,
      {
        headers: standardAuth,
      },
    );
    expect(pairedReadV1.status()).toBe(200);
    const pairedV1Body = (await pairedReadV1.json()) as {
      skills: Array<{ skillId: string; version: string | null; treeSha256: string }>;
    };
    expect(pairedV1Body.skills).toHaveLength(1);
    expect(pairedV1Body.skills[0]?.skillId).toBe("audit-check");
    expect(pairedV1Body.skills[0]?.version).toBe("1.0.0");

    const aprV1 = await createPendingApproval(
      pageOwner,
      botA,
      "run-c32-v1",
      "step-v1",
      "Approve v1 execution",
    );

    await pageApproval.goto(`${server.url}/bots/${botA}`);
    const cardV1 = pageApproval.getByTestId(`bot-card-apr:${aprV1.approvalId}`);
    await expect(cardV1).toBeVisible();

    const zipV2 = buildStoredZip([
      {
        path: "SKILL.md",
        content:
          '---\nname: audit-check\ndescription: Audit check v2 changed content\nlicense: MIT\nmetadata:\n  version: "2.0.0"\n---\n\n# Audit Check v2\n\nUpdated instructions after review.\n',
      },
    ]);
    await pageOwner.getByTestId("bot-skill-zip-input").setInputFiles({
      name: "audit-check-v2.zip",
      mimeType: "application/zip",
      buffer: zipV2,
    });
    await pageOwner.getByTestId("bot-skill-import-submit").click();
    await expect(pageOwner.getByTestId("bot-pinned-skill-meta-audit-check")).toContainText(
      "v2.0.0",
    );

    await cardV1.getByRole("button", { name: "Approve" }).click();
    await expect(pageApproval.getByTestId("bots-dispatch-error")).toBeVisible();
    await expect(cardV1).toHaveCount(0);
    expect(await fetchApprovalStatus(pageOwner, botA, aprV1.approvalId)).toBe("void");

    const aprV2 = await createPendingApproval(
      pageOwner,
      botA,
      "run-c32-v2",
      "step-v2",
      "Approve v2 control execution",
    );
    expect(aprV2.policyEpoch).toBeGreaterThan(aprV1.policyEpoch);

    await pageApproval.goto(`${server.url}/bots/${botA}`);
    const cardV2 = pageApproval.getByTestId(`bot-card-apr:${aprV2.approvalId}`);
    await expect(cardV2).toBeVisible();
    await cardV2.getByRole("button", { name: "Approve" }).click();
    await expect(cardV2).toHaveCount(0);
    await expect(pageApproval.getByTestId("bots-dispatch-error")).toHaveCount(0);
    expect(await fetchApprovalStatus(pageOwner, botA, aprV2.approvalId)).toBe("consumed");
    const replayConsumedControl = await pageOwner.request.fetch(
      `${server.url}/api/bots/${botA}/approvals/${aprV2.approvalId}/execute`,
      {
        method: "POST",
        headers: auth(),
        data: {
          expectedPayloadSha256: aprV2.payloadSha256,
          expectedPolicyEpoch: aprV2.policyEpoch,
        },
      },
    );
    expect(replayConsumedControl.status()).toBe(409);

    const aprV3 = await createPendingApproval(
      pageOwner,
      botA,
      "run-c32-v3",
      "step-v3",
      "Approval before unpin",
    );
    await pageApproval.goto(`${server.url}/bots/${botA}`);
    const cardV3 = pageApproval.getByTestId(`bot-card-apr:${aprV3.approvalId}`);
    await expect(cardV3).toBeVisible();

    await ctxOwner.setOffline(true);
    await pageOwner.getByTestId("bot-unpin-skill-audit-check").click();
    await expect(pageOwner.getByTestId("bot-skills-mutation-error")).toContainText("offline");
    await ctxOwner.setOffline(false);

    const stillPinnedRes = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills`,
      {
        headers: standardAuth,
      },
    );
    expect(stillPinnedRes.status()).toBe(200);
    const stillPinned = (await stillPinnedRes.json()) as { skills: Array<{ skillId: string }> };
    expect(stillPinned.skills.map((s) => s.skillId)).toEqual(["audit-check"]);

    await pageOwner.getByTestId("bot-unpin-skill-audit-check").click();
    await expect(pageOwner.getByTestId("bot-pinned-skills-list")).toContainText(
      "고정된 스킬이 없습니다",
    );

    const promptInput = pageOwner.getByTestId("bot-run-prompt-input");
    await promptInput.fill("/skills");
    await pageOwner.getByTestId("bot-run-submit-btn").click();
    const cmdPanel = pageOwner.getByTestId("bot-skills-panel");
    await expect(cmdPanel).toBeVisible();
    await expect(cmdPanel.getByTestId("bot-skills-panel-pinned-badge")).toHaveCount(0);

    await pageDevice2.getByTestId("bot-skills-refresh-btn").click();
    await expect(pageDevice2.getByTestId("bot-pinned-skills-list")).toContainText(
      "고정된 스킬이 없습니다",
    );

    const pairedReadAfterUnpin = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills`,
      { headers: standardAuth },
    );
    expect(pairedReadAfterUnpin.status()).toBe(200);
    expect(((await pairedReadAfterUnpin.json()) as { skills: unknown[] }).skills).toHaveLength(0);

    await cardV3.getByRole("button", { name: "Approve" }).click();
    await expect(pageApproval.getByTestId("bots-dispatch-error")).toBeVisible();
    await expect(cardV3).toHaveCount(0);
    expect(await fetchApprovalStatus(pageOwner, botA, aprV3.approvalId)).toBe("void");

    const aprV4 = await createPendingApproval(
      pageOwner,
      botA,
      "run-c32-v4",
      "step-v4",
      "Approval to deny in UI",
    );
    await pageApproval.goto(`${server.url}/bots/${botA}`);
    await pageApprovalSecond.goto(`${server.url}/bots/${botA}`);
    const cardV4 = pageApproval.getByTestId(`bot-card-apr:${aprV4.approvalId}`);
    const cardV4SecondTab = pageApprovalSecond.getByTestId(`bot-card-apr:${aprV4.approvalId}`);
    await expect(cardV4).toBeVisible();
    await expect(cardV4SecondTab).toBeVisible();

    const readonlyDenyRes = await pageOwner.request.fetch(
      `${readonlyDevice.baseUrl}/api/bots/${botA}/approvals/${aprV4.approvalId}/deny`,
      { method: "POST", headers: readonlyAuth, data: { reason: "readonly attempt" } },
    );
    expect(readonlyDenyRes.status()).toBe(403);
    expect(await fetchApprovalStatus(pageOwner, botA, aprV4.approvalId)).toBe("pending");

    await cardV4.getByRole("button", { name: "Deny" }).click();
    await expect(cardV4).toHaveCount(0);
    expect(await fetchApprovalStatus(pageOwner, botA, aprV4.approvalId)).toBe("denied");

    await cardV4SecondTab.getByRole("button", { name: "Approve" }).click();
    await expect(pageApprovalSecond.getByTestId("bots-dispatch-error")).toBeVisible();
    await expect(cardV4SecondTab).toHaveCount(0);
    expect(await fetchApprovalStatus(pageOwner, botA, aprV4.approvalId)).toBe("denied");

    const replayDenied = await pageOwner.request.fetch(
      `${server.url}/api/bots/${botA}/approvals/${aprV4.approvalId}/execute`,
      {
        method: "POST",
        headers: auth(),
        data: {
          expectedPayloadSha256: aprV4.payloadSha256,
          expectedPolicyEpoch: aprV4.policyEpoch,
        },
      },
    );
    expect(replayDenied.status()).toBe(409);
    expect(await fetchApprovalStatus(pageOwner, botA, aprV4.approvalId)).toBe("denied");

    const approvalsSummaryRes = await pageOwner.request.fetch(
      `${server.url}/api/bots/${botA}/approvals`,
      { headers: auth() },
    );
    expect(approvalsSummaryRes.status()).toBe(200);
    const approvalsSummary =
      (
        (await approvalsSummaryRes.json()) as {
          approvals?: Array<{ approvalId: string; status: string }>;
        }
      ).approvals ?? [];
    const statusById = new Map(approvalsSummary.map((item) => [item.approvalId, item.status]));
    expect(statusById.get(aprV2.approvalId)).toBe("consumed");
    expect(statusById.get(aprV1.approvalId)).toBe("void");
    expect(statusById.get(aprV3.approvalId)).toBe("void");
    expect(statusById.get(aprV4.approvalId)).toBe("denied");
    expect(approvalsSummary.filter((item) => item.status === "consumed")).toHaveLength(1);

    const revokeRes = await pageOwner.request.fetch(
      `${server.url}/api/network/devices/${standardDevice.sessionId}`,
      { method: "DELETE", headers: auth() },
    );
    expect(revokeRes.status()).toBe(200);

    const revokedRead = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills`,
      {
        headers: standardAuth,
      },
    );
    expect(revokedRead.status()).toBe(401);

    const revokedWrite = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills/import`,
      {
        method: "POST",
        headers: standardAuth,
        data: { zipBase64: zipV1.toString("base64"), fileName: "revoked.zip" },
      },
    );
    expect(revokedWrite.status()).toBe(401);

    const botASkillsAfterRevoke = await pageOwner.request.fetch(
      `${server.url}/api/bots/${botA}/skills`,
      { headers: auth() },
    );
    expect(botASkillsAfterRevoke.status()).toBe(200);
    expect(((await botASkillsAfterRevoke.json()) as { skills: unknown[] }).skills).toHaveLength(0);

    const botBSkillsRes = await pageOwner.request.fetch(`${server.url}/api/bots/${botB}/skills`, {
      headers: auth(),
    });
    expect(((await botBSkillsRes.json()) as { skills: unknown[] }).skills).toHaveLength(0);

    const botARunsRes = await pageOwner.request.fetch(`${server.url}/api/bots/${botA}/runs`, {
      headers: auth(),
    });
    expect(((await botARunsRes.json()) as { runs?: unknown[] }).runs ?? []).toHaveLength(0);
  } finally {
    await ctxOwner.close();
    await ctxDevice2.close();
  }
});

test("C32: same real read and same real policy-gated writes compared across normal HTTP vs MCP (/mcp) with 0 side effects on denials", async ({
  page,
}) => {
  await authenticatePage(page);
  const botId = await createBot(page, "C32 Parity Bot", "c32-parity-bot");
  const readonlyDevice = await pairDevice(page, "mobile:readonly", "C32 Parity Readonly");
  const readonlyAuth = { authorization: `Bearer ${readonlyDevice.sessionToken}` };

  const zipBytes = buildStoredZip([
    {
      path: "SKILL.md",
      content:
        '---\nname: parity-check\ndescription: Parity skill\nlicense: MIT\nmetadata:\n  version: "1.0.0"\n---\n\n# Parity Check\n',
    },
  ]);

  const importRes = await page.request.fetch(`${server.url}/api/bots/${botId}/skills/import`, {
    method: "POST",
    headers: auth(),
    data: {
      zipBase64: zipBytes.toString("base64"),
      fileName: "parity-check.zip",
    },
  });
  expect(importRes.status()).toBe(201);

  const normalListRes = await page.request.fetch(`${server.url}/api/bots/${botId}/skills`, {
    headers: auth(),
  });
  expect(normalListRes.status()).toBe(200);
  const normalList = (await normalListRes.json()) as {
    skills: Array<{ skillId: string; version: string | null; treeSha256: string }>;
  };

  const mcpCall = async (
    headers: Record<string, string>,
    method: string,
    params: Record<string, unknown>,
    baseUrl: string = server.url,
  ) => {
    const res = await page.request.fetch(`${baseUrl}/mcp`, {
      method: "POST",
      headers: {
        ...headers,
        "content-type": "application/json",
      },
      data: {
        jsonrpc: "2.0",
        id: 1,
        method,
        params,
      },
    });
    const body = (await res.json().catch(() => ({}))) as {
      result?: {
        isError?: boolean;
        content?: Array<{ text?: string }>;
        structuredContent?: unknown;
      };
      error?: { code?: number; message?: string };
    };
    return { status: res.status(), body };
  };

  const mcpList = await mcpCall(auth(), "tools/call", {
    name: "desk.bots.skills.list",
    arguments: { botId },
  });
  expect(mcpList.status).toBe(200);
  expect(mcpList.body.error).toBeUndefined();
  expect(mcpList.body.result?.isError).not.toBe(true);
  const mcpParsed = JSON.parse(mcpList.body.result?.content?.[0]?.text ?? "{}") as {
    skills?: Array<{ skillId: string; version: string | null; treeSha256: string }>;
  };
  expect(mcpParsed.skills?.map((s) => [s.skillId, s.version, s.treeSha256])).toEqual(
    normalList.skills.map((s) => [s.skillId, s.version, s.treeSha256]),
  );

  const approvalsBeforeClickRes = await page.request.fetch(
    `${server.url}/api/bots/${botId}/approvals`,
    { headers: auth() },
  );
  expect(approvalsBeforeClickRes.status()).toBe(200);
  const approvalsBeforeClickCount = (
    ((await approvalsBeforeClickRes.json()) as { approvals?: unknown[] }).approvals ?? []
  ).length;

  const computerStatusRes = await page.request.fetch(`${server.url}/api/computer/status`, {
    headers: auth(),
  });
  expect(computerStatusRes.status()).toBe(200);
  const computerStatusBody = (await computerStatusRes.json()) as {
    helperInstalled?: boolean;
  };

  const httpComputerClickDenied = await page.request.fetch(
    `${server.url}/api/bots/${botId}/computer/action`,
    {
      method: "POST",
      headers: auth(),
      data: {
        method: "click",
        params: { bundleId: "com.1password.1password", refId: "pw1" },
      },
    },
  );
  if (computerStatusBody.helperInstalled === true) {
    expect(httpComputerClickDenied.status()).toBe(200);
    const httpClickBody = (await httpComputerClickDenied.json()) as {
      status?: string;
      reason?: string;
      result?: unknown;
    };
    expect(httpClickBody.status).toBe("denied");
    expect(httpClickBody.reason).toBeTruthy();
    expect(httpClickBody.result).toBeUndefined();
  } else {
    expect(httpComputerClickDenied.status()).toBe(503);
    const capErrBody = (await httpComputerClickDenied.json()) as {
      error?: { code?: string; capability?: string; reason?: string };
    };
    expect(capErrBody.error?.code).toBe("capability_unavailable");
    expect(capErrBody.error?.capability).toBe("bots.computer_control");
    expect(["missing_dependency", "disabled", "unsupported_platform"]).toContain(
      capErrBody.error?.reason,
    );
  }

  const mcpComputerClickDenied = await mcpCall(auth(), "tools/call", {
    name: "computer_click",
    arguments: {
      botId,
      bundleId: "com.1password.1password",
      refId: "pw1",
    },
  });
  expect(mcpComputerClickDenied.status).toBe(200);
  expect(mcpComputerClickDenied.body.error).toBeUndefined();
  expect(mcpComputerClickDenied.body.result?.isError).toBe(true);
  const mcpClickStructured = mcpComputerClickDenied.body.result?.structuredContent as
    | { status?: string; reason?: string; result?: unknown }
    | undefined;
  expect(mcpClickStructured?.status).toBe("denied");
  expect(mcpClickStructured?.reason).toBeTruthy();
  expect(mcpClickStructured?.result).toBeUndefined();

  const approvalsAfterClickRes = await page.request.fetch(
    `${server.url}/api/bots/${botId}/approvals`,
    { headers: auth() },
  );
  expect(approvalsAfterClickRes.status()).toBe(200);
  const approvalsAfterClickCount = (
    ((await approvalsAfterClickRes.json()) as { approvals?: unknown[] }).approvals ?? []
  ).length;
  expect(approvalsAfterClickCount).toBe(approvalsBeforeClickCount);

  const botDetailAfterClickRes = await page.request.fetch(`${server.url}/api/bots/${botId}`, {
    headers: auth(),
  });
  expect(botDetailAfterClickRes.status()).toBe(200);
  const botDetailAfterClick = (await botDetailAfterClickRes.json()) as {
    bot?: { computerState?: string };
  };
  expect(botDetailAfterClick.bot?.computerState ?? "idle").toBe("idle");

  const httpEstopOn = await page.request.fetch(`${server.url}/api/bots/estop`, {
    method: "POST",
    headers: auth(),
    data: { active: true, reason: "c32 parity check" },
  });
  expect(httpEstopOn.status()).toBe(200);
  expect(((await httpEstopOn.json()) as { estop?: boolean }).estop).toBe(true);

  const readonlyHttpEstopOff = await page.request.fetch(
    `${readonlyDevice.baseUrl}/api/bots/estop`,
    {
      method: "POST",
      headers: readonlyAuth,
      data: { active: false },
    },
  );
  expect(readonlyHttpEstopOff.status()).toBe(403);

  const readonlyMcpEstopOff = await mcpCall(
    readonlyAuth,
    "tools/call",
    {
      name: "desk.bots.estop",
      arguments: { enabled: false },
    },
    readonlyDevice.baseUrl,
  );
  expect(readonlyMcpEstopOff.status).toBe(401);

  const statusStillStopped = await mcpCall(auth(), "tools/call", {
    name: "desk.bots.estop",
    arguments: {},
  });
  expect(statusStillStopped.status).toBe(200);
  const stillStoppedPayload = JSON.parse(
    statusStillStopped.body.result?.content?.[0]?.text ?? "{}",
  ) as { estop?: boolean };
  expect(stillStoppedPayload.estop).toBe(true);

  const mcpEstopOff = await mcpCall(auth(), "tools/call", {
    name: "desk.bots.estop",
    arguments: { enabled: false },
  });
  expect(mcpEstopOff.status).toBe(200);
  expect(mcpEstopOff.body.error).toBeUndefined();
  const estopOffPayload = JSON.parse(mcpEstopOff.body.result?.content?.[0]?.text ?? "{}") as {
    estop?: boolean;
  };
  expect(estopOffPayload.estop).toBe(false);

  const afterListRes = await page.request.fetch(`${server.url}/api/bots/${botId}/skills`, {
    headers: auth(),
  });
  const afterList = (await afterListRes.json()) as {
    skills: Array<{ skillId: string; treeSha256: string }>;
  };
  expect(afterList.skills.map((s) => [s.skillId, s.treeSha256])).toEqual(
    normalList.skills.map((s) => [s.skillId, s.treeSha256]),
  );

  const afterRunsRes = await page.request.fetch(`${server.url}/api/bots/${botId}/runs`, {
    headers: auth(),
  });
  expect(((await afterRunsRes.json()) as { runs?: unknown[] }).runs ?? []).toHaveLength(0);
});
