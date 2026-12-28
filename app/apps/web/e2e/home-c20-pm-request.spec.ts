import { chmodSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join, sep } from "node:path";
import { SessionSnapshot } from "@codeden/contracts";
import { expect, test } from "@playwright/test";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { openOrchestratorChat } from "./support/orchestrator-chat";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

function installStubClaude(base: string, logFile: string): { binDir: string; wrapper: string } {
  const binDir = join(base, "stub-bin");
  mkdirSync(binDir, { recursive: true });
  const script = join(binDir, "claude-stub.mjs");
  writeFileSync(
    script,
    `import { appendFileSync } from "node:fs";
appendFileSync(${JSON.stringify(logFile)}, JSON.stringify({ argv: process.argv.slice(2), cwd: process.cwd() }) + "\\n");
if (process.argv.includes("--version")) {
  console.log("claude 2.1.0-e2e-stub");
  process.exit(0);
}
console.log(JSON.stringify({
  type: "result",
  subtype: "success",
  session_id: "stub-pm-session",
  result: "PM briefing acknowledged for " + process.cwd(),
}));
`,
  );
  const wrapper = join(binDir, "claude");
  writeFileSync(wrapper, `#!/bin/sh\nexec "${process.execPath}" "${script}" "$@"\n`);
  chmodSync(wrapper, 0o755);
  return { binDir, wrapper };
}

function readStubInvocations(logFile: string): Array<{ argv: string[]; cwd: string }> {
  let content: string;
  try {
    content = readFileSync(logFile, "utf8");
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === "ENOENT") {
      return [];
    }
    throw err;
  }
  return content
    .split("\n")
    .filter((line) => line.trim().length > 0)
    .map((line) => JSON.parse(line) as { argv: string[]; cwd: string });
}

async function fetchSessionTurnTexts(server: E2eServer, sessionId: string): Promise<string[]> {
  const res = await fetch(`${server.url}/api/sessions/${encodeURIComponent(sessionId)}/snapshot`, {
    headers: { authorization: `Bearer ${server.token}` },
  });
  expect(res.status).toBe(200);
  const snap = SessionSnapshot.parse(await res.json());
  return snap.items
    .filter((rec) => rec.item.kind === "user_message")
    .map((rec) => (rec.item.kind === "user_message" ? rec.item.input.text : ""))
    .filter((text) => text.length > 0);
}

test.describe("C20 Home PM direct request provenance, isolation, sync, and guards (#831)", () => {
  test.setTimeout(120_000);

  let server: E2eServer;
  let stubLog = "";

  test.beforeAll(async () => {
    server = await startE2eServer({
      builtin: true,
      env: (base, env) => {
        stubLog = join(base, "claude-stub.jsonl");
        const { binDir, wrapper } = installStubClaude(base, stubLog);
        return {
          ...env,
          PATH: `${binDir}:${env.PATH ?? ""}`,
          AFDESK_TEST_PROVIDER_BIN: wrapper,
          AFDESK_DISABLE_LIVE_DISCOVERY: "1",
        };
      },
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("isolates identical questions across two projects with provenance, evidence link, reload, cross-device sync, readonly 403, revoked 401, and offline retry", async ({
    page,
    browser,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const headers = { authorization: `Bearer ${server.token}` };
    const repoBParent = join(server.home, "repo-b-parent");
    mkdirSync(repoBParent, { recursive: true });
    const repoB = makeTempRepo(repoBParent);

    const createA = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Alpha Web", path: server.repo, defaultProvider: "claude" },
    });
    expect(createA.ok(), await createA.text()).toBe(true);
    const { project: projectA } = (await createA.json()) as {
      project: { id: string; name: string; path: string };
    };

    const createB = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { name: "Beta Web", path: repoB, defaultProvider: "claude" },
    });
    expect(createB.ok(), await createB.text()).toBe(true);
    const { project: projectB } = (await createB.json()) as {
      project: { id: string; name: string; path: string };
    };

    const settingsPatch = await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: {
        providers: {
          disabled: [],
          pm: { provider: "claude" },
          orchestrator: { provider: "claude" },
        },
      },
    });
    expect(settingsPatch.ok(), await settingsPatch.text()).toBe(true);

    const setupRes = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setupRes.ok(), await setupRes.text()).toBe(true);

    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    const orchestratorId = await openOrchestratorChat(page, server);

    const sameQuestion = "C20 동일 질문 상태 브리핑 확인";
    const box = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expect(box).toBeVisible();
    await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
    await box.fill("/pm");
    const select = page.getByTestId("home-project-target-select");
    await expect(select).toBeVisible();
    await select.selectOption(projectA.id);
    await expectComposerValue(box, "");
    await box.fill(sameQuestion);

    const [resA] = await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().endsWith("/api/orchestration/home/project-request") &&
          res.request().method() === "POST",
      ),
      box.press("Enter"),
    ]);
    expect(resA.status(), await resA.text()).toBe(200);
    const reqBodyA = resA.request().postDataJSON() as {
      requestId?: string;
      homeMessageId?: string;
    };
    expect(typeof reqBodyA.requestId).toBe("string");
    expect((reqBodyA.requestId ?? "").length).toBeGreaterThan(0);
    expect(typeof reqBodyA.homeMessageId).toBe("string");
    expect((reqBodyA.homeMessageId ?? "").length).toBeGreaterThan(0);
    const receiptA = (await resA.json()) as {
      kind: string;
      bindingId: string;
      homeMessageId: string;
      projectId: string;
      sessionId: string;
      wake?: { provenance?: string };
    };
    expect(receiptA.kind).toBe("delivered");
    expect(receiptA.projectId).toBe(projectA.id);
    expect(receiptA.homeMessageId).toBe(reqBodyA.homeMessageId);
    expect(receiptA.wake?.provenance).toBe("user");

    const replaySameRes = await page.request.post(
      `${server.url}/api/orchestration/home/project-request`,
      {
        headers,
        data: {
          content: sameQuestion,
          targetProjectId: projectA.id,
          requestId: reqBodyA.requestId,
          homeMessageId: reqBodyA.homeMessageId,
        },
      },
    );
    expect(replaySameRes.status()).toBe(409);
    const replaySameBody = (await replaySameRes.json()) as { error?: { code?: string } };
    expect(replaySameBody.error?.code).toBe("binding_already_consumed");

    const replayDifferentMsgRes = await page.request.post(
      `${server.url}/api/orchestration/home/project-request`,
      {
        headers,
        data: {
          content: sameQuestion,
          targetProjectId: projectA.id,
          requestId: reqBodyA.requestId,
          homeMessageId: "different-home-msg-for-reuse-check",
        },
      },
    );
    expect(replayDifferentMsgRes.status()).toBe(409);
    const replayDifferentMsgBody = (await replayDifferentMsgRes.json()) as {
      error?: { code?: string };
    };
    expect(replayDifferentMsgBody.error?.code).toBe("request_id_reused");
    expect(await fetchSessionTurnTexts(server, receiptA.sessionId)).toEqual([sameQuestion]);

    const deliveredCard = page.getByTestId("home-project-request-delivered");
    await expect(deliveredCard).toBeVisible();
    await expect(deliveredCard).toHaveAttribute("data-project-id", projectA.id);
    await expect(deliveredCard).toHaveAttribute("data-session-id", receiptA.sessionId);
    await expect(deliveredCard).toHaveAttribute("data-provenance", "user");
    await expect(page.getByTestId("home-project-delivered-provenance")).toContainText(
      "발신: 사용자 (홈 직접 요청)",
    );
    await expect(page.getByTestId("home-project-delivered-project")).toContainText(
      "수신: Alpha Web 프로젝트 담당자",
    );
    await expect(page.getByTestId("home-project-evidence-link")).toContainText("담당자 대화 보기");
    await expect(page.getByTestId("home-project-evidence-link")).toHaveAttribute(
      "href",
      `/sessions/${encodeURIComponent(receiptA.sessionId)}`,
    );
    await expect(page.getByTestId("home-project-delivered-project")).toHaveAttribute(
      "href",
      `/projects/${encodeURIComponent(projectA.id)}/pm`,
    );

    const snapAfterA = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    expect(snapAfterA.roleSessions?.pms?.[projectA.id]).toBe(receiptA.sessionId);
    expect(snapAfterA.roleSessions?.pms?.[projectB.id]).toBeUndefined();
    expect(snapAfterA.roleSessions?.orchestrator).toBe(orchestratorId);

    await select.selectOption(projectB.id);
    await box.fill(sameQuestion);
    const [resB] = await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().endsWith("/api/orchestration/home/project-request") &&
          res.request().method() === "POST",
      ),
      box.press("Enter"),
    ]);
    expect(resB.status(), await resB.text()).toBe(200);
    const receiptB = (await resB.json()) as {
      kind: string;
      bindingId: string;
      projectId: string;
      sessionId: string;
      wake?: { provenance?: string };
    };
    expect(receiptB.kind).toBe("delivered");
    expect(receiptB.projectId).toBe(projectB.id);
    expect(receiptB.sessionId).not.toBe(receiptA.sessionId);
    expect(receiptB.bindingId).not.toBe(receiptA.bindingId);
    expect(receiptB.wake?.provenance).toBe("user");

    await expect(deliveredCard).toHaveAttribute("data-project-id", projectB.id);
    await expect(deliveredCard).toHaveAttribute("data-session-id", receiptB.sessionId);
    await expect(page.getByTestId("home-project-evidence-link")).toHaveAttribute(
      "href",
      `/sessions/${encodeURIComponent(receiptB.sessionId)}`,
    );

    await page.evaluate(() => {
      (window as unknown as { __afSpaNavMarker?: string }).__afSpaNavMarker = "spa-preserved";
    });
    await page.getByTestId("home-project-evidence-link").click();
    await page.waitForURL(new RegExp(`/sessions/${receiptB.sessionId}`));
    await expect(
      page.getByTestId("transcript-scroll").getByText(sameQuestion, { exact: true }),
    ).toBeVisible();
    const spaMarkerAfterClick = await page.evaluate(
      () => (window as unknown as { __afSpaNavMarker?: string }).__afSpaNavMarker,
    );
    expect(spaMarkerAfterClick).toBe("spa-preserved");

    await page.reload({ waitUntil: "domcontentloaded" });
    await expect(
      page.getByTestId("transcript-scroll").getByText(sameQuestion, { exact: true }),
    ).toBeVisible();

    const device2Context = await browser.newContext();
    try {
      const device2Page = await device2Context.newPage();
      await device2Page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
      await device2Page.goto(
        `${new URL(server.launchUrl).origin}/sessions/${encodeURIComponent(receiptA.sessionId)}`,
        { waitUntil: "domcontentloaded" },
      );
      await expect(
        device2Page.getByTestId("transcript-scroll").getByText(sameQuestion, { exact: true }),
      ).toBeVisible();
    } finally {
      await device2Context.close();
    }

    expect(await fetchSessionTurnTexts(server, receiptA.sessionId)).toEqual([sameQuestion]);
    expect(await fetchSessionTurnTexts(server, receiptB.sessionId)).toEqual([sameQuestion]);

    const pairRes = await page.request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(pairRes.ok(), await pairRes.text()).toBe(true);
    const { code } = (await pairRes.json()) as { code: string };
    const exchangeRes = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: { code, scope: "mobile:readonly", deviceName: "c20-readonly-e2e" },
    });
    expect(exchangeRes.ok(), await exchangeRes.text()).toBe(true);
    const readonlySession = (await exchangeRes.json()) as {
      sessionId: string;
      sessionToken: string;
      boundHost: string;
    };
    const readonlyHeaders = {
      authorization: `Bearer ${readonlySession.sessionToken}`,
      "content-type": "application/json",
    };

    const roOrchRes = await fetch(
      `http://${readonlySession.boundHost}/api/orchestration/orchestrator/messages`,
      {
        method: "POST",
        headers: readonlyHeaders,
        body: JSON.stringify({ input: { text: "readonly briefing mutate attempt" } }),
      },
    );
    expect(roOrchRes.status).toBe(403);

    const roPmRes = await fetch(
      `http://${readonlySession.boundHost}/api/orchestration/home/project-request`,
      {
        method: "POST",
        headers: readonlyHeaders,
        body: JSON.stringify({
          content: "readonly pm attempt",
          targetProjectId: projectA.id,
        }),
      },
    );
    expect(roPmRes.status).toBe(403);

    const readonlyContext = await browser.newContext({
      extraHTTPHeaders: { authorization: `Bearer ${readonlySession.sessionToken}` },
    });
    try {
      const roPage = await readonlyContext.newPage();
      await roPage.goto(`http://${readonlySession.boundHost}/sessions/${orchestratorId}`, {
        waitUntil: "domcontentloaded",
      });
      const roBox = roPage.locator(COMPOSER_EDITOR_SELECTOR).first();
      await expect(roBox).toBeVisible();
      await expect(roPage.getByTestId("home-project-target-picker")).toHaveCount(0);
      await roBox.fill("/pm");
      const roSelect = roPage.getByTestId("home-project-target-select");
      await expect(roSelect).toBeVisible();
      await roSelect.selectOption(projectA.id);
      await expectComposerValue(roBox, "");
      await roBox.fill("읽기 전용 UI 요청");
      const [roUiRes] = await Promise.all([
        roPage.waitForResponse((res) =>
          res.url().endsWith("/api/orchestration/home/project-request"),
        ),
        roBox.press("Enter"),
      ]);
      expect(roUiRes.status()).toBe(403);
      await expect(roPage.getByTestId("home-project-request-error")).toHaveAttribute(
        "data-error-code",
        "forbidden",
      );
      await expect(roPage.getByTestId("home-project-request-error")).toContainText(
        "Alpha Web 프로젝트 담당자 요청을 전달하지 못했어요",
      );
      await expect(roPage.getByTestId("home-project-request-error")).toContainText(
        "읽기 전용 권한에서는 프로젝트 담당자 요청을 보낼 수 없어요.",
      );
      await expect(roPage.getByTestId("home-project-error-time")).toBeVisible();
    } finally {
      await readonlyContext.close();
    }

    const revokeRes = await page.request.delete(
      `${server.url}/api/network/devices/${readonlySession.sessionId}`,
      { headers },
    );
    expect(revokeRes.ok(), await revokeRes.text()).toBe(true);
    const revokedPmRes = await fetch(
      `http://${readonlySession.boundHost}/api/orchestration/home/project-request`,
      {
        method: "POST",
        headers: readonlyHeaders,
        body: JSON.stringify({
          content: "revoked pm attempt",
          targetProjectId: projectA.id,
        }),
      },
    );
    expect(revokedPmRes.status).toBe(401);

    expect(await fetchSessionTurnTexts(server, receiptA.sessionId)).toEqual([sameQuestion]);

    await page.goto(`${new URL(server.launchUrl).origin}/sessions/${orchestratorId}`, {
      waitUntil: "domcontentloaded",
    });
    const homeSelect = page.getByTestId("home-project-target-select");
    await expect(homeSelect).toBeVisible();
    await expect(homeSelect).toHaveValue(projectB.id);
    await homeSelect.selectOption(projectA.id);
    const homeBox = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expect(homeBox).toBeVisible();
    const retryQuestion = "오프라인 후 재시도 PM 지시";

    const invocationsBeforeOffline = readStubInvocations(stubLog).length;
    await page.context().setOffline(true);
    try {
      await homeBox.fill(retryQuestion);
      await homeBox.press("Enter");
      await expect(page.getByTestId("home-project-request-error")).toHaveAttribute(
        "data-error-code",
        "offline",
      );
      await expect(page.getByTestId("home-project-error-time")).toBeVisible();
      await expectComposerValue(homeBox, retryQuestion);
      expect(readStubInvocations(stubLog)).toHaveLength(invocationsBeforeOffline);
      expect(await fetchSessionTurnTexts(server, receiptA.sessionId)).toEqual([sameQuestion]);
    } finally {
      await page.context().setOffline(false);
    }

    const [retryRes] = await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().endsWith("/api/orchestration/home/project-request") &&
          res.request().method() === "POST",
      ),
      homeBox.press("Enter"),
    ]);
    expect(retryRes.status(), await retryRes.text()).toBe(200);
    await expect(page.getByTestId("home-project-request-delivered")).toHaveAttribute(
      "data-project-id",
      projectA.id,
    );

    expect(await fetchSessionTurnTexts(server, receiptA.sessionId)).toEqual([
      sameQuestion,
      retryQuestion,
    ]);
    expect(await fetchSessionTurnTexts(server, receiptB.sessionId)).toEqual([sameQuestion]);
    expect(pageErrors).toEqual([]);
  });
});

function canonicalPath(target: string): string {
  try {
    return realpathSync.native(target);
  } catch {
    return target;
  }
}

function isPathWithin(target: string, root: string): boolean {
  const canonicalTarget = canonicalPath(target);
  const canonicalRoot = canonicalPath(root);
  return canonicalTarget === canonicalRoot || canonicalTarget.startsWith(`${canonicalRoot}${sep}`);
}

function readPmStubInvocations(
  logFile: string,
  exactPaths: readonly string[],
  rootPaths: readonly string[] = [],
): Array<{ argv: string[]; cwd: string }> {
  const allowed = new Set(exactPaths.map(canonicalPath));
  return readStubInvocations(logFile).filter((entry) => {
    if (entry.argv.includes("--version")) {
      return false;
    }
    const cwd = canonicalPath(entry.cwd);
    return allowed.has(cwd) || rootPaths.some((root) => isPathWithin(cwd, root));
  });
}

test.describe("Home ambiguous_project_target server A2UI choice_list E2E (#2244)", () => {
  test.setTimeout(120_000);

  test("resolves same-title ambiguity via server A2UI choice_list option ID, wakes PM once only after confirm, returns generic question to global, and cancels with zero writes", async ({
    page,
  }) => {
    let stubLog = "";
    const isolatedServer = await startE2eServer({
      builtin: true,
      env: (base, env) => {
        stubLog = join(base, "claude-stub-2244.jsonl");
        const { binDir, wrapper } = installStubClaude(base, stubLog);
        return {
          ...env,
          PATH: `${binDir}:${env.PATH ?? ""}`,
          AFDESK_TEST_PROVIDER_BIN: wrapper,
          AFDESK_DISABLE_LIVE_DISCOVERY: "1",
        };
      },
    });
    try {
      const pageErrors: string[] = [];
      page.on("pageerror", (err) => pageErrors.push(err.message));

      const headers = { authorization: `Bearer ${isolatedServer.token}` };
      const repoBParent = join(isolatedServer.home, "repo-same-title-b");
      mkdirSync(repoBParent, { recursive: true });
      const repoB = makeTempRepo(repoBParent);

      const createFirst = await page.request.post(`${isolatedServer.url}/api/projects`, {
        headers,
        data: { name: "SharedApp", path: isolatedServer.repo, defaultProvider: "claude" },
      });
      expect(createFirst.ok(), await createFirst.text()).toBe(true);
      const { project: projectFirst } = (await createFirst.json()) as {
        project: { id: string; name: string; path: string };
      };

      const createSecond = await page.request.post(`${isolatedServer.url}/api/projects`, {
        headers,
        data: { name: "SharedApp", path: repoB, defaultProvider: "claude" },
      });
      expect(createSecond.ok(), await createSecond.text()).toBe(true);
      const { project: projectSecond } = (await createSecond.json()) as {
        project: { id: string; name: string; path: string };
      };
      expect(projectFirst.id).not.toBe(projectSecond.id);

      const settingsPatch = await page.request.patch(`${isolatedServer.url}/api/settings`, {
        headers,
        data: {
          providers: {
            disabled: [],
            pm: { provider: "claude" },
            orchestrator: { provider: "claude" },
          },
        },
      });
      expect(settingsPatch.ok(), await settingsPatch.text()).toBe(true);

      const setupRes = await page.request.post(`${isolatedServer.url}/api/setup/complete`, {
        headers,
        data: {},
      });
      expect(setupRes.ok(), await setupRes.text()).toBe(true);

      const confirmRequests: Array<{ url: string; body: Record<string, unknown> }> = [];
      page.on("request", (req) => {
        if (
          req.method() === "POST" &&
          req.url().includes("/api/orchestration/home/project-request/") &&
          req.url().endsWith("/confirm")
        ) {
          confirmRequests.push({
            url: req.url(),
            body: (req.postDataJSON() ?? {}) as Record<string, unknown>,
          });
        }
      });

      await page.goto(isolatedServer.launchUrl, { waitUntil: "domcontentloaded" });
      const orchestratorId = await openOrchestratorChat(page, isolatedServer);
      const box = page.locator(COMPOSER_EDITOR_SELECTOR).first();
      await expect(box).toBeVisible();
      await expect(box).toBeEnabled();
      const targetPicker = page.getByTestId("home-project-target-picker");
      await expect(targetPicker).toHaveCount(0);
      await box.fill("/pm");
      const targetSelect = page.getByTestId("home-project-target-select");
      await expect(targetSelect).toBeVisible();
      await expect(targetSelect).toBeEnabled();
      await expect(targetPicker).toHaveAttribute("data-selected", "false");
      await expect(targetSelect).toHaveValue("");
      await box.fill("");
      await expectComposerValue(box, "");
      await expect(targetPicker).toHaveCount(0);

      const rawProjectPaths = [projectFirst.path, projectSecond.path];
      const leaderWorkspacesRoot = join(`${isolatedServer.home}-workspaces`, "leaders");
      const isolatedPathByProjectId = new Map<string, string>([
        [projectFirst.id, join(leaderWorkspacesRoot, projectFirst.id)],
        [projectSecond.id, join(leaderWorkspacesRoot, projectSecond.id)],
      ]);
      const trackedPmExactPaths = [...isolatedPathByProjectId.values(), ...rawProjectPaths];

      const ambiguousQuestion = "동일 이름 프로젝트 확인 요청";
      await box.fill(`/pm SharedApp ${ambiguousQuestion}`);

      const [ambigRes] = await Promise.all([
        page.waitForResponse(
          (res) =>
            res.url().endsWith("/api/orchestration/home/project-request") &&
            res.request().method() === "POST",
        ),
        box.press("Enter"),
      ]);
      expect(ambigRes.status(), await ambigRes.text()).toBe(200);
      const ambigBody = (await ambigRes.json()) as {
        kind: string;
        bindingId: string;
        reason: string;
        wakes: number;
        candidates: Array<{ projectId: string; name: string; targetEpoch: string }>;
        a2ui?: {
          catalogId?: string;
          root?: string;
          components?: Array<Record<string, unknown>>;
        };
      };
      expect(ambigBody.kind).toBe("ambiguous_project_target");
      expect(ambigBody.reason).toBe("multiple_matches");
      expect(ambigBody.wakes).toBe(0);
      expect(ambigBody.candidates).toHaveLength(2);
      expect(ambigBody.candidates[0]?.name).toBe("SharedApp");
      expect(ambigBody.candidates[1]?.name).toBe("SharedApp");
      expect(ambigBody.a2ui?.catalogId).toBe("agentflow.a2ui.v1");
      expect(ambigBody.a2ui?.root).toBe("root");
      const surfaceComponents = ambigBody.a2ui?.components ?? [];
      expect(surfaceComponents.find((node) => node.id === "pick_cand_0")?.optionId).toBe("cand_0");
      expect(surfaceComponents.find((node) => node.id === "pick_cand_1")?.optionId).toBe("cand_1");
      expect(
        (
          surfaceComponents.find((node) => node.id === "confirm")?.action as
            | { event?: { name?: string } }
            | undefined
        )?.event?.name,
      ).toBe("choice.submit");

      const cand0 = ambigBody.candidates[0];
      const cand1 = ambigBody.candidates[1];
      if (!cand0 || !cand1) {
        throw new Error("Expected two same-title candidates");
      }

      const card = page.getByTestId("home-project-ambiguity-card");
      await expect(card).toBeVisible();
      await expect(card.locator('[data-genui-kind="choice_list"]')).toBeVisible();
      await expect(card.locator('[data-slot="genui-choice-list"]')).toBeVisible();

      const opt0 = card.locator('[data-slot="genui-choice-item"][data-option-id="cand_0"] button');
      const opt1 = card.locator('[data-slot="genui-choice-item"][data-option-id="cand_1"] button');
      const confirmBtn = card.locator('[data-slot="genui-choice-confirm"]');
      await expect(opt0).toContainText("SharedApp");
      await expect(opt0).toContainText(cand0.projectId);
      await expect(opt1).toContainText("SharedApp");
      await expect(opt1).toContainText(cand1.projectId);
      await expect(confirmBtn).toBeDisabled();

      expect(confirmRequests).toHaveLength(0);
      expect(
        readPmStubInvocations(stubLog, trackedPmExactPaths, [leaderWorkspacesRoot]),
      ).toHaveLength(0);

      await opt1.click();
      await expect(opt1).toHaveAttribute("aria-pressed", "true");
      await expect(opt0).toHaveAttribute("aria-pressed", "false");
      await expect(confirmBtn).toBeEnabled();

      expect(confirmRequests).toHaveLength(0);
      expect(
        readPmStubInvocations(stubLog, trackedPmExactPaths, [leaderWorkspacesRoot]),
      ).toHaveLength(0);
      const snapBeforeConfirm = (await (
        await page.request.get(`${isolatedServer.url}/api/snapshot`, { headers })
      ).json()) as {
        roleSessions?: { orchestrator?: string | null; pms?: Record<string, string> };
      };
      expect(Object.keys(snapBeforeConfirm.roleSessions?.pms ?? {})).toHaveLength(0);

      await page.context().setOffline(true);
      try {
        await expect(card).toBeVisible();
        await expect(opt0).toBeDisabled();
        await expect(opt1).toBeDisabled();
        await expect(confirmBtn).toBeDisabled();
        await expect(card.getByRole("alert")).toBeVisible();
        expect(confirmRequests).toHaveLength(0);
      } finally {
        await page.context().setOffline(false);
      }

      await expect(opt0).toBeEnabled();
      await expect(opt1).toBeEnabled();
      await expect(opt1).toHaveAttribute("aria-pressed", "true");
      await expect(opt0).toHaveAttribute("aria-pressed", "false");
      await expect(confirmBtn).toBeEnabled();

      const [confirmRes] = await Promise.all([
        page.waitForResponse(
          (res) =>
            res
              .url()
              .endsWith(
                `/api/orchestration/home/project-request/${encodeURIComponent(ambigBody.bindingId)}/confirm`,
              ) && res.request().method() === "POST",
        ),
        confirmBtn.click(),
      ]);
      expect(confirmRes.status(), await confirmRes.text()).toBe(200);
      expect(confirmRequests).toHaveLength(1);
      expect(confirmRequests[0]?.body).toMatchObject({
        content: ambiguousQuestion,
        targetProjectId: cand1.projectId,
        targetEpoch: cand1.targetEpoch,
      });

      const receipt = (await confirmRes.json()) as {
        kind: string;
        bindingId: string;
        projectId: string;
        sessionId: string;
      };
      expect(receipt.kind).toBe("delivered");
      expect(receipt.bindingId).toBe(ambigBody.bindingId);
      expect(receipt.projectId).toBe(cand1.projectId);

      await expect(card).toBeHidden();
      const delivered = page.getByTestId("home-project-request-delivered");
      await expect(delivered).toBeVisible();
      await expect(delivered).toHaveAttribute("data-project-id", cand1.projectId);
      await expect(delivered).toHaveAttribute("data-binding-id", ambigBody.bindingId);

      const chosenIsolatedPath = isolatedPathByProjectId.get(cand1.projectId);
      const otherIsolatedPath = isolatedPathByProjectId.get(cand0.projectId);
      if (!chosenIsolatedPath || !otherIsolatedPath) {
        throw new Error("Expected isolated leader workspace paths for both candidates");
      }
      await expect
        .poll(() => readPmStubInvocations(stubLog, [chosenIsolatedPath]).length, {
          timeout: 15_000,
        })
        .toBe(1);
      expect(readPmStubInvocations(stubLog, [otherIsolatedPath])).toHaveLength(0);
      expect(readPmStubInvocations(stubLog, rawProjectPaths)).toHaveLength(0);
      expect(
        readPmStubInvocations(stubLog, trackedPmExactPaths, [leaderWorkspacesRoot]),
      ).toHaveLength(1);

      const snapAfterConfirm = (await (
        await page.request.get(`${isolatedServer.url}/api/snapshot`, { headers })
      ).json()) as {
        roleSessions?: { orchestrator?: string | null; pms?: Record<string, string> };
      };
      expect(snapAfterConfirm.roleSessions?.pms?.[cand1.projectId]).toBe(receipt.sessionId);
      expect(snapAfterConfirm.roleSessions?.pms?.[cand0.projectId]).toBeUndefined();
      expect(snapAfterConfirm.roleSessions?.orchestrator).toBe(orchestratorId);
      expect(await fetchSessionTurnTexts(isolatedServer, receipt.sessionId)).toEqual([
        ambiguousQuestion,
      ]);

      const genericQuestion = "전체 프로젝트 현황 요약해줘";
      await box.fill(genericQuestion);
      const [globalRes] = await Promise.all([
        page.waitForResponse(
          (res) =>
            res.url().endsWith("/api/orchestration/orchestrator/messages") &&
            res.request().method() === "POST",
        ),
        box.press("Enter"),
      ]);
      expect(globalRes.status(), await globalRes.text()).toBe(200);

      const snapAfterGlobal = (await (
        await page.request.get(`${isolatedServer.url}/api/snapshot`, { headers })
      ).json()) as {
        roleSessions?: { orchestrator?: string | null; pms?: Record<string, string> };
      };
      expect(snapAfterGlobal.roleSessions?.orchestrator).toBeTruthy();
      expect(
        await fetchSessionTurnTexts(
          isolatedServer,
          snapAfterGlobal.roleSessions?.orchestrator as string,
        ),
      ).toContain(genericQuestion);
      expect(readPmStubInvocations(stubLog, rawProjectPaths)).toHaveLength(0);
      expect(
        readPmStubInvocations(stubLog, trackedPmExactPaths, [leaderWorkspacesRoot]),
      ).toHaveLength(1);
      expect(await fetchSessionTurnTexts(isolatedServer, receipt.sessionId)).toEqual([
        ambiguousQuestion,
      ]);

      const activeBox = page.locator(COMPOSER_EDITOR_SELECTOR).first();
      await expect(activeBox).toBeVisible();
      await activeBox.fill("/pm SharedApp 취소할 요청");
      const [cancelAmbigRes] = await Promise.all([
        page.waitForResponse(
          (res) =>
            res.url().endsWith("/api/orchestration/home/project-request") &&
            res.request().method() === "POST",
        ),
        activeBox.press("Enter"),
      ]);
      expect(cancelAmbigRes.status(), await cancelAmbigRes.text()).toBe(200);
      const cancelAmbigBody = (await cancelAmbigRes.json()) as {
        kind: string;
        wakes: number;
        a2ui?: { catalogId?: string };
      };
      expect(cancelAmbigBody.kind).toBe("ambiguous_project_target");
      expect(cancelAmbigBody.wakes).toBe(0);
      expect(cancelAmbigBody.a2ui?.catalogId).toBe("agentflow.a2ui.v1");

      await expect(card).toBeVisible();
      await expect(card.locator('[data-genui-kind="choice_list"]')).toBeVisible();

      const writesAfterAmbigCard: Array<{ method: string; url: string }> = [];
      page.on("request", (req) => {
        const method = req.method();
        const url = req.url();
        if (!url.startsWith(isolatedServer.url)) return;
        if (["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
          if (!url.includes("/api/policy/evaluate")) {
            writesAfterAmbigCard.push({ method, url });
          }
        }
      });

      await card.locator('[data-slot="genui-choice-item"][data-option-id="cand_0"] button').click();
      await card.getByRole("button", { name: "선택 취소" }).click();
      await expect(card).toBeHidden();

      expect(writesAfterAmbigCard).toHaveLength(0);
      expect(confirmRequests).toHaveLength(1);
      expect(readPmStubInvocations(stubLog, rawProjectPaths)).toHaveLength(0);
      expect(
        readPmStubInvocations(stubLog, trackedPmExactPaths, [leaderWorkspacesRoot]),
      ).toHaveLength(1);
      expect(await fetchSessionTurnTexts(isolatedServer, receipt.sessionId)).toEqual([
        ambiguousQuestion,
      ]);
      expect(pageErrors).toEqual([]);
    } finally {
      await isolatedServer.stop();
    }
  });
});
