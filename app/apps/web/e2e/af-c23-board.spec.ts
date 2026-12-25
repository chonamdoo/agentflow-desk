import { appendFileSync, existsSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Snapshot } from "@codeden/contracts";
import { expect, type Page, test } from "@playwright/test";
import { requestedAfWrites } from "./support/af-calls";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type PageTraffic, proxyPageTraffic } from "./support/proxied-server";
import { type E2eServer, startE2eServer } from "./support/server";

interface ExternalAfStubCallRecord {
  seq: number;
  kind: "read" | "write";
  argv: string[];
  exe: string;
  code: number;
  human: boolean;
}

const UUIDV7_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;

function readExternalAfStubCalls(server: E2eServer): ExternalAfStubCallRecord[] {
  const callsFile = join(server.home, "af-calls.jsonl");
  if (!existsSync(callsFile)) return [];
  return readFileSync(callsFile, "utf-8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
}

function readExternalAfStubWriteCalls(server: E2eServer): ExternalAfStubCallRecord[] {
  return requestedAfWrites(readExternalAfStubCalls(server));
}

function seedBoard(server: E2eServer, snapshot: Record<string, unknown>) {
  const tmp = join(server.afStateDir, "board.seed.json");
  writeFileSync(tmp, JSON.stringify(snapshot));
  renameSync(tmp, join(server.afStateDir, "board.json"));
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "fixture_seeded" })}\n`,
  );
}

async function openProjectWorkTab(page: Page, server: E2eServer, projectId: string) {
  await page.goto(server.launchUrl);
  const origin = new URL(server.launchUrl).origin;
  await page.goto(`${origin}/projects/${projectId}?tab=work`);
}

function flagValue(argv: readonly string[], flag: string): string | undefined {
  const idx = argv.indexOf(flag);
  return idx >= 0 ? argv[idx + 1] : undefined;
}

function parseStartReceipt(rawReceipt: { origin?: string; run?: string; stdout?: string }) {
  const parsedStdout = rawReceipt.stdout
    ? (JSON.parse(rawReceipt.stdout.trim().split("\n", 1)[0] ?? "{}") as {
        origin?: string;
        run?: string;
      })
    : {};
  return {
    origin: rawReceipt.origin ?? parsedStdout.origin ?? "",
    run: rawReceipt.run ?? parsedStdout.run ?? "",
  };
}

test.describe("C23 web board against real af-desk-server with external af-stub executor (#834)", () => {
  let server: E2eServer;
  let traffic: PageTraffic;
  const proxied = () => ({ ...server, launchUrl: traffic.proxy.rewriteUrl(server.launchUrl) });

  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      useAfStub: true,
      env: withClaudeDiscovery,
    });
    traffic = await proxyPageTraffic(() => server.url);
    const headers = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };
    const setupRes = await fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers,
      body: "{}",
    });
    expect(setupRes.ok, await setupRes.text()).toBe(true);
    const language = await fetch(`${server.url}/api/settings`, {
      method: "PATCH",
      headers,
      body: JSON.stringify({ appearance: { language: "ko" } }),
    });
    expect(language.ok, await language.text()).toBe(true);
  });

  test.afterAll(async () => {
    await traffic?.proxy.close();
    await server?.stop();
  });

  test("enforces real-server policy/auth/read-only/revocation/hold/offline 0-side-effect guards, paused-cache submit block, inherited args, continuous created-run lifecycle, and run.done truth", async ({
    page,
    browser,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const headers = { authorization: `Bearer ${server.token}` };
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "C23 Board Repo", path: server.repo },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { project } = (await created.json()) as { project: { id: string; path: string } };
    const afProjectId = "proj-c23-e2e";

    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: afProjectId,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            cards: [],
            runs: [],
            requests: [],
            scope: { grade: "A", root: project.path },
            control: { hold: null },
          },
        },
      ],
    });

    const refreshed = await page.request.post(`${server.url}/api/providers/claude/refresh-models`, {
      headers,
      data: {},
    });
    expect(refreshed.ok(), await refreshed.text()).toBe(true);

    const disablePatch = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: {
        providers: {
          disabled: ["claude", "codex"],
          agent: { provider: "auto" },
        },
      },
    });
    expect(disablePatch.ok(), await disablePatch.text()).toBe(true);

    const autoProjPatch = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "auto" },
    });
    expect(autoProjPatch.ok(), await autoProjPatch.text()).toBe(true);

    const snapshotHolder: { value: ReturnType<typeof Snapshot.parse> | null } = { value: null };
    await expect
      .poll(
        async () => {
          const rawSnapshotRes = await page.request.get(`${server.url}/api/snapshot`, { headers });
          if (!rawSnapshotRes.ok()) return false;
          const parsed = Snapshot.parse(await rawSnapshotRes.json());
          if (!parsed.projects.some((p) => p.id === afProjectId)) return false;
          snapshotHolder.value = parsed;
          return true;
        },
        { timeout: 10000 },
      )
      .toBe(true);
    const liveSnapshot = snapshotHolder.value;
    expect(liveSnapshot).not.toBeNull();
    if (!liveSnapshot) {
      throw new Error(`Expected snapshot to contain ${afProjectId}`);
    }
    expect(Array.isArray(liveSnapshot.providers)).toBe(true);
    const liveAgyDescriptor = liveSnapshot.providers?.find((p) => p.id === "agy");
    const liveClaudeDescriptor = liveSnapshot.providers?.find((p) => p.id === "claude");
    const liveCodexDescriptor = liveSnapshot.providers?.find((p) => p.id === "codex");
    expect(liveAgyDescriptor?.enabled).toBe(true);
    expect(liveAgyDescriptor?.capabilities?.afCodingDelegation).toBe(false);
    expect(liveClaudeDescriptor?.enabled).toBe(false);
    expect(liveClaudeDescriptor?.capabilities?.afCodingDelegation).toBe(true);
    expect(liveCodexDescriptor?.enabled).toBe(false);
    expect(liveCodexDescriptor?.capabilities?.afCodingDelegation).toBe(true);

    await openProjectWorkTab(page, proxied(), afProjectId);

    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-start-dialog")).toBeVisible();
    const providerSelect = page.getByTestId("af-task-provider-select");
    await expect(providerSelect).toHaveValue("agy");
    await expect(page.getByTestId("af-start-provider-blocked")).toHaveAttribute(
      "data-block-code",
      "unsupported_af_coding_provider",
    );
    await expect(page.getByTestId("af-start-provider-blocked")).toContainText(
      "자동 대체하지 않습니다",
    );
    await expect(page.getByTestId("af-start-dialog-submit")).toBeDisabled();

    await providerSelect.selectOption("claude");
    await expect(page.getByTestId("af-start-provider-blocked")).toHaveAttribute(
      "data-block-code",
      "provider_disabled",
    );
    await expect(page.getByTestId("af-start-dialog-submit")).toBeDisabled();

    const agyApiRes = await page.request.post(`${server.url}/api/af/start`, {
      headers,
      data: {
        project: afProjectId,
        title: "Agy direct call while agy is sole enabled provider",
        task: "Should be refused as unsupported_af_coding_provider by real af-desk-server",
        provider: "agy",
      },
    });
    expect(agyApiRes.status()).toBe(400);
    const agyApiJson = (await agyApiRes.json()) as { error?: { code?: string } };
    expect(agyApiJson.error?.code).toBe("unsupported_af_coding_provider");

    const disabledClaudeApiRes = await page.request.post(`${server.url}/api/af/start`, {
      headers,
      data: {
        project: afProjectId,
        title: "Disabled claude direct call",
        task: "Should be refused by real af-desk-server policy",
        provider: "claude",
      },
    });
    expect(disabledClaudeApiRes.ok()).toBe(false);
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(0);

    const disableAllPatch = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { providers: { disabled: ["claude", "codex", "agy"] } },
    });
    expect(disableAllPatch.ok(), await disableAllPatch.text()).toBe(true);
    await page.goto(`${traffic.proxy.origin}/projects/${afProjectId}?tab=work`);
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-task-provider-select")).toHaveValue("");
    await expect(page.getByTestId("af-start-provider-blocked")).toHaveAttribute(
      "data-block-code",
      "all_providers_disabled",
    );
    await expect(page.getByTestId("af-start-dialog-submit")).toBeDisabled();
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(0);

    const enablePatch = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { providers: { disabled: [] } },
    });
    expect(enablePatch.ok(), await enablePatch.text()).toBe(true);

    await page.goto(`${traffic.proxy.origin}/projects/${afProjectId}?tab=work`);
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-start-dialog")).toBeVisible();
    await expect(page.getByTestId("af-start-flow-chip-bugfix")).toBeVisible();
    await expect(page.getByTestId("af-start-dialog-submit")).toBeEnabled();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();

    await page.context().setOffline(true);
    try {
      await page.getByTestId("af-action-new-task").click();
      await expect(page.getByTestId("af-start-dialog")).toBeVisible();
      await expect(page.getByTestId("af-start-compositions-paused")).toBeVisible();
      await expect(page.getByTestId("af-start-dialog-submit")).toBeDisabled();
      expect(readExternalAfStubWriteCalls(server)).toHaveLength(0);
    } finally {
      await page.context().setOffline(false);
    }
    await expect(page.getByTestId("af-start-compositions-paused")).toBeHidden();
    await expect(page.getByTestId("af-start-dialog-submit")).toBeEnabled();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();

    const pairRes = await page.request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(pairRes.ok(), await pairRes.text()).toBe(true);
    const pairJson = (await pairRes.json()) as { code: string };
    expect(pairJson.code).toBeTruthy();

    const exchangeRes = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: {
        code: pairJson.code,
        scope: "mobile:readonly",
        deviceName: "c23-readonly-e2e",
      },
    });
    expect(exchangeRes.ok(), await exchangeRes.text()).toBe(true);
    const readonlySession = (await exchangeRes.json()) as {
      sessionId: string;
      sessionToken: string;
      scope: string;
      boundHost: string;
    };
    expect(readonlySession.scope).toBe("mobile:readonly");
    const readonlyBaseUrl = `http://${readonlySession.boundHost}`;
    const readonlyHeaders = {
      authorization: `Bearer ${readonlySession.sessionToken}`,
      "content-type": "application/json",
    };

    const readonlySnapRes = await fetch(`${readonlyBaseUrl}/api/snapshot`, {
      headers: readonlyHeaders,
    });
    expect(readonlySnapRes.status).toBe(200);

    const readonlyStartRes = await fetch(`${readonlyBaseUrl}/api/af/start`, {
      method: "POST",
      headers: readonlyHeaders,
      body: JSON.stringify({
        project: afProjectId,
        title: "Readonly start attempt",
        task: "Must be denied with 403",
        provider: "claude",
      }),
    });
    expect(readonlyStartRes.status).toBe(403);

    const readonlyResumeRes = await fetch(`${readonlyBaseUrl}/api/af/resume`, {
      method: "POST",
      headers: readonlyHeaders,
      body: JSON.stringify({ project: afProjectId, run: "0190a1b2-c3d4-7e5f-8a9b-000000000001" }),
    });
    expect(readonlyResumeRes.status).toBe(403);
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(0);

    const revokeRes = await page.request.delete(
      `${server.url}/api/network/devices/${readonlySession.sessionId}`,
      { headers },
    );
    expect(revokeRes.ok(), await revokeRes.text()).toBe(true);

    const revokedStartRes = await fetch(`${readonlyBaseUrl}/api/af/start`, {
      method: "POST",
      headers: readonlyHeaders,
      body: JSON.stringify({
        project: afProjectId,
        title: "Revoked token start attempt",
        task: "Must be denied with 401",
        provider: "claude",
      }),
    });
    expect(revokedStartRes.status).toBe(401);

    const revokedResumeRes = await fetch(`${readonlyBaseUrl}/api/af/resume`, {
      method: "POST",
      headers: readonlyHeaders,
      body: JSON.stringify({ project: afProjectId, run: "0190a1b2-c3d4-7e5f-8a9b-000000000001" }),
    });
    expect(revokedResumeRes.status).toBe(401);
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(0);

    const claudeProjPatch = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "claude" },
    });
    expect(claudeProjPatch.ok(), await claudeProjPatch.text()).toBe(true);

    await page.goto(`${traffic.proxy.origin}/projects/${afProjectId}?tab=work`);
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-task-provider-select")).toHaveValue("claude");
    await page.getByTestId("af-start-flow-chip-bugfix").click();
    await expect(page.getByTestId("af-task-composition-select")).toHaveValue("bugfix");
    await page.getByTestId("af-task-model-select").selectOption(discoveredModel);
    await page.getByTestId("af-task-effort-select").selectOption("high");
    await expect(page.getByTestId("af-start-managed-notice")).toBeVisible();
    await page.getByTestId("af-task-title-input").fill("Claude inherited workflow model effort");
    await page
      .getByTestId("af-task-desc-input")
      .fill("Verify inherited claude provider with bugfix workflow, discovered model, and effort");

    const [claudeStartRes] = await Promise.all([
      page.waitForResponse(
        (res) => res.url().endsWith("/api/af/start") && res.request().method() === "POST",
      ),
      page.getByTestId("af-start-dialog-submit").click(),
    ]);
    expect(claudeStartRes.ok(), await claudeStartRes.text()).toBe(true);
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();
    const claudeReceipt = parseStartReceipt(
      (await claudeStartRes.json()) as { origin?: string; run?: string; stdout?: string },
    );
    expect(claudeReceipt.origin).toMatch(/^desk:/);
    expect(claudeReceipt.run).toMatch(UUIDV7_RE);
    await expect(
      page.getByTestId(`af-card-${claudeReceipt.origin}`).getByTestId("af-card-state"),
    ).toHaveText("WORKING");

    const claudeStartArgv = readExternalAfStubWriteCalls(server)
      .filter((call) => call.argv[0] === "start")
      .map((call) => call.argv);
    expect(claudeStartArgv).toHaveLength(1);
    expect(flagValue(claudeStartArgv[0] ?? [], "--provider")).toBe("claude");
    expect(flagValue(claudeStartArgv[0] ?? [], "--composition")).toBe("bugfix");
    expect(flagValue(claudeStartArgv[0] ?? [], "--model")).toBe(`worker=claude:${discoveredModel}`);
    expect(flagValue(claudeStartArgv[0] ?? [], "--effort")).toBe("worker=high");
    expect(claudeStartArgv[0]).toContain("--managed");

    const codexProjPatch = await page.request.patch(`${server.url}/api/projects/${project.id}`, {
      headers,
      data: { defaultProvider: "codex" },
    });
    expect(codexProjPatch.ok(), await codexProjPatch.text()).toBe(true);

    await page.goto(`${traffic.proxy.origin}/projects/${afProjectId}?tab=work`);
    await page.getByTestId("af-action-new-task").click();
    await expect(page.getByTestId("af-task-provider-select")).toHaveValue("codex");
    await expect(page.getByTestId("af-start-codex-model-hidden")).toBeVisible();
    await page.getByTestId("af-task-title-input").fill("Codex inherited host worker");
    await page.getByTestId("af-task-desc-input").fill("Verify continuous lifecycle on started run");

    const [codexStartRes] = await Promise.all([
      page.waitForResponse(
        (res) => res.url().endsWith("/api/af/start") && res.request().method() === "POST",
      ),
      page.getByTestId("af-start-dialog-submit").click(),
    ]);
    expect(codexStartRes.ok(), await codexStartRes.text()).toBe(true);
    await expect(page.getByTestId("af-start-dialog")).toBeHidden();
    const codexReceipt = parseStartReceipt(
      (await codexStartRes.json()) as { origin?: string; run?: string; stdout?: string },
    );
    expect(codexReceipt.origin).toMatch(/^desk:/);
    expect(codexReceipt.run).toMatch(UUIDV7_RE);
    expect(codexReceipt.run).not.toBe(claudeReceipt.run);

    const startArgvs = readExternalAfStubWriteCalls(server)
      .filter((call) => call.argv[0] === "start")
      .map((call) => call.argv);
    expect(startArgvs).toHaveLength(2);
    expect(flagValue(startArgvs[1] ?? [], "--provider")).toBe("codex");
    expect(flagValue(startArgvs[1] ?? [], "--composition")).toBe("core-stage1");
    expect(startArgvs[1]).not.toContain("--managed");
    expect(startArgvs[1]).not.toContain("--model");

    const createdCard = page.getByTestId(`af-card-${codexReceipt.origin}`);
    await expect(createdCard).toBeVisible();
    await expect(createdCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(createdCard.getByTestId(`af-card-select-run-${codexReceipt.run}`)).toBeVisible();
    const originalViewport = page.viewportSize();
    await page.setViewportSize({ width: 390, height: 844 });
    for (const control of [
      createdCard.getByTestId(`af-card-title-${codexReceipt.origin}`),
      createdCard.getByTestId(`af-card-select-run-${codexReceipt.run}`),
    ]) {
      await control.click({ trial: true });
      const size = await control.evaluate((el) => ({
        width: el.clientWidth,
        overflow: el.scrollWidth - el.clientWidth,
      }));
      expect(size.width).toBeGreaterThanOrEqual(44);
      expect(size.overflow).toBe(0);
    }
    if (originalViewport) await page.setViewportSize(originalViewport);

    await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/af/hold") && res.status() === 200),
      page.getByTestId("af-hold-button-pause").click(),
    ]);
    await expect(page.getByTestId("af-hold-banner")).toBeVisible();
    await expect(createdCard.getByTestId("af-card-state")).toHaveText("PAUSED");
    await expect(createdCard.getByTestId("af-action-resume")).toHaveCount(0);

    await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/af/hold") && res.status() === 200),
      page.getByTestId("af-hold-clear").click(),
    ]);
    await expect(page.getByTestId("af-hold-banner")).toHaveCount(0);
    await expect(createdCard.getByTestId("af-card-state")).toHaveText("IDLE");

    await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/af/pause") && res.status() === 200),
      createdCard.getByTestId("af-action-pause").click(),
    ]);
    await expect(createdCard.getByTestId("af-card-state")).toHaveText("PAUSED");

    const writesBeforeReadonlyUi = readExternalAfStubWriteCalls(server).length;
    const roUiPairRes = await page.request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(roUiPairRes.ok(), await roUiPairRes.text()).toBe(true);
    const roUiPairJson = (await roUiPairRes.json()) as { code: string };
    const roUiExchangeRes = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: {
        code: roUiPairJson.code,
        scope: "mobile:readonly",
        deviceName: "c23-readonly-ui-e2e",
      },
    });
    expect(roUiExchangeRes.ok(), await roUiExchangeRes.text()).toBe(true);
    const roUiSession = (await roUiExchangeRes.json()) as {
      sessionId: string;
      sessionToken: string;
      scope: string;
      boundHost: string;
    };
    expect(roUiSession.scope).toBe("mobile:readonly");

    const readonlyContext = await browser.newContext({
      extraHTTPHeaders: { authorization: `Bearer ${roUiSession.sessionToken}` },
    });
    try {
      const readonlyPage = await readonlyContext.newPage();
      await readonlyPage.goto(`http://${roUiSession.boundHost}/projects/${afProjectId}?tab=work`, {
        waitUntil: "domcontentloaded",
      });
      const readonlyCard = readonlyPage.getByTestId(`af-card-${codexReceipt.origin}`);
      await expect(readonlyCard).toBeVisible();
      await expect(readonlyCard.getByTestId("af-card-state")).toHaveText("PAUSED");

      const [roResumeRes] = await Promise.all([
        readonlyPage.waitForResponse((res) => res.url().endsWith("/api/af/resume")),
        readonlyCard.getByTestId("af-action-resume").click(),
      ]);
      expect(roResumeRes.status()).toBe(403);
      await expect(readonlyPage.getByTestId("af-board-readonly-banner")).toBeVisible();
      await expect(readonlyPage.getByTestId("af-action-new-task")).toBeDisabled();
      await expect(readonlyCard.getByTestId("af-action-resume")).toBeDisabled();
      await expect(readonlyCard.getByTestId("af-action-abort")).toBeDisabled();
      await expect(readonlyCard.getByTestId("af-card-state")).toHaveText("PAUSED");
      expect(readExternalAfStubWriteCalls(server)).toHaveLength(writesBeforeReadonlyUi);
    } finally {
      await readonlyContext.close();
      await page.request.delete(`${server.url}/api/network/devices/${roUiSession.sessionId}`, {
        headers,
      });
    }

    const writesBeforeRevokedUi = readExternalAfStubWriteCalls(server).length;
    await expect(page.locator("html")).toHaveAttribute("lang", "ko");
    await page.context().clearCookies();
    const [revokedUiResumeRes] = await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/af/resume")),
      createdCard.getByTestId("af-action-resume").click(),
    ]);
    expect(revokedUiResumeRes.status()).toBe(401);
    await expect(
      page.getByRole("heading", { name: "호스트 접속 링크로 다시 연결하세요", exact: true }),
    ).toBeVisible();
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(writesBeforeRevokedUi);

    await openProjectWorkTab(page, proxied(), afProjectId);
    await expect(createdCard.getByTestId("af-card-state")).toHaveText("PAUSED");
    await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/af/resume") && res.status() === 200),
      createdCard.getByTestId("af-action-resume").click(),
    ]);
    await expect(createdCard.getByTestId("af-card-state")).toHaveText("IDLE");

    const writesBeforeOffline = readExternalAfStubWriteCalls(server).length;
    await page.context().setOffline(true);
    await createdCard.getByTestId("af-action-abort").click();
    await expect(page.getByTestId("af-request-banner")).toHaveAttribute(
      "data-banner-state",
      "unknown",
    );
    await expect(page.getByTestId("af-request-banner-retry")).toBeVisible();
    expect(readExternalAfStubWriteCalls(server)).toHaveLength(writesBeforeOffline);
    await expect(createdCard.getByTestId("af-card-state")).toHaveText("IDLE");

    await page.context().setOffline(false);
    await Promise.all([
      page.waitForResponse(
        (res) => res.url().endsWith("/api/af/abort-run") && res.status() === 200,
      ),
      page.getByTestId("af-request-banner-retry").click(),
    ]);
    await expect(createdCard.getByTestId("af-card-state")).toHaveText("CANCELLED");

    const allWriteCalls = readExternalAfStubWriteCalls(server);
    expect(allWriteCalls).toHaveLength(writesBeforeOffline + 1);
    expect(allWriteCalls).toContainEqual(
      expect.objectContaining({ argv: ["pause", "--run", codexReceipt.run], code: 0 }),
    );
    expect(allWriteCalls).toContainEqual(
      expect.objectContaining({ argv: ["resume", "--run", codexReceipt.run], code: 0 }),
    );
    expect(allWriteCalls.filter((call) => call.argv[0] === "abort")).toEqual([
      expect.objectContaining({
        argv: ["abort", "--run", codexReceipt.run],
        code: 0,
        human: true,
      }),
    ]);

    const prSha = "0123456789abcdef0123456789abcdef01234567";
    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: afProjectId,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            prs: [
              {
                run: "run-c23-pr-open",
                sha: prSha,
                url: "https://github.com/org/repo/pull/834",
                merged: false,
              },
            ],
            cards: [
              {
                key: "card:c23-self-report",
                origin: "card:c23-self-report",
                title: "Self-report DONE without run.done",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-1",
                run: "run-c23-truth",
                card_state: "DONE",
              },
              {
                key: "card:c23-ready-no-run",
                origin: "card:c23-ready-no-run",
                title: "READY_TO_MERGE with missing runs row",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-2",
                run: "run-c23-missing",
                card_state: "READY_TO_MERGE",
              },
              {
                key: "card:c23-pr-open-live",
                origin: "card:c23-pr-open-live",
                title: "PR_OPEN while desired=live",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-3",
                run: "run-c23-pr-open",
                card_state: "PR_OPEN",
              },
            ],
            runs: [
              {
                run: "run-c23-truth",
                desired: "live",
                intent_pending: false,
                origin: "card:c23-self-report",
                request_id: "req-c23-1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-c23-truth"),
                card_state: "DONE",
              },
              {
                run: "run-c23-pr-open",
                desired: "live",
                intent_pending: false,
                origin: "card:c23-pr-open-live",
                request_id: "req-c23-3",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-c23-pr-open"),
                card_state: "PR_OPEN",
              },
            ],
            requests: [],
            scope: { grade: "A", root: project.path },
            control: { hold: null },
          },
        },
      ],
    });

    const truthCard = page.getByTestId("af-card-card:c23-self-report");
    await expect(truthCard).toBeVisible();
    await expect(truthCard).toHaveAttribute("data-run-done", "false");
    await expect(truthCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(truthCard.getByTestId("af-card-run-done-missing")).toBeVisible();
    await expect(truthCard.getByTestId("af-action-publish")).toHaveCount(0);
    await expect(truthCard.getByTestId("af-action-gc")).toHaveCount(0);

    const missingRunCard = page.getByTestId("af-card-card:c23-ready-no-run");
    await expect(missingRunCard).toHaveAttribute("data-run-done", "false");
    await expect(missingRunCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(missingRunCard.getByTestId("af-action-publish")).toHaveCount(0);

    const prOpenCard = page.getByTestId("af-card-card:c23-pr-open-live");
    await expect(prOpenCard).toHaveAttribute("data-run-done", "false");
    await expect(prOpenCard.getByTestId("af-card-state")).toHaveText("WORKING");
    await expect(prOpenCard.getByTestId("af-card-run-done-missing")).toContainText("PR_OPEN");
    await expect(prOpenCard.getByTestId("af-card-pr-link")).toHaveCount(0);
    await expect(prOpenCard.getByTestId("af-action-merge")).toHaveCount(0);

    const stateFilter = page.getByTestId("af-task-state-filter");
    await stateFilter.selectOption("WORKING");
    await expect(page.getByTestId("af-card-state")).toHaveText(["WORKING", "WORKING", "WORKING"]);
    await expect(truthCard.getByTestId("af-card-run-done-missing")).toBeVisible();
    await stateFilter.selectOption("");

    await truthCard.getByTestId("af-card-select-run-run-c23-truth").click();
    const runPanel = page.getByTestId("af-run-panel");
    await expect(runPanel).toHaveAttribute("data-run-done", "false");
    await expect(runPanel.getByTestId("af-run-panel-state")).toHaveText("WORKING");
    await expect(runPanel.getByTestId("af-run-done-missing")).toBeVisible();

    seedBoard(server, {
      schema: "af-board/1",
      state_root: server.afStateDir,
      projects: [
        {
          id: afProjectId,
          path: project.path,
          kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
          board: {
            prs: [
              {
                run: "run-c23-pr-open",
                sha: prSha,
                url: "https://github.com/org/repo/pull/834",
                merged: false,
              },
            ],
            cards: [
              {
                key: "card:c23-self-report",
                origin: "card:c23-self-report",
                title: "Self-report DONE without run.done",
                provider: "claude",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-1",
                run: "run-c23-truth",
                card_state: "READY_TO_MERGE",
              },
              {
                key: "card:c23-pr-open-live",
                origin: "card:c23-pr-open-live",
                title: "PR_OPEN while desired=live",
                provider: "local-llm",
                host: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
                request_id: "req-c23-3",
                run: "run-c23-pr-open",
                card_state: "PR_OPEN",
              },
            ],
            runs: [
              {
                run: "run-c23-truth",
                desired: "done",
                intent_pending: false,
                origin: "card:c23-self-report",
                request_id: "req-c23-1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-c23-truth"),
                card_state: "READY_TO_MERGE",
              },
              {
                run: "run-c23-pr-open",
                desired: "done",
                intent_pending: false,
                origin: "card:c23-pr-open-live",
                request_id: "req-c23-3",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                worktree: join(project.path, "wt", "run-c23-pr-open"),
                card_state: "PR_OPEN",
              },
            ],
            requests: [],
            scope: { grade: "A", root: project.path },
            control: { hold: null },
          },
        },
      ],
    });

    await expect(truthCard).toHaveAttribute("data-run-done", "true");
    await expect(truthCard.getByTestId("af-card-state")).toHaveText("READY_TO_MERGE");
    await expect(truthCard.getByTestId("af-card-run-done-missing")).toHaveCount(0);
    await expect(truthCard.getByTestId("af-action-publish")).toBeVisible();
    await expect(runPanel).toHaveAttribute("data-run-done", "true");
    await expect(runPanel.getByTestId("af-run-panel-state")).toHaveText("READY_TO_MERGE");
    await expect(runPanel.getByTestId("af-run-done-missing")).toHaveCount(0);

    await expect(prOpenCard).toHaveAttribute("data-run-done", "true");
    await expect(prOpenCard.getByTestId("af-card-state")).toHaveText("PR_OPEN");
    await expect(prOpenCard.getByTestId("af-card-pr-link")).toBeVisible();
    const mergeButton = prOpenCard.getByTestId("af-action-merge");
    await expect(mergeButton).toBeVisible();
    await expect(prOpenCard).toContainText("local-llm");

    const mergeCalls = () =>
      readExternalAfStubWriteCalls(server).filter((call) => call.argv[0] === "merge");
    const movedSha = "89abcdef0123456789abcdef0123456789abcdef";
    for (const [index, [github, code, reason]] of (
      [
        [{ head: movedSha, confirmed: false }, 2, "sha_mismatch"],
        [{ head: prSha, confirmed: false }, 4, "병합됐는지 확인하지 못했어요"],
      ] as const
    ).entries()) {
      writeFileSync(join(server.afStateDir, "github-pr.json"), JSON.stringify(github));
      const [mergeResponse] = await Promise.all([
        page.waitForResponse((res) => res.url().endsWith("/api/af/merge")),
        mergeButton.click(),
      ]);
      expect(mergeResponse.request().postDataJSON()).toEqual({
        project: afProjectId,
        run: "run-c23-pr-open",
        expect: prSha,
      });
      expect(mergeResponse.status(), await mergeResponse.text()).toBe(200);
      expect((await mergeResponse.json()).code).toBe(code);
      await expect(page.getByText(new RegExp(reason))).toBeVisible();
      await expect(page.getByText("머지를 요청했습니다.")).toHaveCount(0);
      expect(mergeCalls()).toHaveLength(index + 1);
      expect(mergeCalls().at(-1)).toMatchObject({
        argv: ["merge", "--run", "run-c23-pr-open", "--expect", prSha],
        code,
        human: true,
      });
      await expect(mergeButton).toBeEnabled();
    }

    await prOpenCard.getByTestId("af-card-select-run-run-c23-pr-open").click();
    const [initialNodesRes] = await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/qa/nodes") && res.status() === 200),
      runPanel.getByTestId("af-run-tab-qa").click(),
    ]);
    expect((await initialNodesRes.json()).anyOnline).toBe(false);
    const nodeStatusBar = runPanel.getByTestId("qa-node-status-bar");
    await expect(nodeStatusBar).toHaveAttribute("data-node-status", "offline");
    await expect(nodeStatusBar).toContainText("QA 노드 오프라인");
    await expect(runPanel.getByTestId("qa-create-btn")).toBeDisabled();

    const otherNodeRes = await page.request.post(`${server.url}/api/qa-node/register`, {
      headers,
      data: {
        nodeId: "e2e-qa-other-project",
        sessionId: "e2e-qa-sess-other",
        label: "Other Project QA Mac",
        platforms: ["android", "ios"],
        projectIds: ["other-project-only"],
        simulators: [
          { platform: "android", udidOrAvd: "other-android-1" },
          { platform: "ios", udidOrAvd: "other-ios-1" },
        ],
      },
    });
    expect(otherNodeRes.status(), await otherNodeRes.text()).toBe(200);

    await runPanel.getByTestId("af-run-tab-overview").click();
    const [otherNodesRes] = await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/qa/nodes") && res.status() === 200),
      runPanel.getByTestId("af-run-tab-qa").click(),
    ]);
    expect((await otherNodesRes.json()).anyOnline).toBe(true);
    await expect(nodeStatusBar).toHaveAttribute("data-node-status", "offline");
    await expect(runPanel.getByTestId("qa-create-btn")).toBeDisabled();

    const currentNodeRes = await page.request.post(`${server.url}/api/qa-node/register`, {
      headers,
      data: {
        nodeId: "e2e-qa-current-project",
        sessionId: "e2e-qa-sess-current",
        label: "E2E QA Runner",
        platforms: ["android", "ios"],
        projectIds: [afProjectId],
        simulators: [
          { platform: "android", udidOrAvd: "e2e-android-1" },
          { platform: "ios", udidOrAvd: "e2e-ios-1" },
        ],
      },
    });
    expect(currentNodeRes.status(), await currentNodeRes.text()).toBe(200);

    const heartbeatRes = await page.request.post(`${server.url}/api/qa-node/heartbeat`, {
      headers,
      data: { nodeId: "e2e-qa-current-project" },
    });
    expect(heartbeatRes.status(), await heartbeatRes.text()).toBe(200);

    await runPanel.getByTestId("af-run-tab-overview").click();
    await Promise.all([
      page.waitForResponse((res) => res.url().endsWith("/api/qa/nodes") && res.status() === 200),
      runPanel.getByTestId("af-run-tab-qa").click(),
    ]);
    await expect(nodeStatusBar).toHaveAttribute("data-node-status", "online");
    await expect(nodeStatusBar).toContainText("E2E QA Runner");
    await expect(nodeStatusBar).toContainText("Android · iOS");
    await expect(runPanel.getByTestId("qa-create-btn")).toBeEnabled();

    await runPanel.getByTestId("af-run-tab-overview").click();
    let releaseHeldNodes!: () => void;
    const heldNodesReleased = new Promise<void>((resolve) => {
      releaseHeldNodes = resolve;
    });
    let markNodesHeld!: () => void;
    const nodesHeld = new Promise<void>((resolve) => {
      markNodesHeld = resolve;
    });
    let holdPending = true;
    const releaseNodesRule = traffic.onPageRequest("/api/qa/nodes", async (ctx) => {
      if (!holdPending || ctx.method !== "GET") return undefined;
      holdPending = false;
      markNodesHeld();
      await heldNodesReleased;
      return undefined;
    });
    try {
      const heldRequest = page.waitForRequest(
        (req) => req.method() === "GET" && new URL(req.url()).pathname === "/api/qa/nodes",
      );
      await runPanel.getByTestId("af-run-tab-qa").click();
      const heldNodesRequest = await heldRequest;
      await nodesHeld;
      await expect(runPanel.getByTestId("qa-create-btn")).toBeDisabled();
      await expect(
        runPanel.locator('[data-testid="qa-node-status-bar"][data-node-status="online"]'),
      ).toHaveCount(0);

      const freshNodesResponse = page.waitForResponse((res) => res.request() === heldNodesRequest);
      releaseHeldNodes();
      const freshNodesRes = await freshNodesResponse;
      expect(freshNodesRes.status()).toBe(200);
      expect((await freshNodesRes.json()).anyOnline).toBe(true);
    } finally {
      releaseHeldNodes();
      releaseNodesRule();
    }
    await expect(nodeStatusBar).toHaveAttribute("data-node-status", "online");
    await expect(nodeStatusBar).toContainText("E2E QA Runner");
    await expect(nodeStatusBar).toContainText("Android · iOS");
    await expect(runPanel.getByTestId("qa-create-btn")).toBeEnabled();

    expect(pageErrors).toEqual([]);
  });
});
