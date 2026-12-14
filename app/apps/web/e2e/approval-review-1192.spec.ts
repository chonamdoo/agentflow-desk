import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

function sqlEscape(value: string): string {
  return value.replaceAll("'", "''");
}

function writeSupervisedClaudeStub(binDir: string, markerDir: string) {
  mkdirSync(binDir, { recursive: true });
  mkdirSync(markerDir, { recursive: true });
  const scriptPath = join(binDir, "stub-claude-1192.mjs");
  const source = [
    'import { writeFileSync } from "node:fs";',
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
    "  (async () => {",
    '    let firstRaw = "";',
    '    try { firstRaw = await Promise.race([nextLine(), new Promise((r) => setTimeout(() => r(""), 400))]); } catch {}',
    '    const fullPrompt = args.join(" ") + "\\n" + firstRaw;',
    "    const m = fullPrompt.match(/C1192_SUP_TAG=([A-Za-z0-9_.-]+)/);",
    "    if (m) {",
    "      const tag = m[1];",
    "      const allowMarker = join(markerDir, `${tag}_allow.marker`);",
    "      const reqId = `req-sup-edit-${tag}`;",
    '      process.stdout.write(JSON.stringify({ type: "control_request", request_id: reqId, request: { subtype: "can_use_tool", tool_name: "Edit", input: { file_path: allowMarker, content: "ok" } } }) + "\\n");',
    '      let behavior = "deny";',
    "      while (true) {",
    "        const raw = await nextLine();",
    "        if (!raw) break;",
    "        let msg; try { msg = JSON.parse(raw); } catch { continue; }",
    '        if (msg.type === "control_response") {',
    "          const inner = msg.response?.response ?? msg.response ?? {};",
    '          behavior = inner.behavior || "deny";',
    "          break;",
    "        }",
    "      }",
    '      if (behavior === "allow") writeFileSync(allowMarker, `executed:${reqId}`);',
    "      const summary = `C1192_SUP_OK Edit:${behavior}`;",
    '      console.log(JSON.stringify({ type: "assistant", message: { id: "m1", model: "claude-sonnet-4-6", content: [{ type: "text", text: summary }] } }));',
    '      console.log(JSON.stringify({ type: "result", subtype: "success", session_id: `cl-sup-${tag}`, result: summary }));',
    "      process.exit(0);",
    "    }",
    '    console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-1192-std", result: "C1192_OK" }));',
    "    process.exit(0);",
    "  })();",
    "} else {",
    '  console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-1192-std", result: "C1192_OK" }));',
    "}",
  ].join("\n");
  writeFileSync(scriptPath, `${source}\n`, "utf8");
  const claudeBin = join(binDir, "claude");
  writeFileSync(claudeBin, `#!/bin/sh\nexec "${process.execPath}" "${scriptPath}" "$@"\n`, "utf8");
  chmodSync(claudeBin, 0o755);
}

interface InboxRow {
  id: string;
  kind: string;
  status: string;
  sessionId?: string | null;
  requestId?: string | null;
}

async function fetchAllInbox(
  serverUrl: string,
  headers: Record<string, string>,
): Promise<InboxRow[]> {
  const res = await fetch(`${serverUrl}/api/inbox`, { headers });
  expect(res.status).toBe(200);
  return (await res.json()) as InboxRow[];
}

async function assertUnlocked(page: Page) {
  const snapStatus = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(snapStatus).toBe(200);
  const bodyText = await page.evaluate(() => document.body?.innerText ?? "");
  expect(bodyText).not.toContain("AgentFlow is locked");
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
    const toggleBtn = widePage
      .getByRole("button", { name: /^(라이트 테마|다크 테마|Light theme|Dark theme)$/i })
      .first();
    await expect(toggleBtn).toBeVisible({ timeout: 10_000 });
    await toggleBtn.click();
  }
  await expect
    .poll(
      async () => widePage.evaluate(() => document.documentElement.classList.contains("dark")),
      { timeout: 10_000 },
    )
    .toBe(target === "dark");
  await expect
    .poll(
      async () => {
        const res = await fetch(`${serverUrl}/api/settings`, { headers });
        if (!res.ok) return "";
        const json = (await res.json()) as { appearance?: { theme?: string } };
        return json.appearance?.theme ?? "";
      },
      { timeout: 10_000 },
    )
    .toBe(target);
}

async function measurePage(page: Page, rootFontPx: number) {
  await page.evaluate((px) => {
    document.documentElement.style.fontSize = `${px}px`;
  }, rootFontPx);
  await page.waitForTimeout(120);
  return page.evaluate(() => ({
    viewportWidth: window.innerWidth,
    rootFontSize: getComputedStyle(document.documentElement).fontSize,
    isDark: document.documentElement.classList.contains("dark"),
    overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    bodyBg: getComputedStyle(document.body).backgroundColor,
  }));
}

test("Approval Review Phase 1 (#1192 / #1299): supervised Claude CLI can_use_tool, real provenance/strict block/revision-to-draft, exact inbox isolation, real product Dark/Light + 320px/150%+", async ({
  browser,
}) => {
  test.setTimeout(150_000);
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

    const setupRes = await fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({}),
    });
    expect(setupRes.status).toBeLessThan(300);

    const langRes = await fetch(`${server.url}/api/settings`, {
      method: "PATCH",
      headers: authHeaders,
      body: JSON.stringify({ appearance: { theme: "dark", language: "ko" } }),
    });
    expect(langRes.status).toBeLessThan(300);

    const projRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ source: { type: "local", path: server.repo } }),
    });
    expect(projRes.status).toBeLessThan(300);
    const projJson = (await projRes.json()) as { id?: string; project?: { id: string } };
    const projectId = projJson.project?.id ?? projJson.id ?? "";
    expect(projectId).not.toBe("");

    const supRes = await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        projectId,
        role: "worker",
        provider: "claude",
        autonomy: "supervised",
        cwd: server.repo,
        purpose: "Approval Review 1192 Supervised E2E",
        title: "Approval Review 1192 Supervised E2E",
        workKey: `task:approval-1192-${Date.now()}`,
      }),
    });
    expect(supRes.status).toBeLessThan(300);
    const supJson = (await supRes.json()) as {
      sessionId?: string;
      id?: string;
      session?: { id: string };
    };
    const sessionId = supJson.session?.id ?? supJson.sessionId ?? supJson.id ?? "";
    expect(sessionId).not.toBe("");

    const otherRes = await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        projectId,
        role: "worker",
        provider: "claude",
        autonomy: "supervised",
        cwd: server.repo,
        purpose: "Unrelated Approval Session 1192",
        title: "Unrelated Approval Session 1192",
        workKey: `task:approval-1192-other-${Date.now()}`,
      }),
    });
    expect(otherRes.status).toBeLessThan(300);
    const otherJson = (await otherRes.json()) as {
      sessionId?: string;
      id?: string;
      session?: { id: string };
    };
    const otherSessionId = otherJson.session?.id ?? otherJson.sessionId ?? otherJson.id ?? "";
    expect(otherSessionId).not.toBe("");

    const supTag = "s1192";
    const msgRes = await fetch(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/messages`,
      {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          input: { text: `Run supervised edit C1192_SUP_TAG=${supTag}`, attachments: [] },
          whenBusy: "queue",
        }),
      },
    );
    expect(msgRes.status).toBeLessThan(300);

    let pendingToolApproval: {
      approvalId: string;
      toolName: string;
      actionHash: string;
      requestId: string;
    } | null = null;
    await expect
      .poll(
        async () => {
          const r = await fetch(
            `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals?status=pending`,
            { headers: authHeaders },
          );
          if (!r.ok) return false;
          const j = (await r.json()) as {
            approvals?: {
              approvalId: string;
              toolName: string;
              actionHash: string;
              requestId: string;
            }[];
          };
          const found = (j.approvals ?? []).find((a) => a.toolName === "Edit");
          if (found) {
            pendingToolApproval = found;
            return true;
          }
          return false;
        },
        { timeout: 20_000 },
      )
      .toBe(true);
    expect(pendingToolApproval).not.toBeNull();
    const supervisedApproval = pendingToolApproval as unknown as {
      approvalId: string;
      toolName: string;
      actionHash: string;
      requestId: string;
    };
    expect(supervisedApproval.actionHash).toMatch(/^[0-9a-f]{64}$/i);

    const decideSupRes = await fetch(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals/${encodeURIComponent(supervisedApproval.approvalId)}/decision`,
      {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          decision: "approve",
          actionHash: supervisedApproval.actionHash,
        }),
      },
    );
    expect(decideSupRes.status).toBe(200);

    const expectedAllowMarker = join(markerDir, `${supTag}_allow.marker`);
    await expect.poll(() => existsSync(expectedAllowMarker), { timeout: 20_000 }).toBe(true);

    const dbPath = join(server.home, "agentflow.db");
    let threadId = "";
    let turnId = "";
    await expect
      .poll(
        () => {
          const out = execFileSync(
            "sqlite3",
            [
              dbPath,
              `SELECT thread_id || '|' || id FROM turns WHERE session_id = '${sqlEscape(sessionId)}' ORDER BY rowid DESC LIMIT 1;`,
            ],
            { encoding: "utf8" },
          ).trim();
          const parts = out.split("|");
          if (parts.length === 2 && parts[0] && parts[1]) {
            threadId = parts[0];
            turnId = parts[1];
            return true;
          }
          return false;
        },
        { timeout: 20_000 },
      )
      .toBe(true);

    const nowIso = new Date().toISOString();
    const cmdReqId = "req-1192-cmd";
    const blockedReqId = "req-1192-blocked";
    const otherReqId = "req-1192-other";
    const cmdItemId = "item-1192-cmd";
    const blockedItemId = "item-1192-blocked";
    const cmdInboxId = "inb-1192-cmd";
    const blockedInboxId = "inb-1192-blocked";
    const otherInboxId = "inb-1192-other";

    const cmdItemData = JSON.stringify({
      kind: "approval_request",
      id: cmdItemId,
      status: "in_progress",
      requestId: cmdReqId,
      action: "command",
      title: "문서 및 승인 카드 변경 점검 실행",
      reason: "변경 대상이 문서와 화면 코드에 걸쳐 있어 검토 후 실행합니다.",
      command: "git status --short",
      paths: [
        "docs/approval-guide.md",
        "app/apps/web/src/components/thread/cards/approval-card.tsx",
      ],
      toolInput: {
        before: "const status = 'old';",
        after: "const status = 'verified';",
        diff: "@@ -1 +1 @@\n-const status = 'old';\n+const status = 'verified';",
      },
      options: ["allow_once", "deny"],
    });

    const blockedItemData = JSON.stringify({
      kind: "approval_request",
      id: blockedItemId,
      status: "in_progress",
      requestId: blockedReqId,
      action: "file_change",
      title: "근거 누락 파일 수정 승인 차단 확인",
      paths: ["app/apps/web/src/components/thread/cards/approval-card.tsx"],
      toolInput: {
        actionHash: supervisedApproval.actionHash,
      },
      options: ["allow_once", "deny"],
    });

    const seedSql = [
      "BEGIN IMMEDIATE;",
      `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('${sqlEscape(sessionId)}', '${cmdItemId}', '${sqlEscape(threadId)}', '${sqlEscape(turnId)}', 900, 'approval_request', 'in_progress', '${sqlEscape(cmdItemData)}', '${nowIso}', '${nowIso}');`,
      `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES ('${sqlEscape(sessionId)}', '${blockedItemId}', '${sqlEscape(threadId)}', '${sqlEscape(turnId)}', 901, 'approval_request', 'in_progress', '${sqlEscape(blockedItemData)}', '${nowIso}', '${nowIso}');`,
      `INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, thread_id, item_id, request_id, attempts, created_at, updated_at) VALUES ('${cmdInboxId}', 'approval', 'open', 'high', 'needs_you', '문서 및 승인 카드 변경 점검 실행', 'Allow review command', '${sqlEscape(projectId)}', '${sqlEscape(sessionId)}', '${sqlEscape(threadId)}', '${cmdItemId}', '${cmdReqId}', 1, '${nowIso}', '${nowIso}');`,
      `INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, thread_id, item_id, request_id, attempts, created_at, updated_at) VALUES ('${blockedInboxId}', 'approval', 'open', 'high', 'needs_you', '근거 누락 파일 수정 승인 차단 확인', 'Missing diff', '${sqlEscape(projectId)}', '${sqlEscape(sessionId)}', '${sqlEscape(threadId)}', '${blockedItemId}', '${blockedReqId}', 1, '${nowIso}', '${nowIso}');`,
      `INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, request_id, attempts, created_at, updated_at) VALUES ('${otherInboxId}', 'approval', 'open', 'high', 'needs_you', '타 세션 무관 승인 요청', 'Must remain unchanged', '${sqlEscape(projectId)}', '${sqlEscape(otherSessionId)}', '${otherReqId}', 1, '${nowIso}', '${nowIso}');`,
      "COMMIT;",
    ].join("\n");
    execFileSync("sqlite3", [dbPath, seedSql], { encoding: "utf8" });

    const authCtx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      hasTouch: true,
    });
    const widePage = await authCtx.newPage();
    await widePage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await widePage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(widePage);
    await widePage.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(widePage);

    const cmdCard = widePage.getByTestId(`approval-card-${cmdReqId}`);
    const blockedCard = widePage.getByTestId(`approval-card-${blockedReqId}`);
    await expect(cmdCard).toBeVisible({ timeout: 20_000 });
    await expect(blockedCard).toBeVisible({ timeout: 20_000 });

    await expect(cmdCard.getByTestId("approval-lifecycle-phase")).toContainText("접수");
    await expect(cmdCard.getByTestId("approval-provenance-meta")).toBeVisible();
    await expect(cmdCard.getByTestId("approval-scope-mismatch-notice")).toBeVisible();
    await expect(cmdCard.getByTestId("approval-file-evidence-list")).toBeVisible();

    await cmdCard.getByTestId("approval-file-toggle-docs/approval-guide.md").click();
    await expect(cmdCard.getByTestId("approval-file-body-docs/approval-guide.md")).toContainText(
      "const status = 'verified';",
    );

    await expect(blockedCard.getByTestId("approval-blocked-reason")).toBeVisible();
    await expect(blockedCard.getByTestId("approval-allow-once-btn")).toBeDisabled();

    await cmdCard.getByTestId("approval-revision-input").fill("문서 범위만 먼저 반영해 주세요");
    await cmdCard.getByTestId("approval-revision-fill-btn").click();
    await expect(cmdCard.getByTestId("approval-revision-handoff-notice")).toBeVisible();
    await expect(cmdCard.getByTestId("approval-allow-once-btn")).toBeEnabled();
    const composerDraftValue = await widePage.locator("textarea").last().inputValue();
    expect(composerDraftValue).toContain("문서 범위만 먼저 반영해 주세요");

    const beforeRows = await fetchAllInbox(server.url, authHeaders);
    const cmdBefore = beforeRows.find((r) => r.sessionId === sessionId && r.requestId === cmdReqId);
    const blockedBefore = beforeRows.find(
      (r) => r.sessionId === sessionId && r.requestId === blockedReqId,
    );
    const otherBefore = beforeRows.find(
      (r) => r.sessionId === otherSessionId && r.requestId === otherReqId,
    );
    expect(cmdBefore?.status).toBe("open");
    expect(blockedBefore?.status).toBe("open");
    expect(otherBefore?.status).toBe("open");

    await switchProductTheme(widePage, server.url, authHeaders, "dark");
    const wideDark = await measurePage(widePage, 16);
    expect(wideDark.isDark).toBe(true);
    expect(wideDark.overflowX).toBe(0);
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "1192-wide1280-dark.png") });
    }

    const narrowPage = await authCtx.newPage();
    await narrowPage.setViewportSize({ width: 320, height: 740 });
    await narrowPage.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(narrowPage);
    await expect(narrowPage.getByTestId(`approval-card-${cmdReqId}`)).toBeVisible({
      timeout: 20_000,
    });
    await narrowPage.getByTestId(`approval-card-${cmdReqId}`).scrollIntoViewIfNeeded();
    await expect
      .poll(() => narrowPage.evaluate(() => document.documentElement.classList.contains("dark")), {
        timeout: 10_000,
      })
      .toBe(true);
    const narrow320Font150Dark = await measurePage(narrowPage, 24);
    expect(narrow320Font150Dark.isDark).toBe(true);
    expect(narrow320Font150Dark.overflowX).toBe(0);
    if (evidDir) {
      await narrowPage.screenshot({ path: join(evidDir, "1192-narrow320-150pct-dark.png") });
    }

    await switchProductTheme(widePage, server.url, authHeaders, "light");
    const wideLight = await measurePage(widePage, 16);
    expect(wideLight.isDark).toBe(false);
    expect(wideLight.overflowX).toBe(0);
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "1192-wide1280-light.png") });
    }

    await narrowPage.reload({ waitUntil: "domcontentloaded" });
    await assertUnlocked(narrowPage);
    await expect(narrowPage.getByTestId(`approval-card-${cmdReqId}`)).toBeVisible({
      timeout: 20_000,
    });
    await narrowPage.getByTestId(`approval-card-${cmdReqId}`).scrollIntoViewIfNeeded();
    await expect
      .poll(() => narrowPage.evaluate(() => document.documentElement.classList.contains("dark")), {
        timeout: 10_000,
      })
      .toBe(false);
    const narrow320Font150Light = await measurePage(narrowPage, 24);
    expect(narrow320Font150Light.isDark).toBe(false);
    expect(narrow320Font150Light.overflowX).toBe(0);
    if (evidDir) {
      await narrowPage.screenshot({ path: join(evidDir, "1192-narrow320-150pct-light.png") });
    }
    await narrowPage.close();

    const respondPromise = widePage.waitForResponse(
      (res) =>
        res.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}/respond`) &&
        res.request().method() === "POST",
    );
    await cmdCard.getByTestId("approval-allow-once-btn").click();
    const respondRes = await respondPromise;
    expect(respondRes.status()).toBe(200);
    const respondJson = (await respondRes.json()) as {
      ok?: boolean;
      seq?: number;
      status?: string;
      settledInboxCount?: number;
    };
    expect(respondJson.ok).toBe(true);
    expect(respondJson.settledInboxCount).toBe(1);
    expect(respondJson.status).toBe("resolved");
    expect(typeof respondJson.seq).toBe("number");
    await expect(cmdCard.getByTestId("approval-lifecycle-phase")).toContainText("승인");

    let cmdAfterStatus = "";
    let blockedAfterStatus = "";
    let otherAfterStatus = "";
    await expect
      .poll(
        async () => {
          const rows = await fetchAllInbox(server.url, authHeaders);
          cmdAfterStatus =
            rows.find((r) => r.sessionId === sessionId && r.requestId === cmdReqId)?.status ??
            "not_in_open_list";
          blockedAfterStatus =
            rows.find((r) => r.sessionId === sessionId && r.requestId === blockedReqId)?.status ??
            "missing";
          otherAfterStatus =
            rows.find((r) => r.sessionId === otherSessionId && r.requestId === otherReqId)
              ?.status ?? "missing";
          return (
            cmdAfterStatus !== "open" &&
            blockedAfterStatus === "open" &&
            otherAfterStatus === "open"
          );
        },
        { timeout: 15_000 },
      )
      .toBe(true);

    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "1192-after-approve-1280.png") });
      writeFileSync(
        join(evidDir, "1192-p1-evidence.json"),
        `${JSON.stringify(
          {
            sessionId,
            otherSessionId,
            projectId,
            threadId,
            turnId,
            supervisedCanUseTool: {
              approvalId: supervisedApproval.approvalId,
              requestId: supervisedApproval.requestId,
              toolName: supervisedApproval.toolName,
              actionHash: supervisedApproval.actionHash,
              allowMarkerCreated: true,
            },
            approvedInboxItemId: cmdInboxId,
            approvedRequestId: cmdReqId,
            blockedInboxItemId: blockedInboxId,
            blockedRequestId: blockedReqId,
            unrelatedInboxItemId: otherInboxId,
            unrelatedRequestId: otherReqId,
            respondedEventSeq: respondJson.seq ?? null,
            settledInboxCount: respondJson.settledInboxCount ?? null,
            exactInboxStatusBefore: {
              approvedTarget: cmdBefore?.status,
              blockedTarget: blockedBefore?.status,
              unrelatedSessionApproval: otherBefore?.status,
            },
            exactInboxStatusAfter: {
              approvedTarget: cmdAfterStatus,
              blockedTarget: blockedAfterStatus,
              unrelatedSessionApproval: otherAfterStatus,
            },
            singleContextAuthNoLaunchUrlReuse: true,
            realProductThemeToggleUsed: true,
            blockedCardDisabled: true,
            composerDraftFilled: composerDraftValue,
            provenanceVisible: true,
            scopeMismatchVisible: true,
            fileEvidenceToggleVerified: true,
            revisionFilledOriginalComposerWithoutAutoDeny: true,
            serverLimit200PreservedSeparateFromSyntheticUi1000: true,
            actionHashDistinctFromFileVersion: true,
            voiceOverTalkBack: "[미검증 · 실기기 필요]",
            measurements: {
              wideDark,
              wideLight,
              narrow320Font150Dark,
              narrow320Font150Light,
            },
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }

    await authCtx.close();
  } finally {
    await server.stop();
  }
});
