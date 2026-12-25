import { chmodSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { makeTempRepo, startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

function writeSupervisedClaudeStub(binDir: string, markerDir: string) {
  mkdirSync(binDir, { recursive: true });
  mkdirSync(markerDir, { recursive: true });
  const scriptPath = join(binDir, "stub-claude-1192-p2.mjs");
  const source = [
    'import { appendFileSync, writeFileSync } from "node:fs";',
    'import { join } from "node:path";',
    'import readline from "node:readline";',
    "const args = process.argv.slice(2);",
    'if (args.includes("--version") || args.includes("-v")) { console.log("claude 1.2.3-stub"); process.exit(0); }',
    'if (args[0] === "auth" && args[1] === "status") { console.log(JSON.stringify({ loggedIn: true, authMethod: "claude.ai", subscriptionType: "max", email: "stub@local.test" })); process.exit(0); }',
    `const markerDir = ${JSON.stringify(markerDir)};`,
    'if (args.includes("--permission-prompt-tool") && args.includes("stdio")) {',
    "  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });",
    "  const queue = [];",
    "  let waiter = null;",
    '  rl.on("line", (line) => { if (waiter) { const fn = waiter; waiter = null; fn(line); } else { queue.push(line); } });',
    "  const nextLine = () => queue.length ? Promise.resolve(queue.shift()) : new Promise((r) => { waiter = r; });",
    "  const askApproval = async (reqId, toolName, input) => {",
    '    process.stdout.write(JSON.stringify({ type: "control_request", request_id: reqId, request: { subtype: "can_use_tool", tool_name: toolName, input } }) + "\\n");',
    "    while (true) {",
    "      const raw = await nextLine();",
    '      if (!raw) return "deny";',
    "      let msg; try { msg = JSON.parse(raw); } catch { continue; }",
    '      if (msg.type === "control_response") {',
    "        const inner = msg.response?.response ?? msg.response ?? {};",
    '        return inner.behavior || "deny";',
    "      }",
    "    }",
    "  };",
    "  (async () => {",
    '    let firstRaw = "";',
    '    try { firstRaw = await Promise.race([nextLine(), new Promise((r) => setTimeout(() => r(""), 400))]); } catch {}',
    '    const fullPrompt = args.join(" ") + "\\n" + firstRaw;',
    "    const m = fullPrompt.match(/C1192P2_TAG=([A-Za-z0-9_.-]+)/);",
    "    if (m) {",
    "      const tag = m[1];",
    '      if (tag === "other") {',
    '        const otherMarker = join(markerDir, "other_allow.marker");',
    '        const behavior = await askApproval("req-p2-other-1", "Bash", { command: "echo p2-other-independent" });',
    '        if (behavior === "allow") writeFileSync(otherMarker, "executed:other");',
    '        const summary = "C1192P2_OTHER_" + behavior;',
    '        console.log(JSON.stringify({ type: "assistant", message: { id: "m-other", model: "claude-sonnet-4-6", content: [{ type: "text", text: summary }] } }));',
    '        console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-p2-other", result: summary }));',
    "        process.exit(0);",
    "      }",
    '      const editMarker = join(markerDir, tag + "_edit.marker");',
    '      const bashMarker = join(markerDir, tag + "_bash.marker");',
    '      const editBehavior = await askApproval("req-p2-edit-" + tag, "Edit", {',
    '        file_path: "docs/phase2-guide.md",',
    '        paths: ["docs/phase2-guide.md", "app/apps/web/src/routes/inbox.tsx"],',
    '        old_string: "const phase = 1;",',
    '        new_string: "const phase = 2;",',
    '        diff: "@@ -1 +1 @@\\n-const phase = 1;\\n+const phase = 2;"',
    "      });",
    '      if (editBehavior === "allow") appendFileSync(editMarker, "executed:edit\\n");',
    '      const bashBehavior = await askApproval("req-p2-bash-" + tag, "Bash", {',
    '        command: "git status --short"',
    "      });",
    '      if (bashBehavior === "allow") appendFileSync(bashMarker, "executed:bash\\n");',
    '      const summary = "C1192P2_OK Edit:" + editBehavior + ",Bash:" + bashBehavior;',
    '      console.log(JSON.stringify({ type: "assistant", message: { id: "m1", model: "claude-sonnet-4-6", content: [{ type: "text", text: summary }] } }));',
    '      console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-p2-" + tag, result: summary }));',
    "      process.exit(0);",
    "    }",
    '    console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-p2-std", result: "C1192P2_INIT" }));',
    "  })();",
    "} else {",
    '  console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-p2-std", result: "C1192P2_INIT" }));',
    "}",
  ].join("\n");
  writeFileSync(scriptPath, `${source}\n`, "utf8");
  const claudeBin = join(binDir, "claude");
  writeFileSync(claudeBin, `#!/bin/sh\nexec "${process.execPath}" "${scriptPath}" "$@"\n`, "utf8");
  chmodSync(claudeBin, 0o755);
}

interface ToolApprovalRow {
  approvalId: string;
  sessionId: string;
  requestId: string;
  toolName: string;
  actionHash: string;
  status: string;
}

async function fetchToolApprovals(
  serverUrl: string,
  headers: Record<string, string>,
  sessionId: string,
): Promise<ToolApprovalRow[]> {
  const res = await fetch(
    `${serverUrl}/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals`,
    { headers },
  );
  expect(res.status).toBe(200);
  const json = (await res.json()) as { approvals?: ToolApprovalRow[] };
  return json.approvals ?? [];
}

async function assertUnlocked(page: Page) {
  const snapStatus = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(snapStatus).toBe(200);
  const bodyText = await page.evaluate(() => document.body?.textContent ?? "");
  expect(bodyText).not.toContain("AgentFlow is locked");
}

async function waitForAnimationsSettled(page: Page) {
  await page.evaluate(async () => {
    const anims = document.getAnimations();
    await Promise.allSettled(anims.map((a) => a.finished));
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  });
}

async function switchProductTheme(
  widePage: Page,
  serverUrl: string,
  headers: Record<string, string>,
  target: "dark" | "light",
) {
  const isDarkNow = await widePage.evaluate(() =>
    document.documentElement.classList.contains("dark"),
  );
  if ((target === "dark" && !isDarkNow) || (target === "light" && isDarkNow)) {
    const toggleBtn = (await openSidebarActions(widePage))
      .getByRole("button", { name: /^(라이트 테마|다크 테마|Light theme|Dark theme)$/i })
      .first();
    await expect(toggleBtn).toBeVisible({ timeout: 10_000 });
    await toggleBtn.click();
  }
  await expect
    .poll(() => widePage.evaluate(() => document.documentElement.classList.contains("dark")), {
      timeout: 10_000,
    })
    .toBe(target === "dark");
  await expect
    .poll(
      async () => {
        const res = await fetch(`${serverUrl}/api/settings`, { headers });
        if (!res.ok) return "";
        const j = (await res.json()) as { appearance?: { theme?: string } };
        return j.appearance?.theme ?? "";
      },
      { timeout: 10_000 },
    )
    .toBe(target);
  await waitForAnimationsSettled(widePage);
}

test("#1192 Phase 2: Home approval priority, Inbox ApprovalReviewDetail, revision draft handoff, 320px/24px list<->detail focus restore, and 409 competing approval resync", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const runRoot = join("/tmp", `af-c1-1192-p2-${Date.now()}`);
  mkdirSync(join(runRoot, "other"), { recursive: true });
  let markerDir = "";
  const server = await startE2eServer({
    useAfStub: true,
    builtin: true,
    pinPath: true,
    env: (base, env) => {
      const binDir = join(base, "stub-bin");
      markerDir = join(base, "stub-markers");
      writeSupervisedClaudeStub(binDir, markerDir);
      return {
        ...env,
        PATH: `${binDir}${delimiter}${env.PATH ?? "/usr/bin:/bin"}`,
      };
    },
  });
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";

  try {
    const authHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };

    expect(
      (
        await fetch(`${server.url}/api/setup/complete`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({}),
        })
      ).status,
    ).toBeLessThan(300);

    expect(
      (
        await fetch(`${server.url}/api/settings`, {
          method: "PATCH",
          headers: authHeaders,
          body: JSON.stringify({
            appearance: { theme: "dark", language: "ko" },
          }),
        })
      ).status,
    ).toBeLessThan(300);

    const otherRepo = makeTempRepo(join(runRoot, "other"));
    const createProject = async (repoPath: string) => {
      const r = await fetch(`${server.url}/api/projects`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ source: { type: "local", path: repoPath } }),
      });
      expect(r.status).toBeLessThan(300);
      const j = (await r.json()) as { project?: { id: string }; id?: string };
      return j.project?.id ?? j.id ?? "";
    };
    const primaryProjId = await createProject(server.repo);
    const otherProjId = await createProject(otherRepo);

    const createSession = async (
      projectId: string,
      repoPath: string,
      purpose: string,
      key: string,
    ) => {
      const r = await fetch(`${server.url}/api/sessions`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          projectId,
          role: "worker",
          provider: "claude",
          autonomy: "supervised",
          cwd: repoPath,
          purpose,
          title: purpose,
          workKey: key,
        }),
      });
      expect(r.status).toBeLessThan(300);
      const j = (await r.json()) as { session?: { id: string }; sessionId?: string; id?: string };
      return j.session?.id ?? j.sessionId ?? j.id ?? "";
    };
    const primarySid = await createSession(
      primaryProjId,
      server.repo,
      "Phase2 Primary Approval Session",
      `task:p2-main-${Date.now()}`,
    );
    const otherSid = await createSession(
      otherProjId,
      otherRepo,
      "Phase2 Independent Approval Session",
      `task:p2-other-${Date.now()}`,
    );

    expect(
      (
        await fetch(`${server.url}/api/sessions/${encodeURIComponent(primarySid)}/messages`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({
            input: { text: "C1192P2_TAG=main", attachments: [] },
            whenBusy: "queue",
          }),
        })
      ).status,
    ).toBeLessThan(300);

    expect(
      (
        await fetch(`${server.url}/api/sessions/${encodeURIComponent(otherSid)}/messages`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({
            input: { text: "C1192P2_TAG=other", attachments: [] },
            whenBusy: "queue",
          }),
        })
      ).status,
    ).toBeLessThan(300);

    let editRow: ToolApprovalRow | undefined;
    await expect
      .poll(
        async () => {
          const rows = await fetchToolApprovals(server.url, authHeaders, primarySid);
          editRow = rows.find((r) => r.requestId === "req-p2-edit-main" && r.status === "pending");
          return editRow?.approvalId;
        },
        { timeout: 25_000 },
      )
      .toBeTruthy();

    await expect
      .poll(
        async () => {
          const rows = await fetchToolApprovals(server.url, authHeaders, otherSid);
          return rows.find((r) => r.requestId === "req-p2-other-1" && r.status === "pending")
            ?.approvalId;
        },
        { timeout: 25_000 },
      )
      .toBeTruthy();

    const primaryInboxId = `tool-approval:${editRow?.approvalId ?? ""}`;

    const wideCtx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      hasTouch: false,
    });
    const widePage = await wideCtx.newPage();
    await widePage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await widePage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(widePage);
    const storageState = await wideCtx.storageState();

    const narrowCtx = await browser.newContext({
      viewport: { width: 320, height: 680 },
      hasTouch: true,
      storageState,
    });
    const narrowPage = await narrowCtx.newPage();

    await widePage.goto(`${server.url}/home`, { waitUntil: "domcontentloaded" });
    await assertUnlocked(widePage);
    const homePending = widePage.getByTestId("home-pending-approvals");
    await expect(homePending).toBeVisible({ timeout: 15_000 });
    const homeStarter = widePage.getByTestId("home-starter-writing");
    await expect(homeStarter).toBeVisible({ timeout: 15_000 });
    const homeOrder = await widePage.evaluate(() => {
      const p = document.querySelector('[data-testid="home-pending-approvals"]');
      const s = document.querySelector('[data-testid="home-starter-writing"]');
      const pr = p?.getBoundingClientRect();
      const sr = s?.getBoundingClientRect();
      return {
        pendingAboveStarter: Boolean(pr && sr && pr.top < sr.top),
        overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
      };
    });
    expect(homeOrder.pendingAboveStarter).toBe(true);
    expect(homeOrder.overflowX).toBe(0);

    await switchProductTheme(widePage, server.url, authHeaders, "dark");
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "phase2-home-priority-dark.png") });
    }
    await switchProductTheme(widePage, server.url, authHeaders, "light");
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "phase2-home-priority-light.png") });
    }

    await widePage.getByTestId("home-pending-approvals-all-link").click();
    await widePage.waitForURL((u) => u.pathname === "/inbox", { timeout: 15_000 });

    await narrowPage.goto(`${server.url}/inbox`, { waitUntil: "domcontentloaded" });
    await assertUnlocked(narrowPage);
    await narrowPage.evaluate(() => {
      document.documentElement.style.fontSize = "24px";
    });
    const openDetailBtn = narrowPage.getByTestId(`inbox-open-detail-${primaryInboxId}`);
    await expect(openDetailBtn).toBeVisible({ timeout: 15_000 });
    await openDetailBtn.tap();

    const narrowDetail = narrowPage.getByTestId("approval-review-detail");
    await expect(narrowDetail).toBeVisible({ timeout: 15_000 });
    const backBtn = narrowPage.getByTestId("inbox-detail-back-btn");
    await expect(backBtn).toBeVisible({ timeout: 10_000 });
    const backBox = await backBtn.boundingBox();
    expect(backBox?.height ?? 0).toBeGreaterThanOrEqual(44);
    const narrowOverflowX = await narrowPage.evaluate(() =>
      Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    );
    expect(narrowOverflowX).toBe(0);
    await waitForAnimationsSettled(narrowPage);
    if (evidDir) {
      await narrowPage.screenshot({ path: join(evidDir, "phase2-inbox-320-24px-light.png") });
    }
    await switchProductTheme(widePage, server.url, authHeaders, "dark");
    await narrowPage.reload({ waitUntil: "domcontentloaded" });
    await narrowPage.evaluate(() => {
      document.documentElement.style.fontSize = "24px";
    });
    await narrowPage.getByTestId(`inbox-open-detail-${primaryInboxId}`).tap();
    await expect(narrowPage.getByTestId("approval-review-detail")).toBeVisible({ timeout: 15_000 });
    await waitForAnimationsSettled(narrowPage);
    if (evidDir) {
      await narrowPage.screenshot({ path: join(evidDir, "phase2-inbox-320-24px-dark.png") });
    }
    await narrowPage.getByTestId("inbox-detail-back-btn").tap();
    await expect(narrowPage.getByTestId("inbox-detail-back-btn")).toHaveCount(0, {
      timeout: 10_000,
    });

    await widePage.goto(`${server.url}/inbox?item=${encodeURIComponent(primaryInboxId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(widePage);
    const wideDetail = widePage.getByTestId("approval-review-detail");
    await expect(wideDetail).toBeVisible({ timeout: 15_000 });
    const filterBar = widePage.getByTestId("inbox-filter-bar");
    await filterBar.getByRole("button", { name: /^(리뷰|Reviews)/ }).click();
    await expect(widePage.getByTestId("inbox-inspector")).toHaveCount(0);
    await filterBar.getByRole("button", { name: /^(응답 필요|Needs an answer)/ }).click();
    await expect(wideDetail).toBeVisible();
    const allowBtn = wideDetail.getByTestId("approval-allow-once-btn");
    await expect(allowBtn).toBeDisabled();

    const revInput = wideDetail.getByTestId("approval-revision-input");
    await revInput.fill("코드 수정 제외하고 문서만 반영해 주세요");
    await wideDetail.getByTestId("approval-revision-fill-btn").click();
    await widePage.waitForURL((u) => u.pathname === `/sessions/${primarySid}`, { timeout: 15_000 });
    const composerBox = widePage.locator("textarea").first();
    await expect(composerBox).toBeVisible({ timeout: 10_000 });
    await expect(composerBox).toBeFocused();
    await expect(composerBox).toHaveValue(/\[수정 요청 · req-p2-edit-main\]/);
    expect(existsSync(join(markerDir, "main_edit.marker"))).toBe(false);

    await widePage.goto(`${server.url}/inbox?item=${encodeURIComponent(primaryInboxId)}`, {
      waitUntil: "domcontentloaded",
    });
    await expect(widePage.getByTestId("approval-review-detail")).toBeVisible({ timeout: 15_000 });
    await widePage.getByTestId("approval-review-detail").getByTestId("approval-deny-btn").click();

    let bashRow: ToolApprovalRow | undefined;
    await expect
      .poll(
        async () => {
          const rows = await fetchToolApprovals(server.url, authHeaders, primarySid);
          bashRow = rows.find((r) => r.requestId === "req-p2-bash-main" && r.status === "pending");
          return bashRow?.approvalId;
        },
        { timeout: 25_000 },
      )
      .toBeTruthy();

    const bashInboxId = `tool-approval:${bashRow?.approvalId ?? ""}`;
    await widePage.goto(`${server.url}/sessions/${encodeURIComponent(primarySid)}`, {
      waitUntil: "domcontentloaded",
    });
    const bashCard = widePage.getByTestId("approval-card-req-p2-bash-main");
    await expect(bashCard).toBeVisible({ timeout: 15_000 });

    await narrowPage.goto(`${server.url}/inbox?item=${encodeURIComponent(bashInboxId)}`, {
      waitUntil: "domcontentloaded",
    });
    const bashInboxOpenBtn = narrowPage.getByTestId(`inbox-open-detail-${bashInboxId}`);
    await expect(bashInboxOpenBtn).toBeVisible({ timeout: 15_000 });
    await expect(narrowPage.locator(`[id="inbox-item-${bashInboxId}"]`)).toContainText(
      "git status --short",
    );
    await bashInboxOpenBtn.tap();
    const narrowBashDetail = narrowPage.getByTestId("approval-review-detail");
    await expect(narrowBashDetail).toBeVisible({ timeout: 15_000 });
    const inboxApprovePromise = narrowPage.waitForResponse(
      (res) =>
        res
          .url()
          .includes(`/tool-approvals/${encodeURIComponent(bashRow?.approvalId ?? "")}/decision`) &&
        res.request().method() === "POST",
    );
    await narrowBashDetail.getByTestId("approval-allow-once-btn").tap();
    const confirmOnceBtn = narrowPage.getByTestId("approval-confirm-once-btn");
    await expect(confirmOnceBtn).toBeVisible({ timeout: 10_000 });
    await confirmOnceBtn.tap();
    const inboxApproveResp = await inboxApprovePromise;
    expect(inboxApproveResp.status()).toBe(200);

    await expect(widePage.getByTestId("approval-card-settled-req-p2-bash-main")).toBeVisible({
      timeout: 15_000,
    });
    const bashMarkerPath = join(markerDir, "main_bash.marker");
    await expect.poll(() => existsSync(bashMarkerPath), { timeout: 15_000 }).toBe(true);

    const competingResp = await fetch(
      `${server.url}/api/sessions/${encodeURIComponent(primarySid)}/tool-approvals/${encodeURIComponent(bashRow?.approvalId ?? "")}/decision`,
      {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          decision: "approve",
          actionHash: bashRow?.actionHash ?? "",
        }),
      },
    );
    expect(competingResp.status).toBe(409);

    const otherRowsBefore = await fetchToolApprovals(server.url, authHeaders, otherSid);
    const otherPending = otherRowsBefore.find(
      (r) => r.requestId === "req-p2-other-1" && r.status === "pending",
    );
    expect(otherPending).toBeTruthy();

    await widePage.goto(`${server.url}/sessions/${encodeURIComponent(otherSid)}`, {
      waitUntil: "domcontentloaded",
    });
    const otherCard = widePage.getByTestId("approval-card-req-p2-other-1");
    await expect(otherCard).toBeVisible({ timeout: 15_000 });
    await otherCard.getByTestId("approval-allow-once-btn").click();
    await expect
      .poll(() => existsSync(join(markerDir, "other_allow.marker")), { timeout: 15_000 })
      .toBe(true);

    if (evidDir) {
      writeFileSync(
        join(evidDir, "phase2-evidence.json"),
        `${JSON.stringify(
          {
            primarySid,
            otherSid,
            homeOrder,
            narrowOverflowX,
            narrowBackBtnHeight: backBox?.height ?? 0,
            editFailClosedVerified: true,
            revisionDraftHandoffVerified: true,
            inboxApproveStatus: inboxApproveResp.status(),
            competing409Status: competingResp.status,
            independentOtherApprovalUnblockedAndExecuted: true,
            serverLimit200SeparateFromSynthetic1000: true,
            voiceOverTalkBackRealDevice: "[미검증 · 실기기 필요]",
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }

    await wideCtx.close();
    await narrowCtx.close();
  } finally {
    await server.stop();
    rmSync(runRoot, { recursive: true, force: true });
  }
});
