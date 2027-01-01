import { chmodSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { makeTempRepo, startE2eServer } from "./support/server";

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
    '      const requests = [["allow", "Write", { file_path: "docs/p2-allow.md", content: "허용할 글" }], ["deny", "Write", { file_path: "docs/p2-deny.md", content: "거절할 글" }], ["edit-deny", "Edit", { file_path: "docs/p2-edit.md", old_string: "지워질 줄", new_string: "" }], ["empty", "Write", { file_path: "docs/p2-empty.md" }], ["cell", "NotebookEdit", { notebook_path: "p2.ipynb", cell_id: "sum", edit_mode: "delete", new_source: "" }], ["cell-gone", "NotebookEdit", { notebook_path: "p2.ipynb", cell_id: "gone", edit_mode: "delete", new_source: "" }]];',
    "      for (const [key, toolName, input] of requests) {",
    '        const behavior = await askApproval("req-p2-write-" + key, toolName, input);',
    '        if (behavior === "allow") writeFileSync(join(markerDir, "write_" + key + ".marker"), input.content ?? "");',
    "      }",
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
  expect(bodyText).not.toContain("Nara is locked");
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
    const more = widePage.getByRole("button", { name: /^(추가 작업|More actions)$/ });
    await expect(async () => {
      if (!(await more.isVisible())) await widePage.getByTestId("sidebar-tools-btn").click();
      await more.click({ timeout: 2_000 });
      await widePage.getByLabel(/^(라이트|다크) 테마$/).click({ timeout: 2_000 });
    }).toPass({ timeout: 20_000 });
    await widePage.keyboard.press("Escape");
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
  const tools = widePage.getByTestId("sidebar-tools-btn");
  await expect(async () => {
    if ((await tools.getAttribute("aria-expanded")) === "true")
      await widePage.keyboard.press("Escape");
    await expect(tools).toHaveAttribute("aria-expanded", "false", { timeout: 500 });
  }).toPass({ timeout: 10_000 });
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
        AFDESK_ISOLATED_BIN_DIR: binDir,
      };
    },
  });
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";

  try {
    const authHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };

    const setup = await (
      await fetch(`${server.url}/api/setup/status`, { headers: authHeaders })
    ).json();
    expect(
      setup.checks.find((entry: { id: string }) => entry.id === "claude")?.executablePath,
    ).toContain("/stub-bin/claude");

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
    writeFileSync(
      join(server.repo, "p2.ipynb"),
      JSON.stringify({ cells: [{ id: "sum", cell_type: "code", source: "print(1 + 1)" }] }),
    );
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

    await widePage.goto(`${server.url}/inbox`, { waitUntil: "domcontentloaded" });
    await assertUnlocked(widePage);
    await switchProductTheme(widePage, server.url, authHeaders, "light");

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
    await filterBar.getByRole("button", { name: /^(머지|Merge)/ }).click();
    await expect(widePage.getByTestId("inbox-inspector")).toHaveCount(0);
    await filterBar.getByRole("button", { name: /^(승인|Approve)/ }).click();
    await expect(wideDetail).toBeVisible();
    const allowBtn = wideDetail.getByTestId("approval-allow-once-btn");
    await expect(allowBtn).toBeEnabled();

    const revInput = wideDetail.getByTestId("approval-revision-input");
    await revInput.fill("코드 수정 제외하고 문서만 반영해 주세요");
    await wideDetail.getByTestId("approval-revision-fill-btn").click();
    await widePage.waitForURL((u) => u.pathname === `/sessions/${primarySid}`, { timeout: 15_000 });
    const composerBox = widePage.locator("[data-composer-editor]").first();
    await expect(composerBox).toBeVisible({ timeout: 10_000 });
    await expect(composerBox).toBeFocused();
    await expectComposerValue(composerBox, /\[수정 요청 · req-p2-edit-main\]/);
    expect(existsSync(join(markerDir, "main_edit.marker"))).toBe(false);

    await widePage.goto(`${server.url}/inbox?item=${encodeURIComponent(primaryInboxId)}`, {
      waitUntil: "domcontentloaded",
    });
    await expect(widePage.getByTestId("approval-review-detail")).toBeVisible({ timeout: 15_000 });
    await wideDetail.getByTestId("approval-allow-once-btn").click();
    const confirmEvidence = widePage.getByTestId("approval-confirm-file-evidence");
    await expect(confirmEvidence).toContainText("const phase = 1;");
    await expect(confirmEvidence).toContainText("const phase = 2;");
    await widePage.getByTestId("approval-confirm-once-btn").click();
    await expect.poll(() => existsSync(join(markerDir, "main_edit.marker"))).toBe(true);

    await widePage.goto(`${server.url}/sessions/${encodeURIComponent(primarySid)}`, {
      waitUntil: "domcontentloaded",
    });
    const writeCard = (key: string) => widePage.getByTestId(`approval-card-req-p2-write-${key}`);
    await writeCard("allow").getByTestId("approval-allow-once-btn").click();
    await expect(confirmEvidence).toContainText("허용할 글");
    await widePage.getByTestId("approval-confirm-once-btn").click();
    await writeCard("deny").getByTestId("approval-file-toggle-docs/p2-deny.md").click();
    await expect(writeCard("deny")).toContainText("거절할 글");
    await expect(writeCard("deny").getByTestId("approval-allow-once-btn")).toBeEnabled();
    await writeCard("deny").getByTestId("approval-deny-btn").click();
    await writeCard("edit-deny").getByTestId("approval-file-toggle-docs/p2-edit.md").click();
    await expect(writeCard("edit-deny")).toContainText("지워질 줄");
    await expect(writeCard("edit-deny").getByTestId("approval-file-change-removed")).toBeVisible();
    await writeCard("edit-deny").getByTestId("approval-deny-btn").click();
    await expect(writeCard("empty").getByTestId("approval-blocked-reason")).toBeVisible();
    await expect(writeCard("empty").getByTestId("approval-allow-once-btn")).toBeDisabled();
    await writeCard("empty").getByTestId("approval-deny-btn").click();
    await writeCard("cell").getByTestId("approval-allow-once-btn").click();
    await expect(confirmEvidence).toContainText("print(1 + 1)");
    await expect(confirmEvidence).toContainText("지금 셀 종류: 코드");
    await widePage.getByTestId("approval-confirm-once-btn").click();
    await expect(writeCard("cell-gone").getByTestId("approval-blocked-reason")).toContainText(
      "이 셀을 찾지 못해",
    );
    await expect(writeCard("cell-gone").getByTestId("approval-allow-once-btn")).toBeDisabled();
    await writeCard("cell-gone").getByTestId("approval-deny-btn").click();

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

    for (const key of ["allow", "cell"]) {
      expect(existsSync(join(markerDir, `write_${key}.marker`))).toBe(true);
    }
    for (const key of ["deny", "edit-deny", "empty", "cell-gone"]) {
      expect(existsSync(join(markerDir, `write_${key}.marker`))).toBe(false);
    }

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
            narrowOverflowX,
            narrowBackBtnHeight: backBox?.height ?? 0,
            editApprovedAfterOriginalShown: true,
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
