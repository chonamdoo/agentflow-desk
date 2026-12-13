import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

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

async function openBotPinnedSkillsPanel(page: Page, botId: string) {
  await page.goto(`${server.url}/bots/${botId}`);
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

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

test("C32: 3-provider progressive skill discovery loads metadata first and fetches only selected SKILL.md plus sync status", async ({
  page,
}) => {
  const claudeDir = join(server.userHome, ".claude", "skills", "claude-c32-skill");
  const codexDir = join(server.userHome, ".codex", "skills", "codex-c32-skill");
  const agyDir = join(server.userHome, ".gemini", "antigravity-cli", "skills", "agy-c32-skill");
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

    const fileReadPaths: string[] = [];
    page.on("request", (req) => {
      const url = new URL(req.url());
      if (url.pathname === "/api/agent-config/file" && req.method() === "GET") {
        fileReadPaths.push(url.searchParams.get("path") ?? "");
      }
    });

    await page.goto(`${server.url}/agents?tab=skills&project=global`);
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
  }
});

test("C32: register, explicit pin, two-device sync, version change & unpin void prior approvals with 0 stale executions, and offline/retry 0 side effects", async ({
  browser,
}) => {
  const ctxA = await browser.newContext();
  const ctxB = await browser.newContext();
  const pageA = await ctxA.newPage();
  const pageB = await ctxB.newPage();

  try {
    await authenticatePage(pageA);
    await authenticatePage(pageB);

    const botId = await createBot(pageA, "C32 Skills Bot", "c32-skills-bot");

    const unpinnedExecRes = await pageA.request.fetch(`${server.url}/api/bots/${botId}/messages`, {
      method: "POST",
      headers: auth(),
      data: { content: "/skill:status-brief check unpinned catalog" },
    });
    expect(unpinnedExecRes.status()).toBe(404);
    const unpinnedErr = (await unpinnedExecRes.json()) as {
      error?: { code?: string };
      code?: string;
    };
    expect(unpinnedErr.code ?? unpinnedErr.error?.code).toBe("skill_not_pinned");

    const runsAfterUnpinned = await pageA.request.fetch(`${server.url}/api/bots/${botId}/runs`, {
      headers: auth(),
    });
    const runsBody = (await runsAfterUnpinned.json()) as { runs?: unknown[] };
    expect(runsBody.runs ?? []).toHaveLength(0);

    await openBotPinnedSkillsPanel(pageA, botId);
    await openBotPinnedSkillsPanel(pageB, botId);

    await expect(pageA.getByTestId("bot-skills-catalog-guard-note")).toContainText(
      "카탈로그 공개만으로 실행되지 않습니다",
    );
    await expect(pageA.getByTestId("bot-recommended-skill-status-brief")).toBeVisible();
    await expect(pageA.getByTestId("bot-pinned-skills-list")).toContainText(
      "고정된 스킬이 없습니다",
    );

    const zipV1 = buildStoredZip([
      {
        path: "SKILL.md",
        content:
          '---\nname: audit-check\ndescription: Audit check v1\nlicense: MIT\nmetadata:\n  version: "1.0.0"\n---\n\n# Audit Check v1\n\nInspect read-only status.\n',
      },
    ]);

    await pageA.getByTestId("bot-skill-zip-input").setInputFiles({
      name: "audit-check-v1.zip",
      mimeType: "application/zip",
      buffer: zipV1,
    });
    await pageA.getByTestId("bot-skill-import-submit").click();

    await expect(pageA.getByTestId("bot-pinned-skill-audit-check")).toBeVisible();
    const metaV1A = await pageA.getByTestId("bot-pinned-skill-meta-audit-check").textContent();
    expect(metaV1A).toContain("v1.0.0");

    await pageB.getByTestId("bot-skills-refresh-btn").click();
    await expect(pageB.getByTestId("bot-pinned-skill-audit-check")).toBeVisible();
    const metaV1B = await pageB.getByTestId("bot-pinned-skill-meta-audit-check").textContent();
    expect(metaV1B).toBe(metaV1A);

    const createApproval1 = await pageA.request.fetch(`${server.url}/api/bots/${botId}/approvals`, {
      method: "POST",
      headers: auth(),
      data: {
        runId: "run-c32-v1",
        stepId: "step-v1",
        actionClass: "write_external",
        tool: "audit-check",
        target: "repo:c32",
        prompt: "Approve v1 execution",
      },
    });
    expect(createApproval1.status()).toBe(201);
    const aprV1 = (await createApproval1.json()) as {
      approvalId: string;
      payloadSha256: string;
      policyEpoch: number;
    };

    const zipV2 = buildStoredZip([
      {
        path: "SKILL.md",
        content:
          '---\nname: audit-check\ndescription: Audit check v2 changed content\nlicense: MIT\nmetadata:\n  version: "2.0.0"\n---\n\n# Audit Check v2\n\nUpdated instructions after review.\n',
      },
    ]);

    await pageA.getByTestId("bot-skill-zip-input").setInputFiles({
      name: "audit-check-v2.zip",
      mimeType: "application/zip",
      buffer: zipV2,
    });
    await pageA.getByTestId("bot-skill-import-submit").click();
    await expect(pageA.getByTestId("bot-pinned-skill-meta-audit-check")).toContainText("v2.0.0");
    const metaV2A = await pageA.getByTestId("bot-pinned-skill-meta-audit-check").textContent();
    expect(metaV2A).not.toBe(metaV1A);

    const replayV1Res = await pageB.request.fetch(
      `${server.url}/api/bots/${botId}/approvals/${aprV1.approvalId}/execute`,
      {
        method: "POST",
        headers: auth(),
        data: {
          expectedPayloadSha256: aprV1.payloadSha256,
          expectedPolicyEpoch: aprV1.policyEpoch,
        },
      },
    );
    expect(replayV1Res.status()).toBe(409);

    const createApproval2 = await pageA.request.fetch(`${server.url}/api/bots/${botId}/approvals`, {
      method: "POST",
      headers: auth(),
      data: {
        runId: "run-c32-v2",
        stepId: "step-v2",
        actionClass: "write_external",
        tool: "audit-check",
        target: "repo:c32",
        prompt: "Approve v2 execution",
      },
    });
    expect(createApproval2.status()).toBe(201);
    const aprV2 = (await createApproval2.json()) as {
      approvalId: string;
      payloadSha256: string;
      policyEpoch: number;
    };
    expect(aprV2.policyEpoch).toBeGreaterThan(aprV1.policyEpoch);

    const execV2Res = await pageA.request.fetch(
      `${server.url}/api/bots/${botId}/approvals/${aprV2.approvalId}/execute`,
      {
        method: "POST",
        headers: auth(),
        data: {
          expectedPayloadSha256: aprV2.payloadSha256,
          expectedPolicyEpoch: aprV2.policyEpoch,
        },
      },
    );
    expect(execV2Res.status()).toBe(200);

    const createApproval3 = await pageA.request.fetch(`${server.url}/api/bots/${botId}/approvals`, {
      method: "POST",
      headers: auth(),
      data: {
        runId: "run-c32-v3",
        stepId: "step-v3",
        actionClass: "write_external",
        tool: "audit-check",
        target: "repo:c32",
        prompt: "Approval before unpin",
      },
    });
    expect(createApproval3.status()).toBe(201);
    const aprV3 = (await createApproval3.json()) as {
      approvalId: string;
      payloadSha256: string;
      policyEpoch: number;
    };

    await ctxA.setOffline(true);
    await pageA.getByTestId("bot-unpin-skill-audit-check").click();
    await expect(pageA.getByTestId("bot-skills-mutation-error")).toContainText("offline");
    await ctxA.setOffline(false);

    const stillPinnedRes = await pageB.request.fetch(`${server.url}/api/bots/${botId}/skills`, {
      headers: auth(),
    });
    const stillPinned = (await stillPinnedRes.json()) as { skills: Array<{ skillId: string }> };
    expect(stillPinned.skills.map((s) => s.skillId)).toEqual(["audit-check"]);

    await pageA.getByTestId("bot-unpin-skill-audit-check").click();
    await expect(pageA.getByTestId("bot-pinned-skills-list")).toContainText(
      "고정된 스킬이 없습니다",
    );

    await pageB.getByTestId("bot-skills-refresh-btn").click();
    await expect(pageB.getByTestId("bot-pinned-skills-list")).toContainText(
      "고정된 스킬이 없습니다",
    );

    const replayV3Res = await pageB.request.fetch(
      `${server.url}/api/bots/${botId}/approvals/${aprV3.approvalId}/execute`,
      {
        method: "POST",
        headers: auth(),
        data: {
          expectedPayloadSha256: aprV3.payloadSha256,
          expectedPolicyEpoch: aprV3.policyEpoch,
        },
      },
    );
    expect(replayV3Res.status()).toBe(409);

    const badReleaseRes = await pageA.request.fetch(
      `${server.url}/api/bots/${botId}/skills/install-release`,
      {
        method: "POST",
        headers: auth(),
        data: {
          id: "tdd",
          version: "1.0.0",
          expectedTreeSha256: "0000000000000000000000000000000000000000000000000000000000000000",
        },
      },
    );
    expect(badReleaseRes.status()).toBe(409);

    const finalSkillsRes = await pageA.request.fetch(`${server.url}/api/bots/${botId}/skills`, {
      headers: auth(),
    });
    const finalSkills = (await finalSkillsRes.json()) as { skills: unknown[] };
    expect(finalSkills.skills).toHaveLength(0);
  } finally {
    await ctxA.close();
    await ctxB.close();
  }
});

test("C32: normal HTTP vs MCP endpoint (/mcp) parity for allowed read, denied write, cancelled approval, and 0 side effects", async ({
  page,
}) => {
  await authenticatePage(page);
  const botId = await createBot(page, "C32 Parity Bot", "c32-parity-bot");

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

  const mcpCall = async (method: string, params: Record<string, unknown>) => {
    const res = await page.request.fetch(`${server.url}/mcp`, {
      method: "POST",
      headers: {
        ...auth(),
        "content-type": "application/json",
      },
      data: {
        jsonrpc: "2.0",
        id: 1,
        method,
        params,
      },
    });
    expect(res.status()).toBe(200);
    return (await res.json()) as {
      result?: {
        isError?: boolean;
        content?: Array<{ text?: string }>;
        structuredContent?: unknown;
      };
      error?: { code?: number; message?: string };
    };
  };

  const mcpList = await mcpCall("tools/call", {
    name: "desk.bots.skills.list",
    arguments: { botId },
  });
  expect(mcpList.error).toBeUndefined();
  expect(mcpList.result?.isError).not.toBe(true);
  const mcpText = mcpList.result?.content?.[0]?.text ?? "{}";
  const mcpParsed = JSON.parse(mcpText) as {
    skills?: Array<{ skillId: string; version: string | null; treeSha256: string }>;
  };
  expect(mcpParsed.skills?.map((s) => [s.skillId, s.version, s.treeSha256])).toEqual(
    normalList.skills.map((s) => [s.skillId, s.version, s.treeSha256]),
  );

  const mcpDeniedWrite = await mcpCall("tools/call", {
    name: "desk.bots.skills.pin_unauthorized",
    arguments: { botId, skillId: "injected" },
  });
  expect(mcpDeniedWrite.error?.code).toBe(-32602);

  const normalDeniedUnpinned = await page.request.fetch(
    `${server.url}/api/bots/${botId}/messages`,
    {
      method: "POST",
      headers: auth(),
      data: { content: "/skill:injected-unpinned run now" },
    },
  );
  expect(normalDeniedUnpinned.status()).toBe(404);

  const createdApr = await page.request.fetch(`${server.url}/api/bots/${botId}/approvals`, {
    method: "POST",
    headers: auth(),
    data: {
      runId: "run-cancel-1",
      stepId: "step-cancel-1",
      actionClass: "write_external",
      tool: "parity-check",
      target: "repo:c32",
    },
  });
  expect(createdApr.status()).toBe(201);
  const apr = (await createdApr.json()) as {
    approvalId: string;
    payloadSha256: string;
    policyEpoch: number;
  };

  const denyRes = await page.request.fetch(
    `${server.url}/api/bots/${botId}/approvals/${apr.approvalId}/deny`,
    {
      method: "POST",
      headers: auth(),
      data: {
        expectedPayloadSha256: apr.payloadSha256,
        expectedPolicyEpoch: apr.policyEpoch,
        reason: "owner cancelled",
      },
    },
  );
  expect(denyRes.status()).toBe(200);

  const replayCancelled = await page.request.fetch(
    `${server.url}/api/bots/${botId}/approvals/${apr.approvalId}/execute`,
    {
      method: "POST",
      headers: auth(),
      data: {
        expectedPayloadSha256: apr.payloadSha256,
        expectedPolicyEpoch: apr.policyEpoch,
      },
    },
  );
  expect(replayCancelled.status()).toBe(409);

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
  const afterRuns = (await afterRunsRes.json()) as { runs?: unknown[] };
  expect(afterRuns.runs ?? []).toHaveLength(0);
});
