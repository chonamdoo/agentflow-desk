import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { RoleMessageResponse, SessionSnapshot } from "@codeden/contracts";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

interface SnapshotSummary {
  projects: Array<{ id: string; name: string }>;
  roleSessions?: {
    orchestrator: string | null;
    pms?: Record<string, string>;
  };
}

interface OrchestratorMessageReceipt {
  sessionId: string;
  status: string;
  wake?: {
    role?: string;
    projectId?: string | null;
    provenance?: string;
  };
}

interface HomeProjectDeliveredReceipt {
  kind: string;
  bindingId: string;
  homeMessageId: string;
  projectId: string;
  sessionId: string;
  wake?: {
    role?: string;
    projectId?: string | null;
    provenance?: string;
  };
}

const ORCHESTRATOR_MESSAGES_PATH = "/api/orchestration/orchestrator/messages";
const HOME_PROJECT_REQUEST_PATH = "/api/orchestration/home/project-request";
const UNSELECTED_LABEL_RE = /^(프로젝트 지정|Set project)$/;
const MESSAGE_LABEL_RE = /^(메시지|Message)$/;

async function api<T>(
  server: E2eServer,
  page: Page,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

async function configureOfflineStubSettings(server: E2eServer, page: Page): Promise<void> {
  const role = { provider: "claude", model: discoveredModel };
  await api(server, page, "POST", "/setup/complete", {});
  await api(server, page, "PATCH", "/settings", {
    appearance: { language: "ko" },
    providers: {
      disabled: [],
      allowlist: [{ ...role, account: "default" }],
      pm: role,
      orchestrator: role,
    },
  });
}

async function fetchSessionTurnTexts(
  server: E2eServer,
  page: Page,
  sessionId: string,
): Promise<string[]> {
  const raw = await api<unknown>(
    server,
    page,
    "GET",
    `/sessions/${encodeURIComponent(sessionId)}/snapshot`,
  );
  const snap = SessionSnapshot.parse(raw);
  return snap.items
    .filter((rec) => rec.item.kind === "user_message")
    .map((rec) => (rec.item.kind === "user_message" ? rec.item.input.text : ""))
    .filter((text) => text.length > 0);
}

function trackMessagePostPaths(server: E2eServer, page: Page): string[] {
  const paths: string[] = [];
  page.on("request", (req) => {
    if (req.method() !== "POST") return;
    const url = req.url();
    if (!url.startsWith(server.url)) return;
    const pathname = new URL(url).pathname;
    if (pathname.startsWith("/api/orchestration/") || pathname.endsWith("/messages")) {
      paths.push(pathname);
    }
  });
  return paths;
}

async function submitGlobalFromHome(page: Page, expectedText: string): Promise<string> {
  const composer = page.getByLabel(MESSAGE_LABEL_RE);
  const submitButton = page.locator("[data-composer-submit]");
  await expect(submitButton).toBeEnabled();
  const [res] = await Promise.all([
    page.waitForResponse(
      (response) =>
        response.request().method() === "POST" &&
        new URL(response.url()).pathname === ORCHESTRATOR_MESSAGES_PATH,
    ),
    submitButton.click(),
  ]);
  expect(res.status(), await res.text()).toBe(200);
  const reqBody = res.request().postDataJSON() as {
    input?: { text?: string };
    targetProjectId?: unknown;
    projectName?: unknown;
  };
  expect(reqBody.input?.text).toBe(expectedText);
  expect(reqBody.targetProjectId).toBeUndefined();
  expect(reqBody.projectName).toBeUndefined();

  const receiptRaw = (await res.json()) as OrchestratorMessageReceipt;
  const receipt = RoleMessageResponse.parse(receiptRaw);
  expect(receiptRaw.wake).toMatchObject({
    role: "orchestrator",
    projectId: null,
    provenance: "user",
  });
  await expect(
    page.getByTestId("transcript-scroll").getByText(expectedText, { exact: true }),
  ).toBeVisible();
  await expect(composer).toHaveValue("");
  return receipt.sessionId;
}

test.describe("#2241 Home optional project target routing", () => {
  test.setTimeout(90_000);

  test("routes global, explicit PM, and cleared global sends while keeping draft", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const server = await startE2eServer({
      pinPath: true,
      env: withClaudeDiscovery,
    });

    try {
      await configureOfflineStubSettings(server, page);

      const repoBParent = join(server.home, "project-b-parent");
      mkdirSync(repoBParent, { recursive: true });
      const repoB = makeTempRepo(repoBParent);

      const { project: projectA } = await api<{ project: { id: string; name: string } }>(
        server,
        page,
        "POST",
        "/projects",
        {
          name: "북쪽 작업실",
          defaultProvider: "claude",
          source: { type: "local", path: server.repo },
        },
      );
      const { project: projectB } = await api<{ project: { id: string; name: string } }>(
        server,
        page,
        "POST",
        "/projects",
        {
          name: "남쪽 자료실",
          defaultProvider: "claude",
          source: { type: "local", path: repoB },
        },
      );

      const postPaths = trackMessagePostPaths(server, page);
      await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
      await page.goto(`${server.url}/home`, { waitUntil: "domcontentloaded" });
      await expect(page.getByTestId("home-d-guide")).toBeVisible();
      await expect(page.getByTestId("home-starter-writing")).toBeVisible();

      const picker = page.getByTestId("home-project-target-picker");
      const targetLabel = page.getByTestId("home-project-target-label");
      const targetSelect = page.getByTestId("home-project-target-select");
      const targetClear = page.getByTestId("home-project-target-clear");
      const composer = page.getByLabel(MESSAGE_LABEL_RE);
      const submitButton = page.locator("[data-composer-submit]");

      await expect(picker).toHaveCount(0);

      const initialQuestion = `${projectA.name} 오늘 우선 확인할 항목 세 가지를 간단히 정리해 줘.`;
      const projectQuestion = "회의 전에 점검할 체크리스트를 짧게 정리해 줘.";
      const clearedQuestion = `${projectB.name} 이번 주 일정을 세 단계로 나누어 요약해 줘.`;

      await composer.fill(initialQuestion);
      await expect(picker).toHaveCount(0);

      await composer.fill("/pm");
      await expect(picker).toBeVisible();
      await expect(
        page.locator("fieldset.message-box").getByTestId("home-project-target-picker"),
      ).toHaveCount(0);
      await expect(picker).toHaveAttribute("data-selected", "false");
      await expect(targetSelect).toHaveValue("");
      await expect(targetLabel).toHaveText(UNSELECTED_LABEL_RE);
      await expect(targetClear).toHaveCount(0);

      await targetSelect.selectOption(projectA.id);
      await expect(composer).toHaveValue("");
      await expect(picker).toHaveAttribute("data-selected", "true");
      await expect(targetSelect).toHaveValue(projectA.id);
      await expect(targetLabel).toHaveText(projectA.name);
      await expect(targetClear).toBeVisible();

      await composer.fill(initialQuestion);
      await targetSelect.selectOption("");
      await expect(picker).toHaveCount(0);
      await expect(composer).toHaveValue(initialQuestion);

      await composer.fill("/project");
      await expect(picker).toBeVisible();
      await expect(picker).toHaveAttribute("data-selected", "false");
      await expect(targetSelect).toHaveValue("");
      await expect(targetLabel).toHaveText(UNSELECTED_LABEL_RE);
      await expect(targetClear).toHaveCount(0);

      await targetSelect.selectOption(projectB.id);
      await expect(composer).toHaveValue("");
      await expect(picker).toHaveAttribute("data-selected", "true");
      await expect(targetSelect).toHaveValue(projectB.id);
      await expect(targetLabel).toHaveText(projectB.name);

      await composer.fill(initialQuestion);
      await targetClear.click();
      await expect(picker).toHaveCount(0);
      await expect(composer).toHaveValue(initialQuestion);
      expect(postPaths).toEqual([]);

      const orchSessionId = await submitGlobalFromHome(page, initialQuestion);
      await expect(page.getByTestId("home-project-request-delivered")).toHaveCount(0);
      expect(postPaths).toEqual([ORCHESTRATOR_MESSAGES_PATH]);

      const snapAfterFirst = await api<SnapshotSummary>(server, page, "GET", "/snapshot");
      expect(snapAfterFirst.roleSessions?.orchestrator).toBe(orchSessionId);
      expect(snapAfterFirst.roleSessions?.pms?.[projectA.id]).toBeUndefined();
      expect(snapAfterFirst.roleSessions?.pms?.[projectB.id]).toBeUndefined();
      expect(await fetchSessionTurnTexts(server, page, orchSessionId)).toEqual([initialQuestion]);

      await expect(picker).toHaveCount(0);
      await composer.fill(`${projectB.name} 진행 상황을 간단히 확인해 줘.`);
      await expect(picker).toHaveCount(0);

      await composer.fill("/pm");
      await expect(picker).toBeVisible();
      await expect(picker).toHaveAttribute("data-selected", "false");
      await expect(targetSelect).toHaveValue("");
      await expect(targetClear).toHaveCount(0);

      await targetSelect.selectOption(projectB.id);
      await expect(composer).toHaveValue("");
      await expect(targetLabel).toHaveText(projectB.name);

      await composer.fill(projectQuestion);
      await targetSelect.selectOption(projectA.id);
      await expect(picker).toHaveAttribute("data-selected", "true");
      await expect(targetSelect).toHaveValue(projectA.id);
      await expect(targetLabel).toHaveText(projectA.name);
      await expect(targetClear).toBeVisible();
      await expect(composer).toHaveValue(projectQuestion);
      expect(postPaths).toEqual([ORCHESTRATOR_MESSAGES_PATH]);

      await expect(submitButton).toBeEnabled();
      const [pmRes] = await Promise.all([
        page.waitForResponse(
          (res) =>
            res.request().method() === "POST" &&
            new URL(res.url()).pathname === HOME_PROJECT_REQUEST_PATH,
        ),
        submitButton.click(),
      ]);
      expect(pmRes.status(), await pmRes.text()).toBe(200);
      const pmReqBody = pmRes.request().postDataJSON() as {
        content?: string;
        targetProjectId?: string;
        requestId?: string;
        homeMessageId?: string;
      };
      expect(pmReqBody.content).toBe(projectQuestion);
      expect(pmReqBody.targetProjectId).toBe(projectA.id);
      expect(typeof pmReqBody.requestId).toBe("string");
      expect((pmReqBody.requestId ?? "").length).toBeGreaterThan(0);
      expect(typeof pmReqBody.homeMessageId).toBe("string");
      expect((pmReqBody.homeMessageId ?? "").length).toBeGreaterThan(0);

      const pmReceipt = (await pmRes.json()) as HomeProjectDeliveredReceipt;
      expect(pmReceipt.kind).toBe("delivered");
      expect(pmReceipt.projectId).toBe(projectA.id);
      expect(pmReceipt.homeMessageId).toBe(pmReqBody.homeMessageId);
      expect(pmReceipt.bindingId.length).toBeGreaterThan(0);
      expect(pmReceipt.sessionId.length).toBeGreaterThan(0);
      expect(pmReceipt.sessionId).not.toBe(orchSessionId);
      expect(pmReceipt.wake).toMatchObject({
        role: "pm",
        projectId: projectA.id,
        provenance: "user",
      });

      const deliveredCard = page.getByTestId("home-project-request-delivered");
      await expect(deliveredCard).toBeVisible();
      await expect(deliveredCard).toHaveAttribute("data-project-id", projectA.id);
      await expect(deliveredCard).toHaveAttribute("data-session-id", pmReceipt.sessionId);
      await expect(deliveredCard).toHaveAttribute("data-binding-id", pmReceipt.bindingId);
      await expect(deliveredCard).toHaveAttribute("data-provenance", "user");
      await expect(page.getByTestId("home-project-delivered-project")).toContainText(projectA.name);
      await expect(page.getByTestId("home-project-delivered-project")).toHaveAttribute(
        "href",
        `/projects/${encodeURIComponent(projectA.id)}/pm`,
      );
      await expect(page.getByTestId("home-project-evidence-link")).toHaveAttribute(
        "href",
        `/sessions/${encodeURIComponent(pmReceipt.sessionId)}`,
      );
      await expect(composer).toHaveValue("");
      expect(postPaths).toEqual([ORCHESTRATOR_MESSAGES_PATH, HOME_PROJECT_REQUEST_PATH]);

      const snapAfterPm = await api<SnapshotSummary>(server, page, "GET", "/snapshot");
      expect(snapAfterPm.roleSessions?.orchestrator).toBe(orchSessionId);
      expect(snapAfterPm.roleSessions?.pms?.[projectA.id]).toBe(pmReceipt.sessionId);
      expect(snapAfterPm.roleSessions?.pms?.[projectB.id]).toBeUndefined();
      expect(await fetchSessionTurnTexts(server, page, pmReceipt.sessionId)).toEqual([
        projectQuestion,
      ]);
      expect(await fetchSessionTurnTexts(server, page, orchSessionId)).toEqual([initialQuestion]);

      await expect(picker).toHaveAttribute("data-selected", "true");
      await expect(targetSelect).toHaveValue(projectA.id);
      await expect(targetClear).toBeEnabled();

      await composer.fill(clearedQuestion);
      await targetClear.click();
      await expect(picker).toHaveCount(0);
      await expect(composer).toHaveValue(clearedQuestion);
      expect(postPaths).toEqual([ORCHESTRATOR_MESSAGES_PATH, HOME_PROJECT_REQUEST_PATH]);

      const clearedSessionId = await submitGlobalFromHome(page, clearedQuestion);
      expect(clearedSessionId).toBe(orchSessionId);
      await expect(picker).toHaveCount(0);
      expect(postPaths).toEqual([
        ORCHESTRATOR_MESSAGES_PATH,
        HOME_PROJECT_REQUEST_PATH,
        ORCHESTRATOR_MESSAGES_PATH,
      ]);

      const snapAfterClear = await api<SnapshotSummary>(server, page, "GET", "/snapshot");
      expect(snapAfterClear.roleSessions?.orchestrator).toBe(orchSessionId);
      expect(snapAfterClear.roleSessions?.pms?.[projectA.id]).toBe(pmReceipt.sessionId);
      expect(snapAfterClear.roleSessions?.pms?.[projectB.id]).toBeUndefined();
      expect(await fetchSessionTurnTexts(server, page, orchSessionId)).toEqual([
        initialQuestion,
        clearedQuestion,
      ]);
      expect(await fetchSessionTurnTexts(server, page, pmReceipt.sessionId)).toEqual([
        projectQuestion,
      ]);
      expect(pageErrors).toEqual([]);
    } finally {
      await server.stop();
    }
  });

  test("routes Home sends to the global assistant when no projects exist", async ({ page }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const server = await startE2eServer({
      pinPath: true,
      env: withClaudeDiscovery,
    });

    try {
      await configureOfflineStubSettings(server, page);

      const initialSnap = await api<SnapshotSummary>(server, page, "GET", "/snapshot");
      expect(initialSnap.projects).toHaveLength(0);

      const postPaths = trackMessagePostPaths(server, page);
      await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
      await page.goto(`${server.url}/home`, { waitUntil: "domcontentloaded" });
      await expect(page.getByTestId("home-d-guide")).toBeVisible();
      await expect(page.getByTestId("home-starter-writing")).toBeVisible();
      await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);

      const composer = page.getByLabel(MESSAGE_LABEL_RE);
      const firstQuestion = "처음 시작할 때 확인할 기본 절차를 간단히 알려 줘.";
      const followUpQuestion = "다음 단계에서 주의할 점을 두 가지로 정리해 줘.";

      await composer.fill("/pm");
      await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
      await composer.fill("/project");
      await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);

      await composer.fill(firstQuestion);
      const orchSessionId = await submitGlobalFromHome(page, firstQuestion);
      await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
      expect(postPaths).toEqual([ORCHESTRATOR_MESSAGES_PATH]);

      await composer.fill(followUpQuestion);
      const followUpSessionId = await submitGlobalFromHome(page, followUpQuestion);
      expect(followUpSessionId).toBe(orchSessionId);
      await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
      expect(postPaths).toEqual([ORCHESTRATOR_MESSAGES_PATH, ORCHESTRATOR_MESSAGES_PATH]);

      const finalSnap = await api<SnapshotSummary>(server, page, "GET", "/snapshot");
      expect(finalSnap.projects).toHaveLength(0);
      expect(finalSnap.roleSessions?.orchestrator).toBe(orchSessionId);
      expect(Object.keys(finalSnap.roleSessions?.pms ?? {})).toHaveLength(0);
      expect(await fetchSessionTurnTexts(server, page, orchSessionId)).toEqual([
        firstQuestion,
        followUpQuestion,
      ]);
      expect(pageErrors).toEqual([]);
    } finally {
      await server.stop();
    }
  });
});
