import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { COMPOSER_EDITOR_SELECTOR } from "./support/composer";
import {
  type LoopbackProxy,
  type ProxyHttpHook,
  startLoopbackProxy,
} from "./support/loopback-proxy";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

let server: E2eServer;
let ownerProxy: LoopbackProxy | undefined;
let approvalProxy: LoopbackProxy | undefined;
let ownerHook: ProxyHttpHook | undefined;
let approvalHook: ProxyHttpHook | undefined;

const auth = () => ({ authorization: `Bearer ${server.token}` });

const skillsSyncBuild = process.env.AFDESK_E2E_SKILLS_SYNC === "1";
const SKILLS_SYNC_PREFIX = "/api/skills/sync";
const SKILLS_SYNC_STATUS_PATH = "/api/skills/sync/status";
const SKILLS_SYNC_PROPOSALS_PATH = "/api/skills/sync/proposals";
const SKILLS_SYNC_RUN_PATH = "/api/skills/sync/run";

interface SkillsSyncCapability {
  readonly state?: string;
  readonly reason?: string | null;
}

async function fetchSkillsSyncCapability(page: Page): Promise<SkillsSyncCapability> {
  const res = await page.request.fetch(`${server.url}/api/snapshot`, { headers: auth() });
  expect(res.status()).toBe(200);
  const body = (await res.json()) as {
    capabilities?: { schema?: number; items?: Record<string, unknown> };
  };
  expect(body.capabilities?.schema).toBe(1);
  const item = body.capabilities?.items?.["skills.sync"];
  expect(Object.prototype.toString.call(item)).toBe("[object Object]");
  return item as SkillsSyncCapability;
}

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
    localHeader.writeUInt32LE(crc, 14);
    localHeader.writeUInt32LE(dataBytes.length, 18);
    localHeader.writeUInt32LE(dataBytes.length, 22);
    localHeader.writeUInt16LE(nameBytes.length, 26);

    const centralHeader = Buffer.alloc(46);
    centralHeader.writeUInt32LE(0x02014b50, 0);
    centralHeader.writeUInt16LE(20, 4);
    centralHeader.writeUInt16LE(20, 6);
    centralHeader.writeUInt32LE(crc, 16);
    centralHeader.writeUInt32LE(dataBytes.length, 20);
    centralHeader.writeUInt32LE(dataBytes.length, 24);
    centralHeader.writeUInt16LE(nameBytes.length, 28);
    centralHeader.writeUInt32LE(offset, 42);

    localChunks.push(localHeader, nameBytes, dataBytes);
    centralChunks.push(centralHeader, nameBytes);
    offset += localHeader.length + nameBytes.length + dataBytes.length;
  }

  const centralSize = centralChunks.reduce((sum, chunk) => sum + chunk.length, 0);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralSize, 12);
  eocd.writeUInt32LE(offset, 16);

  return Buffer.concat([...localChunks, ...centralChunks, eocd]);
}

async function authenticatePage(page: Page, proxy?: LoopbackProxy) {
  await page.goto(proxy ? proxy.rewriteUrl(server.launchUrl) : server.launchUrl);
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
  return {
    sessionId: exchanged.sessionId,
    sessionToken: exchanged.sessionToken,
    baseUrl: `http://${exchanged.boundHost}`,
  };
}

interface ApprovalAuditRecord {
  readonly approvalId: string;
  readonly status: string;
  readonly policyEpoch: number;
  readonly payloadSha256: string;
  readonly approvedAt: number | null;
  readonly consumedAt: number | null;
}

async function fetchApprovalAudit(
  page: Page,
  botId: string,
): Promise<ReadonlyArray<ApprovalAuditRecord>> {
  const res = await page.request.fetch(`${server.url}/api/bots/${botId}/approvals`, {
    headers: auth(),
  });
  expect(res.status()).toBe(200);
  const body = (await res.json()) as { approvals?: ApprovalAuditRecord[] };
  return body.approvals ?? [];
}

async function fetchApprovalRecord(
  page: Page,
  botId: string,
  approvalId: string,
): Promise<ApprovalAuditRecord> {
  const rows = await fetchApprovalAudit(page, botId);
  const found = rows.find((item) => item.approvalId === approvalId);
  if (!found) {
    throw new Error(`Approval ${approvalId} missing from audit log`);
  }
  return found;
}

async function createPendingApproval(
  page: Page,
  botId: string,
  runId: string,
  stepId: string,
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
      channel: "web_c32",
    },
  });
  expect(res.status()).toBe(201);
  const body = (await res.json()) as {
    approvalId: string;
    payloadSha256: string;
    policyEpoch: number;
  };
  expect(body.approvalId).toBeTruthy();
  return body;
}

async function ensurePinnedSkillsOpen(page: Page) {
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  const inspector = page.getByTestId("bot-inspector");
  if (!(await inspector.isVisible())) {
    await page.getByTestId("ambient-actions").click();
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

async function mcpCall(
  page: Page,
  headers: Record<string, string>,
  method: string,
  params: Record<string, unknown>,
  baseUrl = server.url,
): Promise<{
  readonly status: number;
  readonly body: {
    readonly error?: { readonly code?: number; readonly message?: string };
    readonly result?: {
      readonly isError?: boolean;
      readonly content?: ReadonlyArray<{ readonly type?: string; readonly text?: string }>;
      readonly structuredContent?: Record<string, unknown>;
    };
  };
}> {
  const res = await page.request.fetch(`${baseUrl}/mcp`, {
    method: "POST",
    headers: {
      ...headers,
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
    },
    data: {
      jsonrpc: "2.0",
      id: 1,
      method,
      params,
    },
  });
  const text = await res.text();
  let parsed: Record<string, unknown> = {};
  try {
    parsed = JSON.parse(text) as Record<string, unknown>;
  } catch {
    const dataLine = text
      .split("\n")
      .map((line) => line.trim())
      .find((line) => line.startsWith("data:"));
    if (dataLine) {
      parsed = JSON.parse(dataLine.slice(5).trim()) as Record<string, unknown>;
    }
  }
  return {
    status: res.status(),
    body: parsed as {
      error?: { code?: number; message?: string };
      result?: {
        isError?: boolean;
        content?: Array<{ type?: string; text?: string }>;
        structuredContent?: Record<string, unknown>;
      };
    },
  };
}

test.beforeAll(async () => {
  server = await startE2eServer();
  ownerProxy = await startLoopbackProxy({
    target: () => server.url,
    onRequest: (ctx) => ownerHook?.(ctx),
  });
  approvalProxy = await startLoopbackProxy({
    target: () => server.url,
    onRequest: (ctx) => approvalHook?.(ctx),
  });
});

test.afterAll(async () => {
  ownerHook = undefined;
  approvalHook = undefined;
  await ownerProxy?.close();
  await approvalProxy?.close();
  await server?.stop();
});

test("C32-1: 3-provider progressive discovery, unconditional Radix SPA project switch, and capability-gated skills sync panel", async ({
  page,
}) => {
  const syncRequests: Array<{ readonly method: string; readonly pathname: string }> = [];
  page.on("request", (req) => {
    const { pathname } = new URL(req.url());
    if (pathname === SKILLS_SYNC_PREFIX || pathname.startsWith(`${SKILLS_SYNC_PREFIX}/`)) {
      syncRequests.push({ method: req.method(), pathname });
    }
  });
  const countSyncRequests = (method: string, pathname: string) =>
    syncRequests.filter((item) => item.method === method && item.pathname === pathname).length;

  mkdirSync(join(server.userHome, ".claude", "skills", "claude-triage"), { recursive: true });
  writeFileSync(
    join(server.userHome, ".claude", "skills", "claude-triage", "SKILL.md"),
    "---\nname: claude-triage\ndescription: Claude triage workflow\n---\n# Claude Triage\n",
  );
  mkdirSync(join(server.userHome, ".codex", "skills", "codex-review"), { recursive: true });
  writeFileSync(
    join(server.userHome, ".codex", "skills", "codex-review", "SKILL.md"),
    "---\nname: codex-review\ndescription: Codex review workflow\n---\n# Codex Review\n",
  );
  mkdirSync(join(server.userHome, ".gemini", "antigravity-cli", "skills", "agy-plan"), {
    recursive: true,
  });
  writeFileSync(
    join(server.userHome, ".gemini", "antigravity-cli", "skills", "agy-plan", "SKILL.md"),
    "---\nname: agy-plan\ndescription: AGY planning workflow\n---\n# AGY Plan\n",
  );

  const extraParent = realpathSync.native(mkdtempSync(join(tmpdir(), "af-c32-p2-")));
  const p1Dir = join(extraParent, "alpha-parent");
  const p2Dir = join(extraParent, "beta-parent");
  mkdirSync(p1Dir, { recursive: true });
  mkdirSync(p2Dir, { recursive: true });
  const repo1 = makeTempRepo(p1Dir);
  const repo2 = makeTempRepo(p2Dir);
  mkdirSync(join(repo1, ".claude", "skills", "proj1-only"), { recursive: true });
  writeFileSync(
    join(repo1, ".claude", "skills", "proj1-only", "SKILL.md"),
    "---\nname: proj1-only\ndescription: Project 1 scoped skill\n---\n# Proj1 Only\n",
  );
  mkdirSync(join(repo2, ".claude", "skills", "proj2-only"), { recursive: true });
  writeFileSync(
    join(repo2, ".claude", "skills", "proj2-only", "SKILL.md"),
    "---\nname: proj2-only\ndescription: Project 2 scoped skill\n---\n# Proj2 Only\n",
  );

  try {
    await authenticatePage(page);
    const addP1 = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: auth(),
      data: { name: "C32 Alpha Repo", path: repo1 },
    });
    expect(addP1.status()).toBeLessThan(300);
    const addP2 = await page.request.fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: auth(),
      data: { name: "C32 Beta Repo", path: repo2 },
    });
    expect(addP2.status()).toBeLessThan(300);

    const syncCapability = await fetchSkillsSyncCapability(page);
    const syncStatusRes = await page.request.fetch(`${server.url}${SKILLS_SYNC_STATUS_PATH}`, {
      headers: auth(),
    });
    if (skillsSyncBuild) {
      expect(syncCapability.state).toBe("available");
      expect(syncStatusRes.status()).toBe(200);
      const syncStatusBody = (await syncStatusRes.json()) as { enabled?: boolean; state?: string };
      expect(syncStatusBody.enabled).toBe(false);
      expect(syncStatusBody.state).toBe("disabled");
      const syncProposalsRes = await page.request.fetch(
        `${server.url}${SKILLS_SYNC_PROPOSALS_PATH}`,
        { headers: auth() },
      );
      expect(syncProposalsRes.status()).toBe(200);
      expect(((await syncProposalsRes.json()) as { proposals?: unknown }).proposals).toEqual([]);
    } else {
      expect(syncCapability.state).toBe("unavailable");
      expect(syncCapability.reason).toBe("disabled");
      expect(syncStatusRes.status()).toBe(404);
      const syncStatusBody = (await syncStatusRes.json()) as {
        code?: string;
        error?: { code?: string };
      };
      expect(syncStatusBody.error?.code ?? syncStatusBody.code).toBe("feature_disabled");
    }

    const fileBodyRequests: string[] = [];
    page.on("request", (req) => {
      const parsed = new URL(req.url());
      if (parsed.pathname === "/api/agent-config/file" && req.method() === "GET") {
        fileBodyRequests.push(req.url());
      }
    });

    await page.goto(`${server.url}/agents?tab=skills&project=global`);
    await page.evaluate(() => {
      (window as unknown as { __c32SpaMarker?: string }).__c32SpaMarker = "alive";
    });
    await expect(page.getByText("claude-triage")).toBeVisible();
    await expect(page.getByText("codex-review")).toBeVisible();
    await expect(page.getByText("agy-plan")).toBeVisible();
    await expect(page.getByText("목록에서 스킬을 선택하면 본문을 불러옵니다.")).toBeVisible();
    expect(fileBodyRequests).toHaveLength(0);

    if (skillsSyncBuild) {
      await expect(page.getByTestId("skills-sync-panel")).toBeVisible();
      await expect(page.getByTestId("skills-sync-state")).toHaveText("disabled");
      await expect(page.getByTestId("skills-sync-status-unsupported")).toHaveCount(0);
      await expect(page.getByTestId("skills-sync-proposals-unsupported")).toHaveCount(0);
      await expect.poll(() => countSyncRequests("GET", SKILLS_SYNC_STATUS_PATH)).toBeGreaterThan(0);
      await expect
        .poll(() => countSyncRequests("GET", SKILLS_SYNC_PROPOSALS_PATH))
        .toBeGreaterThan(0);
      await expect(page.getByTestId("skills-sync-proposals-empty")).toBeVisible();
      await expect(page.getByTestId("skills-sync-proposals")).toHaveCount(0);
      await expect(page.getByTestId("skills-sync-proposals-error")).toHaveCount(0);

      const refreshBtn = page.getByTestId("skills-sync-refresh-btn");
      await expect(refreshBtn).toBeEnabled();
      const statusGetsBeforeRefresh = countSyncRequests("GET", SKILLS_SYNC_STATUS_PATH);
      const refreshStatusResponse = page.waitForResponse(
        (res) =>
          new URL(res.url()).pathname === SKILLS_SYNC_STATUS_PATH &&
          res.request().method() === "GET",
      );
      await refreshBtn.click();
      expect((await refreshStatusResponse).status()).toBe(200);
      expect(countSyncRequests("GET", SKILLS_SYNC_STATUS_PATH)).toBeGreaterThan(
        statusGetsBeforeRefresh,
      );
      await expect(page.getByTestId("skills-sync-state")).toHaveText("disabled");

      const runBtn = page.getByTestId("skills-sync-run-btn");
      await expect(runBtn).toBeEnabled();
      const runResponse = page.waitForResponse(
        (res) =>
          new URL(res.url()).pathname === SKILLS_SYNC_RUN_PATH && res.request().method() === "POST",
      );
      await runBtn.click();
      expect((await runResponse).status()).toBe(409);
      await expect(page.getByTestId("skills-sync-feedback")).toContainText(
        "HTTP 409 · sync_disabled",
      );
      await expect(runBtn).toBeEnabled();
      expect(countSyncRequests("POST", SKILLS_SYNC_RUN_PATH)).toBe(1);
    } else {
      await expect(page.getByTestId("skills-sync-panel")).toHaveCount(0);
      expect(syncRequests).toEqual([]);
    }

    const projectCombobox = page.getByRole("combobox");
    await expect(projectCombobox).toBeVisible();
    await projectCombobox.click();
    await page.getByRole("option", { name: "C32 Alpha Repo" }).click();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj1-only/SKILL.md"]'),
    ).toBeVisible();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj2-only/SKILL.md"]'),
    ).toHaveCount(0);
    expect(fileBodyRequests).toHaveLength(0);

    await page.locator('[data-config-path=".claude/skills/proj1-only/SKILL.md"]').click();
    await expect.poll(() => fileBodyRequests.length).toBe(1);
    expect(fileBodyRequests[0]).toContain("proj1-only");

    await projectCombobox.click();
    await page.getByRole("option", { name: "C32 Beta Repo" }).click();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj2-only/SKILL.md"]'),
    ).toBeVisible();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj1-only/SKILL.md"]'),
    ).toHaveCount(0);
    await expect(page.getByText("목록에서 스킬을 선택하면 본문을 불러옵니다.")).toBeVisible();
    expect(fileBodyRequests).toHaveLength(1);

    await projectCombobox.click();
    await page.getByRole("option", { name: "C32 Alpha Repo" }).click();
    await expect(
      page.locator('[data-config-path=".claude/skills/proj1-only/SKILL.md"]'),
    ).toBeVisible();
    await expect(page.getByText("목록에서 스킬을 선택하면 본문을 불러옵니다.")).toBeVisible();
    expect(fileBodyRequests).toHaveLength(1);

    const spaMarker = await page.evaluate(
      () => (window as unknown as { __c32SpaMarker?: string }).__c32SpaMarker,
    );
    expect(spaMarker).toBe("alive");

    if (!skillsSyncBuild) {
      await expect(page.getByTestId("skills-sync-panel")).toHaveCount(0);
      expect(syncRequests).toEqual([]);
    }
  } finally {
    rmSync(extraParent, { recursive: true, force: true });
  }
});

test("C32-2: 500 vs empty inspector, pin/sync/SPA switch, version invalidation, and deterministic two-tab concurrent approval race", async ({
  browser,
  page: pageOwner,
}) => {
  if (!ownerProxy || !approvalProxy) throw new Error("loopback proxies not started");
  const ownerOrigin = ownerProxy.url;
  const approvalOrigin = approvalProxy.url;
  await authenticatePage(pageOwner, ownerProxy);
  const botA = await createBot(pageOwner, "Alpha Skill Bot", "alpha-skill-bot");
  const botB = await createBot(pageOwner, "Beta Skill Bot", "beta-skill-bot");

  const readonlyDevice = await pairDevice(pageOwner, "mobile:readonly", "Readonly Phone");
  const standardDevice = await pairDevice(pageOwner, "mobile:standard", "Standard Tablet");
  const readonlyAuth = { authorization: `Bearer ${readonlyDevice.sessionToken}` };
  const standardAuth = { authorization: `Bearer ${standardDevice.sessionToken}` };

  let injectSkills500 = true;
  let injectedSkills500 = 0;
  ownerHook = (ctx) => {
    if (!injectSkills500 || ctx.method !== "GET" || ctx.pathname !== `/api/bots/${botA}/skills`) {
      return undefined;
    }
    injectedSkills500 += 1;
    return {
      status: 500,
      json: {
        error: { code: "skills_db_unavailable", message: "forced 500 for counterexample 1" },
      },
    };
  };

  await pageOwner.goto(`${ownerOrigin}/bots/${botA}`);
  await ensurePinnedSkillsOpen(pageOwner);
  await expect(pageOwner.getByTestId("bot-pinned-skills-error")).toContainText("HTTP 500");
  await expect(pageOwner.getByTestId("bot-pinned-skills-error")).toContainText(
    "skills_db_unavailable",
  );
  await expect(pageOwner.getByTestId("bot-pinned-skills-empty")).toHaveCount(0);

  expect(injectedSkills500).toBeGreaterThan(0);
  injectSkills500 = false;
  await pageOwner.getByTestId("bot-skills-refresh-btn").click();
  await expect(pageOwner.getByTestId("bot-pinned-skills-empty")).toBeVisible();
  await expect(pageOwner.getByTestId("bot-pinned-skills-error")).toHaveCount(0);

  const zipV1 = buildStoredZip([
    {
      path: "c32-release-check/SKILL.md",
      content:
        "---\nname: c32-release-check\nversion: 1.0.0\ndescription: Release gate v1\n---\n# Release Gate v1\nVerify checklist v1.\n",
    },
  ]);
  await pageOwner.getByTestId("bot-skill-zip-input").setInputFiles({
    name: "c32-release-check-v1.zip",
    mimeType: "application/zip",
    buffer: zipV1,
  });
  await pageOwner.getByTestId("bot-skill-import-btn").click();
  await expect(pageOwner.getByTestId("bot-pinned-skill-c32-release-check")).toContainText("v1.0.0");

  const device2Context = await browser.newContext();
  const pageDevice2 = await device2Context.newPage();
  const approvalContext1 = await browser.newContext();
  const pageApproval1 = await approvalContext1.newPage();
  const approvalContext2 = await browser.newContext();
  const pageApproval2 = await approvalContext2.newPage();
  let releaseTab2Execute: (() => void) | undefined;

  try {
    await authenticatePage(pageDevice2);
    await pageDevice2.goto(`${server.url}/bots/${botA}`);
    await ensurePinnedSkillsOpen(pageDevice2);
    await expect(pageDevice2.getByTestId("bot-pinned-skill-c32-release-check")).toContainText(
      "v1.0.0",
    );

    const readonlyWriteRes = await pageOwner.request.fetch(
      `${readonlyDevice.baseUrl}/api/bots/${botA}/skills/import`,
      {
        method: "POST",
        headers: readonlyAuth,
        data: { zipBase64: zipV1.toString("base64"), fileName: "blocked.zip" },
      },
    );
    expect(readonlyWriteRes.status()).toBe(403);

    const standardWriteRes = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills/import`,
      {
        method: "POST",
        headers: standardAuth,
        data: { zipBase64: zipV1.toString("base64"), fileName: "blocked.zip" },
      },
    );
    expect(standardWriteRes.status()).toBe(403);

    await pageOwner.locator(`a[href="/bots/${botB}"]`).first().click();
    await expect(pageOwner).toHaveURL(new RegExp(`/bots/${botB}$`));
    await ensurePinnedSkillsOpen(pageOwner);
    await expect(pageOwner.getByTestId("bot-pinned-skills-empty")).toBeVisible();
    await expect(pageOwner.getByTestId("bot-pinned-skill-c32-release-check")).toHaveCount(0);

    await pageOwner.locator(`a[href="/bots/${botA}"]`).first().click();
    await expect(pageOwner).toHaveURL(new RegExp(`/bots/${botA}$`));
    await ensurePinnedSkillsOpen(pageOwner);
    await expect(pageOwner.getByTestId("bot-pinned-skill-c32-release-check")).toContainText(
      "v1.0.0",
    );

    await authenticatePage(pageApproval1);
    await authenticatePage(pageApproval2, approvalProxy);

    const aprV1 = await createPendingApproval(pageOwner, botA, "run-c32-v1", "step-v1");
    await pageApproval1.goto(`${server.url}/bots/${botA}`);
    const cardV1 = pageApproval1.getByTestId(`bot-card-apr:${aprV1.approvalId}`);
    await expect(cardV1).toBeVisible();

    const zipV2 = buildStoredZip([
      {
        path: "c32-release-check/SKILL.md",
        content:
          "---\nname: c32-release-check\nversion: 2.0.0\ndescription: Release gate v2\n---\n# Release Gate v2\nVerify checklist v2.\n",
      },
    ]);
    await pageOwner.getByTestId("bot-skill-zip-input").setInputFiles({
      name: "c32-release-check-v2.zip",
      mimeType: "application/zip",
      buffer: zipV2,
    });
    await pageOwner.getByTestId("bot-skill-import-btn").click();
    await expect(pageOwner.getByTestId("bot-pinned-skill-c32-release-check")).toContainText(
      "v2.0.0",
    );

    const v1ExecRespPromise = pageApproval1.waitForResponse(
      (res) =>
        res.url().includes(`/api/bots/${botA}/approvals/${aprV1.approvalId}/execute`) &&
        res.request().method() === "POST",
    );
    await cardV1.getByRole("button", { name: "Approve" }).click();
    const v1ExecResp = await v1ExecRespPromise;
    expect(v1ExecResp.status()).toBe(409);
    await expect(pageApproval1.getByTestId("bots-dispatch-error")).toBeVisible();
    await expect(cardV1).toHaveCount(0);
    const v1Audit = await fetchApprovalRecord(pageOwner, botA, aprV1.approvalId);
    expect(v1Audit.status).toBe("void");
    expect(v1Audit.consumedAt).toBeNull();

    const aprV2 = await createPendingApproval(pageOwner, botA, "run-c32-v2", "step-v2");
    await pageApproval1.goto(`${server.url}/bots/${botA}`);
    const cardV2 = pageApproval1.getByTestId(`bot-card-apr:${aprV2.approvalId}`);
    await expect(cardV2).toBeVisible();
    const v2ExecRespPromise = pageApproval1.waitForResponse(
      (res) =>
        res.url().includes(`/api/bots/${botA}/approvals/${aprV2.approvalId}/execute`) &&
        res.request().method() === "POST",
    );
    await cardV2.getByRole("button", { name: "Approve" }).click();
    const v2ExecResp = await v2ExecRespPromise;
    expect(v2ExecResp.status()).toBe(200);
    await expect(cardV2).toHaveCount(0);
    const v2Audit = await fetchApprovalRecord(pageOwner, botA, aprV2.approvalId);
    expect(v2Audit.status).toBe("consumed");
    expect(v2Audit.consumedAt).not.toBeNull();

    const aprV3 = await createPendingApproval(pageOwner, botA, "run-c32-v3", "step-v3");
    await pageApproval1.goto(`${server.url}/bots/${botA}`);
    const cardV3 = pageApproval1.getByTestId(`bot-card-apr:${aprV3.approvalId}`);
    await expect(cardV3).toBeVisible();

    await pageOwner.getByTestId("bot-unpin-skill-c32-release-check").click();
    await expect(pageOwner.getByTestId("bot-pinned-skills-empty")).toBeVisible();

    const promptInput = pageOwner.getByTestId("bot-run-prompt-input");
    await promptInput.fill("/skills");
    await pageOwner.getByTestId("bot-run-submit-btn").click();
    const cmdPanel = pageOwner.getByTestId("bot-skills-panel");
    await expect(cmdPanel).toBeVisible();
    await expect(cmdPanel.getByTestId("bot-skills-panel-pinned-badge")).toHaveCount(0);

    await pageDevice2.getByTestId("bot-skills-refresh-btn").click();
    await expect(pageDevice2.getByTestId("bot-pinned-skills-empty")).toBeVisible();

    const v3ExecRespPromise = pageApproval1.waitForResponse(
      (res) =>
        res.url().includes(`/api/bots/${botA}/approvals/${aprV3.approvalId}/execute`) &&
        res.request().method() === "POST",
    );
    await cardV3.getByRole("button", { name: "Approve" }).click();
    const v3ExecResp = await v3ExecRespPromise;
    expect(v3ExecResp.status()).toBe(409);
    await expect(pageApproval1.getByTestId("bots-dispatch-error")).toBeVisible();
    await expect(cardV3).toHaveCount(0);
    const v3Audit = await fetchApprovalRecord(pageOwner, botA, aprV3.approvalId);
    expect(v3Audit.status).toBe("void");
    expect(v3Audit.consumedAt).toBeNull();

    const aprV4 = await createPendingApproval(pageOwner, botA, "run-c32-v4", "step-v4");
    await pageApproval1.goto(`${server.url}/bots/${botA}`);
    await pageApproval2.goto(`${approvalOrigin}/bots/${botA}`);
    const cardV4Tab1 = pageApproval1.getByTestId(`bot-card-apr:${aprV4.approvalId}`);
    const cardV4Tab2 = pageApproval2.getByTestId(`bot-card-apr:${aprV4.approvalId}`);
    await expect(cardV4Tab1).toBeVisible();
    await expect(cardV4Tab2).toBeVisible();

    const readonlyDenyRes = await pageOwner.request.fetch(
      `${readonlyDevice.baseUrl}/api/bots/${botA}/approvals/${aprV4.approvalId}/deny`,
      { method: "POST", headers: readonlyAuth, data: { reason: "readonly attempt" } },
    );
    expect(readonlyDenyRes.status()).toBe(403);
    expect((await fetchApprovalRecord(pageOwner, botA, aprV4.approvalId)).status).toBe("pending");

    let notifyTab2Captured!: () => void;
    const tab2ExecuteCaptured = new Promise<void>((resolve) => {
      notifyTab2Captured = resolve;
    });
    const tab2ExecuteBarrier = new Promise<void>((resolve) => {
      releaseTab2Execute = resolve;
    });

    let tab2ExecuteHeld = 0;
    approvalHook = async (ctx) => {
      if (ctx.pathname !== `/api/bots/${botA}/approvals/${aprV4.approvalId}/execute`) {
        return undefined;
      }
      tab2ExecuteHeld += 1;
      notifyTab2Captured();
      await tab2ExecuteBarrier;
      return undefined;
    };

    const tab2ExecuteRespPromise = pageApproval2.waitForResponse(
      (res) =>
        res.url().includes(`/api/bots/${botA}/approvals/${aprV4.approvalId}/execute`) &&
        res.request().method() === "POST",
    );
    await cardV4Tab2.getByRole("button", { name: "Approve" }).click();
    await tab2ExecuteCaptured;

    const tab1DenyDispatchPromise = pageApproval1.waitForResponse(
      (res) =>
        res.url().includes("/api/bots/tickets/dispatch") && res.request().method() === "POST",
    );
    await cardV4Tab1.getByRole("button", { name: "Deny" }).click();
    const tab1DenyResp = await tab1DenyDispatchPromise;
    expect(tab1DenyResp.status()).toBe(200);
    await expect(cardV4Tab1).toHaveCount(0);

    const v4AuditAfterTab1Deny = await fetchApprovalRecord(pageOwner, botA, aprV4.approvalId);
    expect(v4AuditAfterTab1Deny.status).toBe("denied");
    expect(v4AuditAfterTab1Deny.consumedAt).toBeNull();

    releaseTab2Execute?.();
    const tab2ExecResp = await tab2ExecuteRespPromise;
    expect(tab2ExecuteHeld).toBe(1);
    expect(tab2ExecResp.status()).toBe(409);
    await expect(pageApproval2.getByTestId("bots-dispatch-error")).toBeVisible();
    await expect(cardV4Tab2).toHaveCount(0);

    const v4AuditAfterRace = await fetchApprovalRecord(pageOwner, botA, aprV4.approvalId);
    expect(v4AuditAfterRace.status).toBe("denied");
    expect(v4AuditAfterRace.consumedAt).toBeNull();

    const aprV5 = await createPendingApproval(pageOwner, botA, "run-c32-v5", "step-v5");
    await pageApproval1.goto(`${server.url}/bots/${botA}`);
    await pageApproval2.goto(`${approvalOrigin}/bots/${botA}`);
    const cardV5Tab1 = pageApproval1.getByTestId(`bot-card-apr:${aprV5.approvalId}`);
    const cardV5Tab2 = pageApproval2.getByTestId(`bot-card-apr:${aprV5.approvalId}`);
    await expect(cardV5Tab1).toBeVisible();
    await expect(cardV5Tab2).toBeVisible();

    const tab1V5DenyPromise = pageApproval1.waitForResponse(
      (res) =>
        res.url().includes("/api/bots/tickets/dispatch") && res.request().method() === "POST",
    );
    await cardV5Tab1.getByRole("button", { name: "Deny" }).click();
    expect((await tab1V5DenyPromise).status()).toBe(200);
    await expect(cardV5Tab1).toHaveCount(0);
    const v5Audit = await fetchApprovalRecord(pageOwner, botA, aprV5.approvalId);
    expect(v5Audit.status).toBe("denied");
    expect(v5Audit.consumedAt).toBeNull();

    const tab2FocusSyncPromise = pageApproval2.waitForResponse(
      (res) =>
        new URL(res.url()).pathname === "/api/bots/approvals" && res.request().method() === "GET",
    );
    await pageApproval2.evaluate(() => {
      window.dispatchEvent(new Event("focus"));
    });
    expect((await tab2FocusSyncPromise).status()).toBe(200);
    await expect(cardV5Tab2).toHaveCount(0);

    const allAudits = await fetchApprovalAudit(pageOwner, botA);
    const statusById = new Map(allAudits.map((row) => [row.approvalId, row.status]));
    expect(statusById.get(aprV1.approvalId)).toBe("void");
    expect(statusById.get(aprV2.approvalId)).toBe("consumed");
    expect(statusById.get(aprV3.approvalId)).toBe("void");
    expect(statusById.get(aprV4.approvalId)).toBe("denied");
    expect(statusById.get(aprV5.approvalId)).toBe("denied");
    expect(allAudits.filter((row) => row.status === "consumed")).toHaveLength(1);
    expect(allAudits.filter((row) => row.consumedAt !== null)).toHaveLength(1);

    const revokeRes = await pageOwner.request.fetch(
      `${server.url}/api/network/devices/${standardDevice.sessionId}`,
      { method: "DELETE", headers: auth() },
    );
    expect(revokeRes.status()).toBe(200);

    const revokedRead = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills`,
      { headers: standardAuth },
    );
    expect(revokedRead.status()).toBe(401);

    const revokedWrite = await pageOwner.request.fetch(
      `${standardDevice.baseUrl}/api/bots/${botA}/skills/import`,
      {
        method: "POST",
        headers: standardAuth,
        data: { zipBase64: zipV2.toString("base64"), fileName: "revoked.zip" },
      },
    );
    expect(revokedWrite.status()).toBe(401);

    const ownerSkillsAfterRevoke = await pageOwner.request.fetch(
      `${server.url}/api/bots/${botA}/skills`,
      { headers: auth() },
    );
    expect(ownerSkillsAfterRevoke.status()).toBe(200);
    expect(((await ownerSkillsAfterRevoke.json()) as { skills: unknown[] }).skills).toHaveLength(0);
  } finally {
    releaseTab2Execute?.();
    ownerHook = undefined;
    approvalHook = undefined;
    await device2Context.close();
    await approvalContext1.close();
    await approvalContext2.close();
  }
});

test("C32-3: HTTP vs MCP policy denial reason parity and zero side effects using real helperAvailable and activeSessions", async ({
  page,
}) => {
  await authenticatePage(page);
  const botId = await createBot(page, "Policy Parity Bot", "policy-parity-bot");
  const readonlyDevice = await pairDevice(page, "mobile:readonly", "Parity Readonly Phone");
  const readonlyAuth = { authorization: `Bearer ${readonlyDevice.sessionToken}` };

  const zipV1 = buildStoredZip([
    {
      path: "parity-check/SKILL.md",
      content:
        "---\nname: parity-check\nversion: 1.0.0\ndescription: Parity verification\n---\n# Parity\n",
    },
  ]);
  const importRes = await page.request.fetch(`${server.url}/api/bots/${botId}/skills/import`, {
    method: "POST",
    headers: auth(),
    data: { zipBase64: zipV1.toString("base64"), fileName: "parity-check.zip" },
  });
  expect(importRes.status()).toBe(201);

  const normalListRes = await page.request.fetch(`${server.url}/api/bots/${botId}/skills`, {
    headers: auth(),
  });
  expect(normalListRes.status()).toBe(200);
  const normalList = (await normalListRes.json()) as {
    skills: Array<{ skillId: string; version: string | null; treeSha256: string }>;
  };

  const mcpList = await mcpCall(page, auth(), "tools/call", {
    name: "desk_bots_skills_list",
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

  const approvalsBefore = await fetchApprovalAudit(page, botId);

  const computerStatusBeforeRes = await page.request.fetch(`${server.url}/api/computer/status`, {
    headers: auth(),
  });
  expect(computerStatusBeforeRes.status()).toBe(200);
  const computerStatusBefore = (await computerStatusBeforeRes.json()) as {
    helperAvailable: boolean;
    activeSessions: Array<{ botId: string }>;
  };
  expect(typeof computerStatusBefore.helperAvailable).toBe("boolean");

  const httpBlockedClick = await page.request.fetch(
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
  if (computerStatusBefore.helperAvailable) {
    expect(httpBlockedClick.status()).toBe(200);
    const httpBody = (await httpBlockedClick.json()) as {
      status?: string;
      reason?: string;
      result?: unknown;
    };
    expect(httpBody.status).toBe("denied");
    expect(httpBody.reason).toBe("blocked_app:com.1password.1password");
    expect(httpBody.result).toBeUndefined();
  } else {
    expect(httpBlockedClick.status()).toBe(503);
    const errBody = (await httpBlockedClick.json()) as {
      error?: { code?: string; capability?: string; reason?: string };
    };
    expect(errBody.error?.code).toBe("capability_unavailable");
    expect(errBody.error?.capability).toBe("bots.computer_control");
    expect(["missing_dependency", "disabled", "unsupported_platform"]).toContain(
      errBody.error?.reason,
    );
  }

  const mcpBlockedClick = await mcpCall(page, auth(), "tools/call", {
    name: "computer_click",
    arguments: {
      botId,
      bundleId: "com.1password.1password",
      refId: "pw1",
    },
  });
  expect(mcpBlockedClick.status).toBe(200);
  expect(mcpBlockedClick.body.error).toBeUndefined();
  expect(mcpBlockedClick.body.result?.isError).toBe(true);
  const mcpStructured = mcpBlockedClick.body.result?.structuredContent as
    | { status?: string; reason?: string; result?: unknown }
    | undefined;
  expect(mcpStructured?.status).toBe("denied");
  expect(mcpStructured?.reason).toBe("blocked_app:com.1password.1password");
  expect(mcpStructured?.result).toBeUndefined();

  const approvalsAfter = await fetchApprovalAudit(page, botId);
  expect(approvalsAfter).toHaveLength(approvalsBefore.length);

  const computerStatusAfterRes = await page.request.fetch(`${server.url}/api/computer/status`, {
    headers: auth(),
  });
  expect(computerStatusAfterRes.status()).toBe(200);
  const computerStatusAfter = (await computerStatusAfterRes.json()) as {
    activeSessions: Array<{ botId: string }>;
  };
  expect(computerStatusAfter.activeSessions.filter((s) => s.botId === botId)).toHaveLength(0);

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
    page,
    readonlyAuth,
    "tools/call",
    {
      name: "desk_bots_estop",
      arguments: { enabled: false },
    },
    readonlyDevice.baseUrl,
  );
  expect(readonlyMcpEstopOff.status).toBe(401);

  const mcpEstopStatus = await mcpCall(page, auth(), "tools/call", {
    name: "desk_bots_estop",
    arguments: {},
  });
  expect(mcpEstopStatus.status).toBe(200);
  const estopState = JSON.parse(mcpEstopStatus.body.result?.content?.[0]?.text ?? "{}") as {
    estop?: boolean;
  };
  expect(estopState.estop).toBe(true);

  const clearEstop = await page.request.fetch(`${server.url}/api/bots/estop`, {
    method: "POST",
    headers: auth(),
    data: { active: false },
  });
  expect(clearEstop.status()).toBe(200);
});

test("#5170 withdrawn bot skill shows badge, reason, and replacement in pinned skills card and slash popup", async ({
  page,
}) => {
  await authenticatePage(page);
  const botId = await createBot(page, "철회 스킬 봇", `withdrawn-bot-${Date.now()}`);

  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    const nowSec = Math.floor(Date.now() / 1000);
    const gitCommit = "cee331a36de06aeb98afdaed1ff3b623c95285dd";
    const treeSha = "c430f457b15fd1ae711eaebc7a11aed3d0ae4e961562b6ef7b1d3def7f0bc6ef";
    db.prepare(
      `INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at)
       VALUES (?, 'grilling', ?, ?, 'owner', ?)`,
    ).run(botId, gitCommit, treeSha, nowSec);
    db.prepare(
      `INSERT INTO bot_skill_catalog (
         bot_id, skill_id, git_commit, tree_sha256, name, description,
         triggers_json, allowed_tools_json, version, manifest_json,
         instructions_bytes, origin, pinned_by, pinned_at
       ) VALUES (?, 'grilling', ?, ?, 'grilling', 'Withdrawn reviewed release', '[]', '[]', '1.0.0', '{}', 128, 'owner', 'owner', ?)`,
    ).run(botId, gitCommit, treeSha, nowSec);
  } finally {
    db.close();
  }

  const skillsRes = await page.request.fetch(
    `${server.url}/api/bots/${encodeURIComponent(botId)}/skills`,
    { headers: auth() },
  );
  expect(skillsRes.status()).toBe(200);
  const skillsBody = (await skillsRes.json()) as {
    skills: Array<{
      skillId: string;
      withdrawn?: { reason: string; replacement: string | null } | null;
    }>;
  };
  const grilling = skillsBody.skills.find((item) => item.skillId === "grilling");
  expect(grilling?.withdrawn?.reason).toBeTruthy();
  expect(grilling?.withdrawn?.replacement).toBeTruthy();

  const applyTheme = async (theme: "light" | "dark") => {
    const res = await page.request.fetch(`${server.url}/api/settings`, {
      method: "PATCH",
      headers: auth(),
      data: { appearance: { theme, language: "ko" } },
    });
    expect(res.ok(), await res.text()).toBe(true);
    await page.evaluate((nextTheme) => {
      window.localStorage.setItem(
        "codeden.theme",
        JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
      );
      document.documentElement.classList.toggle("dark", nextTheme === "dark");
      document.documentElement.dataset.theme = nextTheme;
      document.documentElement.style.colorScheme = nextTheme;
    }, theme);
    await expect
      .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
      .toBe(theme === "dark");
  };

  await page.setViewportSize({ width: 1280, height: 800 });
  await applyTheme("light");
  await page.goto(`${server.url}/bots/${encodeURIComponent(botId)}`);
  await ensurePinnedSkillsOpen(page);

  await expect(page.getByTestId("bot-pinned-skill-withdrawn-badge-grilling")).toContainText(
    "철회됨",
  );
  await expect(page.getByTestId("bot-pinned-skill-withdrawn-notice-grilling")).toContainText(
    grilling!.withdrawn!.reason,
  );
  await expect(page.getByTestId("bot-pinned-skill-withdrawn-notice-grilling")).toContainText(
    grilling!.withdrawn!.replacement!,
  );

  const shotDir = process.env.AF_B4_SCREENSHOT_DIR;
  if (shotDir) {
    mkdirSync(shotDir, { recursive: true });
    for (const [width, height, label] of [
      [1280, 800, "1280x800"],
      [320, 640, "320x640"],
    ] as const) {
      await page.setViewportSize({ width, height });
      for (const theme of ["light", "dark"] as const) {
        await applyTheme(theme);
        if (width < 768) {
          const settingsBtn = page.getByTestId("bot-guidance-settings-btn");
          if (await settingsBtn.isVisible().catch(() => false)) {
            await settingsBtn.click();
          }
          const disclosure = page.getByTestId("inspector-disclosure-skills");
          if (await disclosure.isVisible().catch(() => false)) {
            if ((await disclosure.getAttribute("open")) === null) {
              await disclosure.locator("summary").click();
            }
          }
        }
        const badge = page.getByTestId("bot-pinned-skill-withdrawn-badge-grilling");
        await expect(badge).toBeVisible();
        await badge.evaluate((el) => el.scrollIntoView({ block: "center" }));
        expect(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
          ),
        ).toBe(true);
        await page.screenshot({
          path: join(shotDir, `bot-withdrawn-skills-${label}-${theme}.png`),
          animations: "disabled",
        });
      }
    }
    await page.setViewportSize({ width: 1280, height: 800 });
    await applyTheme("light");
  }

  await page.goto(`${server.url}/bots/${encodeURIComponent(botId)}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  const botEditor = page.locator(COMPOSER_EDITOR_SELECTOR).first();
  await expect(botEditor).toBeVisible();
  await botEditor.click();
  await page.keyboard.type("/skill:gr");

  const slashBadge = page.getByTestId("slash-skill-withdrawn-badge-grilling");
  const slashNotice = page.getByTestId("slash-skill-withdrawn-notice-grilling");
  await expect(slashBadge).toContainText("철회됨");
  await expect(slashNotice).toContainText(grilling!.withdrawn!.reason);
  await expect(slashNotice).toContainText(grilling!.withdrawn!.replacement!);
  const withdrawnOption = page.getByRole("option", { name: /\/skill:grilling/ });
  await expect(withdrawnOption).toHaveAttribute("aria-disabled", "true");

  await withdrawnOption.click({ force: true });
  await expect(botEditor).toHaveText("/skill:gr");
  await botEditor.press("Enter");
  await expect(botEditor).toHaveText("/skill:gr");
  await botEditor.press("Tab");
  await expect(botEditor).toHaveText("/skill:gr");

  if (shotDir) {
    for (const [width, height, label] of [
      [1280, 800, "1280x800"],
      [320, 640, "320x640"],
    ] as const) {
      await page.setViewportSize({ width, height });
      for (const theme of ["light", "dark"] as const) {
        await applyTheme(theme);
        await expect(slashBadge).toBeVisible();
        expect(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
          ),
        ).toBe(true);
        await page.screenshot({
          path: join(shotDir, `bot-withdrawn-slash-${label}-${theme}.png`),
          animations: "disabled",
        });
      }
    }
    await page.setViewportSize({ width: 1280, height: 800 });
    await applyTheme("light");
  }

  const wfCreateRes = await page.request.fetch(
    `${server.url}/api/bots/${encodeURIComponent(botId)}/workflows`,
    {
      method: "POST",
      headers: auth(),
      data: {
        name: "Legacy withdrawn workflow",
        description: "Created before grilling was withdrawn",
        enabled: true,
        trigger: { type: "manual" },
        skillIds: [],
        steps: [
          {
            kind: "check",
            stepName: "check_1",
            predicate: { stateKey: "ready", op: "equals", expected: true },
            outputKey: "check_1",
          },
        ],
      },
    },
  );
  expect(wfCreateRes.status(), await wfCreateRes.text()).toBeLessThan(300);
  const createdWf = (await wfCreateRes.json()) as {
    workflow?: { workflowId: string };
    workflowId?: string;
  };
  const legacyWorkflowId = createdWf.workflow?.workflowId ?? createdWf.workflowId ?? "";
  expect(legacyWorkflowId).toBeTruthy();

  const wfDb = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    wfDb.exec("PRAGMA busy_timeout = 5000");
    wfDb
      .prepare(
        `UPDATE workflow_definitions SET skill_ids_json = '["grilling"]' WHERE workflow_id = ?`,
      )
      .run(legacyWorkflowId);
  } finally {
    wfDb.close();
  }

  await page.goto(`${server.url}/bots/${encodeURIComponent(botId)}`);
  const openWorkflowDisclosure = async () => {
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();
    const inspector = page.getByTestId("bot-inspector");
    if (!(await inspector.isVisible())) {
      const settingsBtn = page.getByTestId("bot-guidance-settings-btn");
      if (await settingsBtn.isVisible().catch(() => false)) {
        await settingsBtn.click();
      } else {
        await page.getByTestId("ambient-actions").click();
        await page.getByTestId("toggle-inspector-btn").click();
      }
    }
    await expect(inspector).toBeVisible();
    const disclosure = page.getByTestId("inspector-disclosure-workflows");
    await expect(disclosure).toBeVisible();
    if ((await disclosure.getAttribute("open")) === null) {
      await disclosure.locator("summary").click();
    }
  };
  await openWorkflowDisclosure();
  await page.getByTestId("workflow-create-btn").click();
  await expect(page.getByTestId("workflow-editor-panel")).toBeVisible();
  const newWfWithdrawnBtn = page.getByTestId("workflow-skill-toggle-grilling");
  await expect(newWfWithdrawnBtn).toBeDisabled();
  await expect(newWfWithdrawnBtn).toContainText("철회됨");

  if (shotDir) {
    for (const [width, height, label] of [
      [1280, 800, "1280x800"],
      [320, 640, "320x640"],
    ] as const) {
      await page.setViewportSize({ width, height });
      for (const theme of ["light", "dark"] as const) {
        await applyTheme(theme);
        if (width < 768) {
          await openWorkflowDisclosure();
        }
        const btn = page.getByTestId("workflow-skill-toggle-grilling");
        await expect(btn).toBeVisible();
        await btn.evaluate((el) => el.scrollIntoView({ block: "center" }));
        expect(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
          ),
        ).toBe(true);
        await page.screenshot({
          path: join(shotDir, `workflow-builder-withdrawn-${label}-${theme}.png`),
          animations: "disabled",
        });
      }
    }
    await page.setViewportSize({ width: 1280, height: 800 });
    await applyTheme("light");
  }

  await page.goto(`${server.url}/bots/${encodeURIComponent(botId)}`);
  await openWorkflowDisclosure();
  const legacyWfName = page.getByTestId(`workflow-name-${legacyWorkflowId}`);
  await expect(legacyWfName).toBeVisible();
  await legacyWfName
    .locator("xpath=ancestor::div[contains(@class,'flex-wrap')][1]")
    .getByRole("button", { name: "편집" })
    .click();
  await expect(page.getByTestId("workflow-editor-panel")).toBeVisible();
  const editWfWithdrawnBtn = page.getByTestId("workflow-skill-toggle-grilling");
  await expect(editWfWithdrawnBtn).toBeEnabled();
  await editWfWithdrawnBtn.click();
  await expect(editWfWithdrawnBtn).toBeDisabled();
  const saveWfPromise = page.waitForResponse(
    (r) =>
      new URL(r.url()).pathname ===
        `/api/bots/${encodeURIComponent(botId)}/workflows/${encodeURIComponent(legacyWorkflowId)}` &&
      (r.request().method() === "PUT" || r.request().method() === "PATCH"),
  );
  await page.getByTestId("workflow-save-btn").click();
  expect((await saveWfPromise).status()).toBeLessThan(300);

  const wfListRes = await page.request.fetch(
    `${server.url}/api/bots/${encodeURIComponent(botId)}/workflows`,
    { headers: auth() },
  );
  expect(wfListRes.status()).toBe(200);
  const wfListBody = (await wfListRes.json()) as {
    workflows: Array<{ workflowId: string; skillIds: string[] }>;
  };
  const updatedWf = wfListBody.workflows.find((w) => w.workflowId === legacyWorkflowId);
  expect(updatedWf?.skillIds).toEqual([]);
});
