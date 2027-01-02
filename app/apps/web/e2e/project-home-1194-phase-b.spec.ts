import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue, readComposerValue } from "./support/composer";
import { LOST_CONNECTION, type ProxiedServer, startProxiedServer } from "./support/proxied-server";

const SESSION_TOGGLE_REPLY = [
  "세션 체크리스트를 확인해 주세요.",
  "<a2ui>",
  "$/checked = false",
  "root = Card(Column([",
  '  Text("세션 체크리스트"),',
  '  CheckBox("세션 사전 점검", $/checked)',
  "]))",
  "</a2ui>",
].join("\n");

const INITIAL_DOC_CONTENT = [
  "# 가을 행사 준비 메모",
  "",
  "오후 2시 본행사 리허설 일정과 안내문 초안입니다.",
].join("\n");

const UPDATED_DOC_CONTENT = [
  "# 가을 행사 준비 메모 (개정판)",
  "",
  "오후 3시로 본행사 시작 시각이 변경되었습니다.",
].join("\n");

function sha256Hex(content: string): string {
  return createHash("sha256").update(content, "utf8").digest("hex");
}

function writePhaseBProviderBin(base: string): string {
  const dir = join(base, "phase-b-providers");
  mkdirSync(dir, { recursive: true });
  const scriptPath = join(dir, "phase-b-provider.mjs");
  const script = `
import { readFileSync } from "node:fs";

const args = process.argv.slice(2);
const stdinText = (() => {
  try {
    return readFileSync(0, "utf8");
  } catch {
    return "";
  }
})();
const input = args.join(" ") + "\\n" + stdinText;

const text = input.includes("SESSION_TOGGLE_MARKER")
  ? ${JSON.stringify(SESSION_TOGGLE_REPLY)}
  : "ACK_PHASE_B_OK";

if (args.includes("exec")) {
  process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-phase-b-thread" }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text } }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");
} else {
  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-phase-b-session", result: text }) + "\\n");
}
`;
  writeFileSync(scriptPath, script, "utf8");
  const wrapperPath = join(dir, "claude");
  const escaped = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

function writeClaudeDefaultDiscoveryBin(base: string): string {
  const bin = join(base, "af-bin", "claude-discovery");
  const response = JSON.stringify({
    type: "control_response",
    response: {
      subtype: "success",
      request_id: "req_1",
      response: {
        models: [
          {
            value: "default",
            displayName: "Default (recommended)",
            supportedEffortLevels: ["low", "medium", "high"],
          },
        ],
      },
    },
  });
  writeFileSync(bin, `#!/bin/sh\nread -r line\necho '${response}'\n`, { mode: 0o755 });
  return bin;
}

let server: ProxiedServer;
let projectsRoot = "";

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

async function authenticateAndConfigureKo(page: Page): Promise<void> {
  await page.goto(server.launchUrl);
  await api(page, "POST", "/setup/complete", {});
  await api(page, "PATCH", "/settings", {
    appearance: { language: "ko" },
    autonomy: { default: "auto" },
    providers: {
      agent: { provider: "claude", model: "default", effort: "medium" },
      orchestrator: { provider: "claude", model: "default" },
      pm: { provider: "claude", model: "default" },
    },
  });
}

async function createIsolatedMaterialProject(
  page: Page,
  slug: string,
  name: string,
): Promise<{
  readonly projectId: string;
  readonly projectDir: string;
  readonly draftNotePath: string;
}> {
  const projectDir = join(projectsRoot, slug);
  mkdirSync(projectDir, { recursive: true });
  const draftNotePath = join(projectDir, "event-brief.md");
  writeFileSync(draftNotePath, INITIAL_DOC_CONTENT, "utf8");
  writeFileSync(
    join(projectDir, ".env"),
    "DUMMY_SECRET_TOKEN=phase-b-secret-placeholder\n",
    "utf8",
  );
  const created = await api<{ id?: string; project?: { id: string } }>(page, "POST", "/projects", {
    name,
    source: { type: "local", path: projectDir },
  });
  const projectId = created.project?.id ?? created.id ?? "";
  expect(projectId).toBeTruthy();
  return { projectId, projectDir, draftNotePath };
}

async function createChecklistBot(
  page: Page,
  requestedBotId: string,
  blockId: string,
): Promise<string> {
  const botRes = await api<{ bot?: { botId?: string }; botId?: string }>(page, "POST", "/bots", {
    botId: requestedBotId,
    slug: requestedBotId,
    displayName: "행사 체크리스트 봇",
    role: "ops",
    kind: "assistant",
    autonomyLevel: 1,
  });
  const botId = botRes.bot?.botId ?? botRes.botId ?? requestedBotId;
  const genuiRes = await page.request.fetch(
    `${server.url}/api/bots/${encodeURIComponent(botId)}/genui`,
    {
      method: "POST",
      headers: { authorization: `Bearer ${server.token}` },
      data: {
        blockId,
        content: {
          blockId,
          kind: "toggle_group",
          title: "행사 준비 체크리스트",
          toggles: [
            {
              id: "item-venue",
              label: "장소 계약 확인",
              detail: "계약서 최종 날인",
              enabled: false,
            },
            {
              id: "item-catering",
              label: "다과 주문 확정",
              detail: "참석 인원 재확인",
              enabled: false,
            },
          ],
        },
      },
    },
  );
  expect(genuiRes.status()).toBe(201);
  return botId;
}

test.describe("Issue #1194 Phase B real-server E2E", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    projectsRoot = realpathSync.native(mkdtempSync(join(tmpdir(), "afdesk-1194-phase-b-e2e-")));
    server = await startProxiedServer({
      useAfStub: true,
      env: (base, e2eEnv) => {
        const providerBin = writePhaseBProviderBin(base);
        const discoveryBin = writeClaudeDefaultDiscoveryBin(base);
        return {
          ...e2eEnv,
          AFDESK_TEST: "1",
          AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000b2",
          PATH: `${join(base, "phase-b-providers")}:${e2eEnv.PATH ?? ""}`,
          AFDESK_TEST_PROVIDER_BIN: providerBin,
          AFDESK_TEST_DISCOVERY_BIN_CLAUDE: discoveryBin,
          AFDESK_TEST_DISCOVERY_BIN_CODEX: join(base, "absent"),
          AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent"),
        };
      },
    });
  });

  test.afterAll(async () => {
    if (projectsRoot) {
      rmSync(projectsRoot, { recursive: true, force: true });
    }
    await server?.stop();
  });

  test("Scenario 1 (Capabilities & B1 §46.1): reports available capabilities, excludes .env, previews safe markdown with 0 writes", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await authenticateAndConfigureKo(page);
    const { projectId } = await createIsolatedMaterialProject(
      page,
      "b1-materials-project",
      "행사 자료 폴더",
    );

    const beforeSnap = await api<{
      capabilities?: {
        items?: Record<string, { state?: string; reason?: string }>;
      };
      sessions: unknown[];
    }>(page, "GET", "/snapshot");
    expect(beforeSnap.capabilities?.items?.["projects.materials"]?.state).toBe("available");
    expect(beforeSnap.capabilities?.items?.["sessions.material_ref_guard"]?.state).toBe(
      "available",
    );
    expect(beforeSnap.capabilities?.items?.["bots.result_checklists"]?.state).toBe("available");

    const writeRequests: { method: string; url: string }[] = [];
    page.on("request", (req) => {
      const method = req.method();
      const url = req.url();
      if (!url.startsWith(server.url)) return;
      if (["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
        if (!url.includes("/api/policy/evaluate")) {
          writeRequests.push({ method, url });
        }
      }
    });

    await page.goto(`${server.url}/projects/${projectId}`);
    const materialsPanel = page.getByTestId("pm-materials");
    await expect(materialsPanel).toBeVisible();
    await expect(materialsPanel.getByTestId("pm-materials-search")).toHaveCount(0);
    await expect(materialsPanel.locator('input[type="search"]')).toHaveCount(0);

    const cards = materialsPanel.locator("article[data-material-id]");
    await expect(cards).toHaveCount(1);
    const firstCard = cards.first();
    const materialId = await firstCard.getAttribute("data-material-id");
    expect(materialId).toBeTruthy();
    await expect(firstCard).toContainText("event-brief.md");
    const previewButton = page.getByTestId(`pm-materials-preview-${materialId}`);
    const selectButton = page.getByTestId(`pm-materials-select-${materialId}`);
    await previewButton.scrollIntoViewIfNeeded();
    await expect(previewButton).toBeInViewport({ ratio: 1 });
    await selectButton.scrollIntoViewIfNeeded();
    await expect(selectButton).toBeInViewport({ ratio: 1 });
    expect(await previewButton.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    expect(await selectButton.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);

    const panelText = (await materialsPanel.textContent()) ?? "";
    expect(panelText).not.toContain(".env");
    expect(panelText).not.toContain("DUMMY_SECRET_TOKEN");

    const encodedMaterialId = encodeURIComponent(materialId as string);
    const previewResPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "GET" &&
        res
          .url()
          .includes(
            `/api/projects/${encodeURIComponent(projectId)}/materials/${encodedMaterialId}`,
          ) &&
        res.url().includes("forSend=false"),
    );
    await page.getByTestId(`pm-materials-preview-${materialId}`).click();
    const previewRes = await previewResPromise;
    expect(previewRes.status()).toBe(200);
    expect(previewRes.headers()["cache-control"] ?? "").toContain("no-store");

    const previewPane = page.getByTestId("pm-materials-preview-pane");
    await expect(previewPane).toBeVisible();
    await expect(page.getByTestId("pm-materials-preview-content")).toContainText(
      "오후 2시 본행사 리허설 일정과 안내문 초안입니다.",
    );

    const afterSnap = await api<{ sessions: unknown[] }>(page, "GET", "/snapshot");
    expect(afterSnap.sessions.length).toBe(beforeSnap.sessions.length);
    expect(writeRequests).toHaveLength(0);
    expect(pageErrors).toEqual([]);
  });

  test("Scenario 2 (B3 §46.2): real 409 material_version_mismatch preserves draft with 0 sessions, then refresh and send succeeds", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await authenticateAndConfigureKo(page);
    const { projectId, draftNotePath } = await createIsolatedMaterialProject(
      page,
      "b3-guard-project",
      "행사 전송 검증 폴더",
    );
    const initialSha = sha256Hex(INITIAL_DOC_CONTENT);
    const updatedSha = sha256Hex(UPDATED_DOC_CONTENT);
    expect(updatedSha).not.toBe(initialSha);

    await page.goto(`${server.url}/projects/${projectId}/new`);
    await page.getByTestId("new-session-tools-toggle").click();
    const materialsPanel = page.getByTestId("new-session-materials");
    await expect(materialsPanel).toBeVisible();
    await expect(materialsPanel.getByTestId("new-session-materials-search")).toHaveCount(0);
    await expect(materialsPanel.locator('input[type="search"]')).toHaveCount(0);

    const cards = materialsPanel.locator("article[data-material-id]");
    await expect(cards).toHaveCount(1);
    const firstCard = cards.first();
    const materialId = await firstCard.getAttribute("data-material-id");
    const materialKind = await firstCard.getAttribute("data-material-kind");
    expect(materialId).toBeTruthy();
    expect(["document", "notes"]).toContain(materialKind);

    const previewButton = page.getByTestId(`new-session-materials-preview-${materialId}`);
    const selectButton = page.getByTestId(`new-session-materials-select-${materialId}`);
    await previewButton.scrollIntoViewIfNeeded();
    await expect(previewButton).toBeInViewport({ ratio: 1 });
    await selectButton.scrollIntoViewIfNeeded();
    await expect(selectButton).toBeInViewport({ ratio: 1 });
    expect(await previewButton.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
    expect(await selectButton.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);

    await selectButton.click();
    const draftPill = page.getByTestId("new-session-material-draft-pill");
    await expect(draftPill).toBeVisible();
    await expect(draftPill).toHaveAttribute("data-material-id", materialId as string);

    const composer = page.getByLabel("메시지", { exact: true });
    const userDraft = "행사 안내문 핵심 요점을 3줄로 정리해 주세요.";
    await composer.fill(userDraft);
    await expectComposerValue(composer, userDraft);
    await expect(draftPill).toBeVisible();

    const beforeSnap = await api<{ sessions: unknown[] }>(page, "GET", "/snapshot");

    writeFileSync(draftNotePath, UPDATED_DOC_CONTENT, "utf8");

    const sendButton = page.getByRole("button", { name: "전송", exact: true });
    await expect(sendButton).toBeEnabled();

    const rejectResPromise = page.waitForResponse(
      (res) => res.request().method() === "POST" && res.url().endsWith("/api/sessions"),
    );
    await sendButton.click();
    const rejectRes = await rejectResPromise;
    expect(rejectRes.status()).toBe(409);

    const rejectReqBody = rejectRes.request().postDataJSON() as {
      materialRef?: { id?: string; projectId?: string; sha256?: string; kind?: string };
    };
    expect(rejectReqBody.materialRef).toEqual({
      id: materialId,
      projectId,
      sha256: initialSha,
      kind: materialKind,
    });

    const rejectJson = (await rejectRes.json()) as { error?: { code?: string } };
    expect(rejectJson.error?.code).toBe("material_version_mismatch");

    const blockedBanner = page.getByTestId("new-session-material-send-blocked");
    await expect(blockedBanner).toBeVisible();
    await expect(blockedBanner).toHaveAttribute("data-error-code", "material_version_mismatch");
    const refreshButton = page.getByTestId("new-session-material-blocked-refresh");
    const unlinkButton = page.getByTestId("new-session-material-blocked-unlink");
    await expect(refreshButton).toBeVisible();
    await expect(unlinkButton).toBeVisible();
    await expectComposerValue(composer, userDraft);
    expect(page.url()).toContain(`/projects/${projectId}/new`);

    const afterRejectSnap = await api<{ sessions: unknown[] }>(page, "GET", "/snapshot");
    expect(afterRejectSnap.sessions.length).toBe(beforeSnap.sessions.length);

    const encodedMaterialId = encodeURIComponent(materialId as string);
    const refreshResPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "GET" &&
        res
          .url()
          .includes(
            `/api/projects/${encodeURIComponent(projectId)}/materials/${encodedMaterialId}`,
          ) &&
        res.url().includes("forSend=false"),
    );
    await refreshButton.click();
    const refreshRes = await refreshResPromise;
    expect(refreshRes.status()).toBe(200);
    const refreshedBody = (await refreshRes.json()) as { sha256?: string };
    expect(refreshedBody.sha256).toBe(updatedSha);

    await expect(blockedBanner).toBeHidden();
    await expect(draftPill).toBeVisible();
    await expectComposerValue(composer, userDraft);

    const successResPromise = page.waitForResponse(
      (res) => res.request().method() === "POST" && res.url().endsWith("/api/sessions"),
    );
    await sendButton.click();
    const successRes = await successResPromise;
    expect(successRes.status()).toBeLessThan(300);

    const successReqBody = successRes.request().postDataJSON() as {
      materialRef?: { id?: string; projectId?: string; sha256?: string; kind?: string };
    };
    expect(successReqBody.materialRef).toEqual({
      id: materialId,
      projectId,
      sha256: updatedSha,
      kind: materialKind,
    });

    const successJson = (await successRes.json()) as { status?: string; sessionId?: string };
    expect(successJson.status).toBe("started");
    expect(successJson.sessionId).toBeTruthy();

    await page.waitForURL(new RegExp(`/sessions/${successJson.sessionId}$`));

    const afterSuccessSnap = await api<{ sessions: unknown[] }>(page, "GET", "/snapshot");
    expect(afterSuccessSnap.sessions.length).toBe(beforeSnap.sessions.length + 1);

    await page.goto(`${server.url}/projects/${projectId}/new`);
    await expect(page.getByTestId("new-session")).toBeVisible();
    await expect(page.getByTestId("new-session-material-draft-pill")).toHaveCount(0);
    await expectComposerValue(page.getByLabel("메시지", { exact: true }), "");
    expect(pageErrors).toEqual([]);
  });

  test("Scenario 3 (B2 §46.3): personal bot checklist persists across reload without approvals/genui submit while session toggle_group stays readOnly", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await authenticateAndConfigureKo(page);
    const { projectId } = await createIsolatedMaterialProject(
      page,
      "b2-checklist-project",
      "체크리스트 경계 폴더",
    );

    const blockId = "blk-phase-b-checklist";
    const botId = await createChecklistBot(page, "bot-phase-b-checklist", blockId);

    const genuiSubmitCalls: string[] = [];
    page.on("request", (req) => {
      if (req.url().includes("/genui/") && req.url().includes("/submit")) {
        genuiSubmitCalls.push(`${req.method()} ${req.url()}`);
      }
    });

    await page.goto(`${server.url}/bots/${encodeURIComponent(botId)}`);
    const genUiMount = page.getByTestId("bot-genui-mount");
    await expect(genUiMount).toBeVisible();

    const toggleGroup = genUiMount.locator('[data-slot="genui-toggle-group"]');
    await expect(toggleGroup).toBeVisible();
    await expect(toggleGroup).toHaveAttribute("data-is-run-done-truth", "false");
    await expect(toggleGroup).toHaveAttribute("data-creates-approval", "false");
    await expect(page.getByTestId("bot-checklist-non-truth-note")).toContainText("run.done");

    const venueSwitch = toggleGroup.getByRole("switch", { name: "장소 계약 확인" });
    const cateringSwitch = toggleGroup.getByRole("switch", { name: "다과 주문 확정" });
    await expect(venueSwitch).toHaveAttribute("aria-checked", "false");
    await expect(cateringSwitch).toHaveAttribute("aria-checked", "false");

    const patchPath = `/api/bots/${encodeURIComponent(botId)}/result-checklists/${encodeURIComponent(blockId)}/items/item-venue`;
    const patchResPromise = page.waitForResponse(
      (res) => res.request().method() === "PATCH" && res.url().includes(patchPath),
    );
    await venueSwitch.click();
    const patchRes = await patchResPromise;
    expect(patchRes.status()).toBe(200);

    const patchReqBody = patchRes.request().postDataJSON() as Record<string, unknown>;
    expect(patchReqBody.checked).toBe(true);
    expect("label" in patchReqBody).toBe(false);

    const patchJson = (await patchRes.json()) as {
      isRunDoneTruth?: boolean;
      createsApproval?: boolean;
      items?: { itemId: string; checked: boolean }[];
    };
    expect(patchJson.isRunDoneTruth).toBe(false);
    expect(patchJson.createsApproval).toBe(false);
    expect(patchJson.items?.find((item) => item.itemId === "item-venue")?.checked).toBe(true);

    await expect(venueSwitch).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("bot-inline-approvals")).toHaveCount(0);
    expect(genuiSubmitCalls).toHaveLength(0);

    const checklistGetPath = `/api/bots/${encodeURIComponent(botId)}/result-checklists/${encodeURIComponent(blockId)}`;
    const reloadChecklistPromise = page.waitForResponse(
      (res) => res.request().method() === "GET" && res.url().endsWith(checklistGetPath),
    );
    await page.reload();
    const reloadChecklistRes = await reloadChecklistPromise;
    expect(reloadChecklistRes.status()).toBe(200);
    const reloadChecklistJson = (await reloadChecklistRes.json()) as {
      isRunDoneTruth?: boolean;
      createsApproval?: boolean;
      items?: { itemId: string; checked: boolean }[];
    };
    expect(reloadChecklistJson.isRunDoneTruth).toBe(false);
    expect(reloadChecklistJson.createsApproval).toBe(false);
    expect(reloadChecklistJson.items?.find((item) => item.itemId === "item-venue")?.checked).toBe(
      true,
    );

    const reloadedToggleGroup = page
      .getByTestId("bot-genui-mount")
      .locator('[data-slot="genui-toggle-group"]');
    await expect(
      reloadedToggleGroup.getByRole("switch", { name: "장소 계약 확인" }),
    ).toHaveAttribute("aria-checked", "true");
    await expect(
      reloadedToggleGroup.getByRole("switch", { name: "다과 주문 확정" }),
    ).toHaveAttribute("aria-checked", "false");
    expect(genuiSubmitCalls).toHaveLength(0);

    const toggleSession = await api<{ status: string; sessionId: string }>(
      page,
      "POST",
      "/sessions",
      {
        projectId,
        provider: "claude",
        purpose: "Phase B session toggle_group readOnly boundary",
        input: { text: "SESSION_TOGGLE_MARKER" },
      },
    );
    expect(toggleSession.status).toBe("started");

    await page.goto(`${server.url}/sessions/${toggleSession.sessionId}`);
    const sessionCard = page.getByTestId("session-inline-decision").first();
    await expect(sessionCard).toBeVisible({ timeout: 30_000 });

    const sessionWrites: { method: string; url: string }[] = [];
    page.on("request", (req) => {
      const method = req.method();
      const url = req.url();
      if (!url.startsWith(server.url)) return;
      if (["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
        if (!url.includes("/api/policy/evaluate")) {
          sessionWrites.push({ method, url });
        }
      }
    });

    const sessionFrame = sessionCard.locator('[data-slot="genui-frame"]');
    await expect(sessionFrame).toHaveAttribute("data-readonly", "true");
    const sessionSwitch = sessionCard.getByRole("switch", { name: "세션 사전 점검" });
    await expect(sessionSwitch).toBeVisible();
    await expect(sessionSwitch).toBeDisabled();
    await expect(sessionSwitch).toHaveAttribute("aria-checked", "false");
    await sessionSwitch.click({ force: true });
    await expect(sessionSwitch).toHaveAttribute("aria-checked", "false");
    expect(sessionWrites).toHaveLength(0);
    expect(genuiSubmitCalls).toHaveLength(0);
    expect(pageErrors).toEqual([]);
  });

  for (const { label, viewport } of [
    { label: "default", viewport: null },
    { label: "390x844", viewport: { width: 390, height: 844 } },
  ]) {
    test(`Scenario 3b (B2 §46.3 lost response, ${label}): checklist follows the saved server value after a reconnect without a page reload`, async ({
      page,
    }) => {
      const pageErrors: string[] = [];
      page.on("pageerror", (err) => pageErrors.push(err.message));

      if (viewport) await page.setViewportSize(viewport);
      await authenticateAndConfigureKo(page);
      const blockId = `blk-phase-b-lost-${label}`;
      const botId = await createChecklistBot(page, `bot-phase-b-lost-${label}`, blockId);
      const checklistPath = `/bots/${encodeURIComponent(botId)}/result-checklists/${encodeURIComponent(blockId)}`;
      const itemPath = `${checklistPath}/items/item-venue`;
      const savedVenue = async () => {
        const saved = await api<{ items: { itemId: string; checked: boolean }[] }>(
          page,
          "GET",
          checklistPath,
        );
        return saved.items.find((item) => item.itemId === "item-venue")?.checked;
      };

      const initialLoad = page.waitForResponse(
        (res) => res.request().method() === "GET" && res.url().endsWith(`/api${checklistPath}`),
      );
      await page.goto(`${server.url}/bots/${encodeURIComponent(botId)}`);
      await (await initialLoad).finished();
      const pageStartedAt = await page.evaluate(() => performance.timeOrigin);

      const toggleGroup = page
        .getByTestId("bot-genui-mount")
        .locator('[data-slot="genui-toggle-group"]');
      const venueSwitch = toggleGroup.getByRole("switch", { name: "장소 계약 확인" });
      const cateringSwitch = toggleGroup.getByRole("switch", { name: "다과 주문 확정" });
      const rollbackNotice = page.getByTestId("bot-checklist-error");
      await expect(venueSwitch).toHaveAttribute("aria-checked", "false");
      await expect(rollbackNotice).toHaveCount(0);

      const isVenuePatch = (method: string, url: string) =>
        method === "PATCH" && new URL(url).pathname === `/api${itemPath}`;
      const patchBodies: Record<string, unknown>[] = [];
      page.on("request", (req) => {
        if (isVenuePatch(req.method(), req.url())) {
          patchBodies.push(req.postDataJSON() as Record<string, unknown>);
        }
      });
      const forwardedStatuses: number[] = [];
      const stopLosing = server.onPageRequest(`/api${itemPath}`, async (ctx) => {
        if (ctx.method !== "PATCH") return undefined;
        forwardedStatuses.push((await ctx.forward()).status);
        await page.context().setOffline(true);
        return LOST_CONNECTION;
      });

      try {
        const lostResponse = page.waitForEvent("requestfailed", (req) =>
          isVenuePatch(req.method(), req.url()),
        );
        await venueSwitch.click();
        await lostResponse;
        expect(forwardedStatuses).toEqual([200]);
        expect(patchBodies).toHaveLength(1);
        expect(patchBodies[0]?.checked).toBe(true);

        await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false);
        await expect(rollbackNotice).toHaveText(
          "체크 상태를 저장하지 못해 이전 상태로 되돌렸습니다.",
        );
        await expect(venueSwitch).toHaveAttribute("aria-checked", "false");
        expect(await savedVenue()).toBe(true);

        await page.context().setOffline(false);
        await expect(venueSwitch).toHaveAttribute("aria-checked", "true", { timeout: 15_000 });
        await expect(rollbackNotice).toHaveCount(0);
        await expect(cateringSwitch).toHaveAttribute("aria-checked", "false");

        await page.context().setOffline(true);
        await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false);
        await api(page, "PATCH", itemPath, { ...patchBodies[0], checked: false });
        expect(await savedVenue()).toBe(false);
        await expect(venueSwitch).toHaveAttribute("aria-checked", "true");

        await page.context().setOffline(false);
        await expect(venueSwitch).toHaveAttribute("aria-checked", "false", { timeout: 15_000 });
        await expect(cateringSwitch).toHaveAttribute("aria-checked", "false");
        await expect(rollbackNotice).toHaveCount(0);
      } finally {
        stopLosing();
        await page.context().setOffline(false);
      }

      expect(await page.evaluate(() => performance.timeOrigin)).toBe(pageStartedAt);
      expect(patchBodies).toHaveLength(1);
      expect(forwardedStatuses).toHaveLength(1);
      expect(pageErrors).toEqual([]);
    });
  }

  test("Scenario 5 (B3 §46.2 unsupported PM route guard): blocks PM send with 0 POSTs while material is linked, preserves draft, and sends normally after unlink", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await authenticateAndConfigureKo(page);
    const { projectId } = await createIsolatedMaterialProject(
      page,
      "b3-pm-unsupported-project",
      "PM 자료 경계 폴더",
    );

    const pmPosts: string[] = [];
    page.on("request", (req) => {
      if (req.method() === "POST" && req.url().includes("/pm/messages")) {
        pmPosts.push(req.url());
      }
    });

    await page.goto(`${server.url}/projects/${projectId}`);
    const materialsPanel = page.getByTestId("pm-materials");
    await expect(materialsPanel).toBeVisible();
    const firstCard = materialsPanel.locator("article[data-material-id]").first();
    const materialId = await firstCard.getAttribute("data-material-id");
    expect(materialId).toBeTruthy();

    await page.getByTestId(`pm-materials-select-${materialId}`).click();
    await expect(page.getByTestId("pm-material-draft-pill")).toBeVisible();

    const composer = page.getByLabel("메시지", { exact: true });
    const draftText = "PM 경로 자료 연결 차단 검증 초안";
    await composer.fill(draftText);

    await page.getByRole("button", { name: "전송", exact: true }).click();
    const blocked = page.getByTestId("pm-material-send-blocked");
    await expect(blocked).toBeVisible();
    await expect(blocked).toHaveAttribute("data-error-code", "route_unsupported");
    await expectComposerValue(composer, draftText);
    expect(pmPosts).toHaveLength(0);

    await page.getByTestId("pm-material-blocked-unlink").click();
    await expect(blocked).toBeHidden();
    await expectComposerValue(composer, draftText);

    const pmResPromise = page.waitForResponse(
      (res) => res.request().method() === "POST" && res.url().includes("/pm/messages"),
    );
    await page.getByRole("button", { name: "전송", exact: true }).click();
    const pmRes = await pmResPromise;
    expect(pmRes.status()).toBeLessThan(300);
    expect(pmPosts).toHaveLength(1);
    expect(pageErrors).toEqual([]);
  });

  test("Scenario 6 (#5077): undoing a material switch restores the typed text, the image chip and the link, and a reload keeps them", async ({
    page,
  }) => {
    await authenticateAndConfigureKo(page);
    const { projectId, projectDir } = await createIsolatedMaterialProject(
      page,
      "b3-undo-chip-project",
      "되돌리기 확인 폴더",
    );
    writeFileSync(join(projectDir, "second.md"), "# 둘째 자료\n", "utf8");
    await page.goto(`${server.url}/projects/${projectId}/new`);
    await page.getByTestId("new-session-tools-toggle").click();
    const cards = page.getByTestId("new-session-materials").locator("article[data-material-id]");
    await expect(cards).toHaveCount(2);
    const idOf = (title: string) =>
      cards.filter({ hasText: title }).getAttribute("data-material-id");
    const first = await idOf("가을 행사 준비 메모");
    const second = await idOf("둘째 자료");
    await page.getByTestId(`new-session-materials-select-${first}`).click();
    const pill = page.getByTestId("new-session-material-draft-pill");
    await expect(pill).toHaveAttribute("data-material-id", first as string);

    const composer = page.getByLabel("메시지", { exact: true });
    await composer.fill("[Image #1] 은 직접 쓴 글 ");
    await page
      .locator('input[type="file"]')
      .first()
      .setInputFiles({
        name: "venue.png",
        mimeType: "image/png",
        buffer: Buffer.from(
          "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
          "base64",
        ),
      });
    const chip = composer.locator("[data-composer-chip]");
    await expect(chip).toHaveCount(1);
    const before = await readComposerValue(composer);
    expect(before).toMatch(/^\[Image #1\] 은 직접 쓴 글 .*\[Image #1\]/);

    await page.getByTestId(`new-session-materials-select-${second}`).click();
    await page.getByTestId("starter-overwrite-replace").click();
    await expect(pill).toHaveAttribute("data-material-id", second as string);
    await expect(composer).not.toContainText("은 직접 쓴 글");
    await page.getByTestId("new-session-materials-undo-replace").click();

    const expectRestored = async () => {
      await expectComposerValue(composer, before);
      await expect(chip).toHaveCount(1);
      const textBeforeChip = await chip.evaluate((node) => {
        const range = document.createRange();
        range.setStart(node.closest("[data-composer-editor]") ?? document.body, 0);
        range.setEndBefore(node);
        return range.toString();
      });
      expect(textBeforeChip).toContain("[Image #1] 은 직접 쓴 글");
      await expect(pill).toHaveAttribute("data-material-id", first as string);
    };
    await expectRestored();
    await page.reload();
    await expectRestored();
  });
});
