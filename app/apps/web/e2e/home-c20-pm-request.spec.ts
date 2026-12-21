import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { SessionSnapshot } from "@codeden/contracts";
import { expect, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

function installStubClaude(base: string, logFile: string): string {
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
  return binDir;
}

function readStubInvocations(logFile: string): Array<{ argv: string[]; cwd: string }> {
  try {
    return readFileSync(logFile, "utf8")
      .split("\n")
      .filter((line) => line.trim().length > 0)
      .map((line) => JSON.parse(line) as { argv: string[]; cwd: string });
  } catch {
    return [];
  }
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
        const binDir = installStubClaude(base, stubLog);
        return {
          ...env,
          PATH: `${binDir}:${env.PATH ?? ""}`,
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
    await expect(page.getByTestId("orchestrator-readonly-badge")).toBeVisible();
    await expect(page.getByTestId("home-starter-writing")).toBeVisible();

    const sameQuestion = "C20 동일 질문 상태 브리핑 확인";
    const box = page.locator("textarea").first();
    await expect(box).toBeVisible();
    await expect(page.getByTestId("home-project-target-picker")).toHaveCount(0);
    await box.fill("/pm");
    const select = page.getByTestId("home-project-target-select");
    await expect(select).toBeVisible();
    await select.selectOption(projectA.id);
    await expect(box).toHaveValue("");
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
    expect(snapAfterA.roleSessions?.orchestrator).toBeNull();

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
      await roPage.goto(`http://${readonlySession.boundHost}/`, {
        waitUntil: "domcontentloaded",
      });
      await expect(roPage.getByTestId("home-starter-writing")).toBeVisible();
      const roBox = roPage.locator("textarea").first();
      await expect(roBox).toBeVisible();
      await expect(roPage.getByTestId("home-project-target-picker")).toHaveCount(0);
      await roBox.fill("/pm");
      const roSelect = roPage.getByTestId("home-project-target-select");
      await expect(roSelect).toBeVisible();
      await roSelect.selectOption(projectA.id);
      await expect(roBox).toHaveValue("");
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

    await page.goto(`${new URL(server.launchUrl).origin}/`, { waitUntil: "domcontentloaded" });
    const homeSelect = page.getByTestId("home-project-target-select");
    await expect(homeSelect).toBeVisible();
    await expect(homeSelect).toHaveValue(projectB.id);
    await homeSelect.selectOption(projectA.id);
    const homeBox = page.locator("textarea").first();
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
      await expect(homeBox).toHaveValue(retryQuestion);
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
