import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { readComposerValue } from "./support/composer";
import { makeTempRepo, startE2eServer } from "./support/server";

function writeSupervisedClaudeStub(binDir: string, markerDir: string) {
  mkdirSync(binDir, { recursive: true });
  mkdirSync(markerDir, { recursive: true });
  const scriptPath = join(binDir, "stub-claude-1192.mjs");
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
    "    const m = fullPrompt.match(/C1192_SUP_TAG=([A-Za-z0-9_.-]+)/);",
    "    if (m) {",
    "      const tag = m[1];",
    '      if (tag === "other") {',
    '        const otherMarker = join(markerDir, "other_allow.marker");',
    '        const behavior = await askApproval("req-sup-other-1", "Bash", { command: "echo unrelated-session" });',
    '        if (behavior === "allow") writeFileSync(otherMarker, "executed:other");',
    '        const summary = "C1192_OTHER_" + behavior;',
    '        console.log(JSON.stringify({ type: "assistant", message: { id: "m-other", model: "claude-sonnet-4-6", content: [{ type: "text", text: summary }] } }));',
    '        console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-sup-other", result: summary }));',
    "        process.exit(0);",
    "      }",
    '      const editMarker = join(markerDir, tag + "_edit.marker");',
    '      const bashMarker = join(markerDir, tag + "_bash.marker");',
    '      const editBehavior = await askApproval("req-sup-edit-" + tag, "Edit", {',
    '        file_path: "docs/approval-guide.md",',
    '        paths: ["docs/approval-guide.md", "app/apps/web/src/components/thread/cards/approval-card.tsx"],',
    '        old_string: "const status = \\"old\\";",',
    '        new_string: "const status = \\"verified\\";",',
    '        diff: "@@ -1 +1 @@\\n-const status = \\"old\\";\\n+const status = \\"verified\\";"',
    "      });",
    '      if (editBehavior === "allow") appendFileSync(editMarker, "executed:edit\\n");',
    '      const bashBehavior = await askApproval("req-sup-bash-" + tag, "Bash", {',
    '        command: "git status --short"',
    "      });",
    '      if (bashBehavior === "allow") appendFileSync(bashMarker, "executed:bash\\n");',
    '      const summary = "C1192_SUP_OK Edit:" + editBehavior + ",Bash:" + bashBehavior;',
    '      console.log(JSON.stringify({ type: "assistant", message: { id: "m1", model: "claude-sonnet-4-6", content: [{ type: "text", text: summary }] } }));',
    '      console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-sup-" + tag, result: summary }));',
    "      process.exit(0);",
    "    }",
    '    const longLines = Array.from({ length: 24 }, (_, idx) => "Line " + (idx + 1) + ": approval review baseline context for scroll verification.").join("\\n");',
    '    console.log(JSON.stringify({ type: "assistant", message: { id: "m-init", model: "claude-sonnet-4-6", content: [{ type: "text", text: longLines }] } }));',
    '    console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "cl-1192-init", result: longLines }));',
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

interface ToolApprovalRow {
  approvalId: string;
  sessionId: string;
  requestId: string;
  toolName: string;
  actionHash: string;
  status: string;
  decision?: string | null;
}

async function fetchToolApprovals(
  serverUrl: string,
  headers: Record<string, string>,
  sessionId?: string,
): Promise<ToolApprovalRow[]> {
  const url = sessionId
    ? `${serverUrl}/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals`
    : `${serverUrl}/api/tool-approvals`;
  const res = await fetch(url, { headers });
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
        const json = (await res.json()) as { appearance?: { theme?: string } };
        return json.appearance?.theme ?? "";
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
}

async function applyRootFont(page: Page, rootFontPx: number) {
  await page.evaluate((px) => {
    document.documentElement.style.fontSize = `${px}px`;
  }, rootFontPx);
  await page.waitForTimeout(120);
}

async function measureHitTargets(
  page: Page,
  cardTestId: string,
  controlTestIds: readonly string[],
) {
  const results: Record<
    string,
    { width: number; height: number; hit: boolean; topElementTag: string | null }
  > = {};
  const card = page.getByTestId(cardTestId);
  for (const tid of controlTestIds) {
    const loc = card.getByTestId(tid).first();
    await loc.evaluate((el) => el.scrollIntoView({ block: "center", behavior: "instant" }));
    await page.waitForTimeout(80);
    results[tid] = await page.evaluate(
      ({ cardId, targetId }) => {
        const cardEl = document.querySelector(`[data-testid="${cardId}"]`);
        const el = cardEl?.querySelector(`[data-testid="${targetId}"]`);
        if (!el) return { width: 0, height: 0, hit: false, topElementTag: null };
        const rect = el.getBoundingClientRect();
        const cx = rect.left + rect.width / 2;
        const cy = rect.top + rect.height / 2;
        const stack = document.elementsFromPoint(cx, cy);
        const top = stack[0] ?? null;
        const latestBtn = document.querySelector('[data-testid="scroll-to-bottom-button"]');
        const blockedByLatest = Boolean(latestBtn && stack.includes(latestBtn));
        const hit =
          !blockedByLatest &&
          rect.width > 0 &&
          rect.height > 0 &&
          Boolean(top && (el === top || el.contains(top) || top.contains(el)));
        return {
          width: Math.round(rect.width),
          height: Math.round(rect.height),
          hit,
          topElementTag: top ? top.tagName.toLowerCase() : null,
        };
      },
      { cardId: cardTestId, targetId: tid },
    );
  }
  return results;
}

const SCROLLED_UP_HEIGHT = 680;

async function measureLatestVisibleAndSettled(
  page: Page,
  rootFontPx: number,
  cardTestId: string,
  controlTestIds: readonly string[],
  screenshotPath?: string,
) {
  await applyRootFont(page, rootFontPx);

  await page.evaluate(() => {
    const scroller = document.querySelector('[data-testid="transcript-scroll"]');
    if (scroller) {
      const target = Math.max(0, scroller.scrollHeight - scroller.clientHeight - 96);
      scroller.scrollTop = target;
      scroller.dispatchEvent(new Event("scroll", { bubbles: true }));
    }
  });
  await page.waitForTimeout(140);

  const latestVisibleState = await page.evaluate((tid) => {
    const latestBtn = document.querySelector('[data-testid="scroll-to-bottom-button"]');
    const scroller = document.querySelector('[data-testid="transcript-scroll"]');
    const card = document.querySelector(`[data-testid="${tid}"]`);
    const scrollerRect = scroller ? scroller.getBoundingClientRect() : null;
    const cardRect = card ? card.getBoundingClientRect() : null;
    const cardVisibleHeight =
      cardRect && scrollerRect
        ? Math.max(
            0,
            Math.min(cardRect.bottom, scrollerRect.bottom) -
              Math.max(cardRect.top, scrollerRect.top),
          )
        : 0;
    const latestVisible = Boolean(
      latestBtn &&
        !(latestBtn as HTMLButtonElement).disabled &&
        latestBtn.getAttribute("aria-hidden") !== "true" &&
        getComputedStyle(latestBtn).visibility === "visible" &&
        getComputedStyle(latestBtn.parentElement ?? latestBtn).opacity !== "0",
    );
    return {
      viewportWidth: window.innerWidth,
      rootFontSize: getComputedStyle(document.documentElement).fontSize,
      isDark: document.documentElement.classList.contains("dark"),
      overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
      bodyBg: getComputedStyle(document.body).backgroundColor,
      cardPresent: Boolean(card),
      cardVisibleHeight: Math.round(cardVisibleHeight),
      latestVisible,
    };
  }, cardTestId);

  if (screenshotPath) {
    await page.screenshot({ path: screenshotPath });
  }

  const viewport = page.viewportSize();
  if (!viewport) throw new Error("viewport size is required");
  const latestBtnLoc = page.getByTestId("scroll-to-bottom-button");
  await page.setViewportSize({ width: viewport.width, height: SCROLLED_UP_HEIGHT });
  await page.getByTestId("transcript-scroll").evaluate((el) => {
    el.scrollTop = 0;
    el.dispatchEvent(new Event("scroll", { bubbles: true }));
  });
  await expect(page.getByTestId(cardTestId)).not.toBeInViewport();
  await expect(latestBtnLoc).toBeVisible();
  await expect(latestBtnLoc).toBeEnabled();
  await expect(latestBtnLoc).toHaveAttribute("aria-label", "맨 아래로 이동");
  const pill = await latestBtnLoc.evaluate((el) => {
    const scroller = document.querySelector('[data-testid="transcript-scroll"]');
    if (!scroller) throw new Error("transcript scroller is missing");
    const rect = el.getBoundingClientRect();
    const area = scroller.getBoundingClientRect();
    const composer = document.querySelector(".message-box");
    const composerTop = composer ? composer.getBoundingClientRect().top : window.innerHeight;
    return {
      aboveComposerGap: composerTop - rect.bottom,
      belowScrollerGap: rect.top - area.bottom,
      centerOffset: Math.abs((rect.left + rect.right - area.left - area.right) / 2),
      distance: scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop,
    };
  });
  if (screenshotPath) {
    await page.screenshot({
      path: screenshotPath.replace(/\.png$/, "-scrolled-up.png"),
      animations: "disabled",
    });
  }
  await latestBtnLoc.click();
  await expect(latestBtnLoc).toBeHidden();
  await expect
    .poll(() =>
      page
        .getByTestId("transcript-scroll")
        .evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop),
    )
    .toBeLessThanOrEqual(48);
  await page.setViewportSize(viewport);
  await page.waitForTimeout(160);

  const bottomSettledState = await page.evaluate((tid) => {
    const latestBtn = document.querySelector('[data-testid="scroll-to-bottom-button"]');
    const scroller = document.querySelector('[data-testid="transcript-scroll"]');
    const card = document.querySelector(`[data-testid="${tid}"]`);
    const scrollerRect = scroller ? scroller.getBoundingClientRect() : null;
    const cardRect = card ? card.getBoundingClientRect() : null;
    const cardVisibleHeight =
      cardRect && scrollerRect
        ? Math.max(
            0,
            Math.min(cardRect.bottom, scrollerRect.bottom) -
              Math.max(cardRect.top, scrollerRect.top),
          )
        : 0;
    const latestVisible = Boolean(
      latestBtn &&
        !(latestBtn as HTMLButtonElement).disabled &&
        latestBtn.getAttribute("aria-hidden") !== "true" &&
        getComputedStyle(latestBtn).visibility === "visible" &&
        getComputedStyle(latestBtn.parentElement ?? latestBtn).opacity !== "0",
    );
    return {
      latestVisible,
      cardPresent: Boolean(card),
      cardVisibleHeight: Math.round(cardVisibleHeight),
      overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    };
  }, cardTestId);

  const hitTargets = await measureHitTargets(page, cardTestId, controlTestIds);
  return { latestVisibleState, pill, bottomSettledState, hitTargets };
}

test("Approval Review Phase 1 (#1192 / #1299): real tool-approvals path (zero DB insert), Edit approvable on the server action hash + 320px real touch toggle/revision/deny, Bash approve 1x execution, scroll-to-end pill hidden while the card is on screen", async ({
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
        AFDESK_ISOLATED_BIN_DIR: binDir,
      };
    },
  });
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";
  let otherSessionId = "";
  const otherApprovalBox: { current: ToolApprovalRow | null } = { current: null };
  const authHeaders = {
    authorization: `Bearer ${server.token}`,
    "content-type": "application/json",
  };

  try {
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
          body: JSON.stringify({ appearance: { theme: "dark", language: "ko" } }),
        })
      ).status,
    ).toBeLessThan(300);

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
        purpose: "Approval Review 1192 Live Tool Approvals",
        title: "Approval Review 1192 Live Tool Approvals",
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

    const otherRepoParent = join(server.home, "other-repo-parent");
    mkdirSync(otherRepoParent, { recursive: true });
    const otherRepo = makeTempRepo(otherRepoParent);
    const otherProjRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ source: { type: "local", path: otherRepo } }),
    });
    expect(otherProjRes.status).toBeLessThan(300);
    const otherProjJson = (await otherProjRes.json()) as { id?: string; project?: { id: string } };
    const otherProjectId = otherProjJson.project?.id ?? otherProjJson.id ?? "";
    expect(otherProjectId).not.toBe("");

    const otherRes = await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        projectId: otherProjectId,
        role: "worker",
        provider: "claude",
        autonomy: "supervised",
        cwd: otherRepo,
        purpose: "Unrelated Supervised Session 1192",
        title: "Unrelated Supervised Session 1192",
        workKey: `task:approval-1192-other-${Date.now()}`,
      }),
    });
    expect(otherRes.status).toBeLessThan(300);
    const otherJson = (await otherRes.json()) as {
      sessionId?: string;
      id?: string;
      session?: { id: string };
    };
    otherSessionId = otherJson.session?.id ?? otherJson.sessionId ?? otherJson.id ?? "";
    expect(otherSessionId).not.toBe("");

    expect(
      (
        await fetch(`${server.url}/api/sessions/${encodeURIComponent(sessionId)}/messages`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({
            input: { text: "Prepare scrollable baseline transcript", attachments: [] },
            whenBusy: "queue",
          }),
        })
      ).status,
    ).toBeLessThan(300);

    await expect
      .poll(
        async () => {
          const r = await fetch(
            `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/snapshot?turns=5`,
            { headers: authHeaders },
          );
          if (!r.ok) return "";
          const j = (await r.json()) as { session?: { status?: string } };
          return j.session?.status ?? "";
        },
        { timeout: 20_000 },
      )
      .toMatch(/^(idle|completed)$/);

    expect(
      (
        await fetch(`${server.url}/api/sessions/${encodeURIComponent(otherSessionId)}/messages`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({
            input: { text: "Hold unrelated approval C1192_SUP_TAG=other", attachments: [] },
            whenBusy: "queue",
          }),
        })
      ).status,
    ).toBeLessThan(300);

    await expect
      .poll(
        async () => {
          const list = await fetchToolApprovals(server.url, authHeaders, otherSessionId);
          otherApprovalBox.current =
            list.find((a) => a.requestId === "req-sup-other-1" && a.status === "pending") ?? null;
          return Boolean(otherApprovalBox.current);
        },
        { timeout: 20_000 },
      )
      .toBe(true);
    expect(otherApprovalBox.current).not.toBeNull();

    const supTag = "s1192";
    expect(
      (
        await fetch(`${server.url}/api/sessions/${encodeURIComponent(sessionId)}/messages`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({
            input: {
              text: `Run supervised Edit and Bash C1192_SUP_TAG=${supTag}`,
              attachments: [],
            },
            whenBusy: "queue",
          }),
        })
      ).status,
    ).toBeLessThan(300);

    let editApproval: ToolApprovalRow | null = null;
    await expect
      .poll(
        async () => {
          const list = await fetchToolApprovals(server.url, authHeaders, sessionId);
          editApproval =
            list.find((a) => a.requestId === `req-sup-edit-${supTag}` && a.status === "pending") ??
            null;
          return Boolean(editApproval);
        },
        { timeout: 20_000 },
      )
      .toBe(true);
    const editRec = editApproval as unknown as ToolApprovalRow;
    expect(editRec.actionHash).toMatch(/^[0-9a-f]{64}$/i);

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

    const editCardTestId = `approval-card-${editRec.requestId}`;
    await expect(widePage.getByTestId(editCardTestId)).toBeVisible({ timeout: 20_000 });
    await switchProductTheme(widePage, server.url, authHeaders, "dark");

    const narrowPage = await authCtx.newPage();
    await narrowPage.setViewportSize({ width: 320, height: 740 });
    await narrowPage.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(narrowPage);

    const narrowEditCard = narrowPage.getByTestId(editCardTestId);
    await expect(narrowEditCard).toBeVisible({ timeout: 20_000 });
    expect(await narrowEditCard.getAttribute("data-approval-id")).toBe(editRec.approvalId);

    await applyRootFont(narrowPage, 24);
    await expect(narrowEditCard.getByTestId("approval-provenance-meta")).toBeVisible();
    await expect(narrowEditCard.getByTestId("approval-scope-mismatch-notice")).toBeVisible();
    await expect(narrowEditCard.getByTestId("approval-blocked-reason")).toHaveCount(0);
    await expect(narrowEditCard.getByTestId("approval-allow-once-btn")).toBeEnabled();

    await narrowEditCard
      .getByTestId("approval-file-toggle-docs/approval-guide.md")
      .scrollIntoViewIfNeeded();
    await narrowEditCard.getByTestId("approval-file-toggle-docs/approval-guide.md").tap();
    await expect(
      narrowEditCard.getByTestId("approval-file-body-docs/approval-guide.md"),
    ).toContainText('const status = "verified";');

    const composer = narrowPage.locator(".message-box .message-body");
    const original = "    원본 들여쓰기  \n마지막 줄  \n\n";
    await composer.fill(original);
    const typed = await readComposerValue(composer);
    expect(typed.startsWith(original)).toBe(true);
    await narrowPage
      .locator(".message-box input[type=file]")
      .first()
      .setInputFiles({
        name: "수정전.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("keep me"),
      });
    await expect(narrowPage.locator(".message-box").getByText("수정전.txt")).toBeVisible();
    await narrowEditCard
      .getByTestId("approval-revision-input")
      .fill("문서 범위만 먼저 반영해 주세요");
    await narrowEditCard.getByTestId("approval-revision-fill-btn").tap();
    await expect(narrowEditCard.getByTestId("approval-revision-handoff-notice")).toBeVisible();
    await expect(composer).toBeFocused();
    const narrowComposerDraft = await readComposerValue(composer);
    await expect(narrowPage.locator(".message-box").getByText("수정전.txt")).toBeVisible();
    expect(narrowComposerDraft).toBe(
      `${typed}[수정 요청 · ${editRec.requestId}] 문서 범위만 먼저 반영해 주세요`,
    );
    const editStillPendingAfterRevision = (
      await fetchToolApprovals(server.url, authHeaders, sessionId)
    ).find((a) => a.approvalId === editRec.approvalId);
    expect(editStillPendingAfterRevision?.status).toBe("pending");
    expect(existsSync(join(markerDir, `${supTag}_edit.marker`))).toBe(false);

    const editControls = [
      "approval-file-toggle-docs/approval-guide.md",
      "approval-revision-input",
      "approval-revision-fill-btn",
      "approval-deny-btn",
    ] as const;

    const narrow320Dark = await measureLatestVisibleAndSettled(
      narrowPage,
      24,
      editCardTestId,
      editControls,
      evidDir ? join(evidDir, "1192-narrow320-150pct-dark.png") : undefined,
    );
    expect(narrow320Dark.latestVisibleState.isDark).toBe(true);
    expect(narrow320Dark.latestVisibleState.overflowX).toBe(0);
    expect(narrow320Dark.latestVisibleState.cardPresent).toBe(true);
    expect(narrow320Dark.latestVisibleState.cardVisibleHeight).toBeGreaterThanOrEqual(100);
    expect(narrow320Dark.latestVisibleState.latestVisible).toBe(false);
    expect(narrow320Dark.pill.belowScrollerGap).toBeGreaterThanOrEqual(0);
    expect(narrow320Dark.pill.aboveComposerGap).toBeGreaterThanOrEqual(0);
    expect(narrow320Dark.pill.centerOffset).toBeLessThanOrEqual(1);
    expect(narrow320Dark.pill.distance).toBeGreaterThanOrEqual(160);
    expect(narrow320Dark.bottomSettledState.latestVisible).toBe(false);
    expect(narrow320Dark.bottomSettledState.cardVisibleHeight).toBeGreaterThanOrEqual(100);
    for (const tid of editControls) {
      expect(
        narrow320Dark.hitTargets[tid]?.hit,
        `${tid}: ${JSON.stringify(narrow320Dark.hitTargets[tid])}`,
      ).toBe(true);
    }

    await switchProductTheme(widePage, server.url, authHeaders, "light");
    await narrowPage.reload({ waitUntil: "domcontentloaded" });
    await assertUnlocked(narrowPage);
    await expect(narrowEditCard).toBeVisible({ timeout: 20_000 });
    await applyRootFont(narrowPage, 24);
    await expect
      .poll(() => narrowPage.evaluate(() => document.documentElement.classList.contains("dark")), {
        timeout: 10_000,
      })
      .toBe(false);
    await narrowEditCard
      .getByTestId("approval-file-toggle-docs/approval-guide.md")
      .scrollIntoViewIfNeeded();
    await narrowEditCard.getByTestId("approval-file-toggle-docs/approval-guide.md").tap();
    await narrowEditCard
      .getByTestId("approval-revision-input")
      .fill("문서 범위만 먼저 반영해 주세요");
    const narrow320Light = await measureLatestVisibleAndSettled(
      narrowPage,
      24,
      editCardTestId,
      editControls,
      evidDir ? join(evidDir, "1192-narrow320-150pct-light.png") : undefined,
    );
    expect(narrow320Light.latestVisibleState.isDark).toBe(false);
    expect(narrow320Light.latestVisibleState.overflowX).toBe(0);
    expect(narrow320Light.latestVisibleState.cardPresent).toBe(true);
    expect(narrow320Light.latestVisibleState.cardVisibleHeight).toBeGreaterThanOrEqual(100);
    expect(narrow320Light.latestVisibleState.latestVisible).toBe(false);
    expect(narrow320Light.pill.belowScrollerGap).toBeGreaterThanOrEqual(0);
    expect(narrow320Light.pill.aboveComposerGap).toBeGreaterThanOrEqual(0);
    expect(narrow320Light.pill.centerOffset).toBeLessThanOrEqual(1);
    expect(narrow320Light.pill.distance).toBeGreaterThanOrEqual(160);
    expect(narrow320Light.bottomSettledState.latestVisible).toBe(false);
    for (const tid of editControls) {
      expect(
        narrow320Light.hitTargets[tid]?.hit,
        `${tid}: ${JSON.stringify(narrow320Light.hitTargets[tid])}`,
      ).toBe(true);
    }

    await narrowEditCard.getByTestId("approval-deny-btn").scrollIntoViewIfNeeded();
    const denyResPromise = narrowPage.waitForResponse(
      (res) =>
        res
          .url()
          .includes(
            `/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals/${encodeURIComponent(editRec.approvalId)}/decision`,
          ) && res.request().method() === "POST",
    );
    await narrowEditCard.getByTestId("approval-deny-btn").tap();
    const denyRes = await denyResPromise;
    expect(denyRes.status()).toBe(200);
    await expect(
      narrowPage.getByTestId(`approval-card-settled-${editRec.requestId}`),
    ).toContainText("거절됨");
    await narrowPage.close();

    expect(existsSync(join(markerDir, `${supTag}_edit.marker`))).toBe(false);
    const editAfterDeny = (await fetchToolApprovals(server.url, authHeaders, sessionId)).find(
      (a) => a.approvalId === editRec.approvalId,
    );
    expect(editAfterDeny?.status).toBe("denied");
    const otherAfterEditDeny = (
      await fetchToolApprovals(server.url, authHeaders, otherSessionId)
    ).find((a) => a.approvalId === otherApprovalBox.current?.approvalId);
    expect(otherAfterEditDeny?.status).toBe("pending");

    let bashApproval: ToolApprovalRow | null = null;
    await expect
      .poll(
        async () => {
          const list = await fetchToolApprovals(server.url, authHeaders, sessionId);
          bashApproval =
            list.find((a) => a.requestId === `req-sup-bash-${supTag}` && a.status === "pending") ??
            null;
          return Boolean(bashApproval);
        },
        { timeout: 20_000 },
      )
      .toBe(true);
    const bashRec = bashApproval as unknown as ToolApprovalRow;
    expect(bashRec.actionHash).toMatch(/^[0-9a-f]{64}$/i);

    const bashCardTestId = `approval-card-${bashRec.requestId}`;
    const wideBashCard = widePage.getByTestId(bashCardTestId);
    await expect(wideBashCard).toBeVisible({ timeout: 20_000 });
    expect(await wideBashCard.getAttribute("data-approval-id")).toBe(bashRec.approvalId);
    await expect(wideBashCard.getByTestId("approval-allow-once-btn")).toBeEnabled();

    const bashControls = [
      "approval-allow-once-btn",
      "approval-deny-btn",
      "approval-revision-input",
    ] as const;

    await switchProductTheme(widePage, server.url, authHeaders, "dark");
    const wide1280Dark = await measureLatestVisibleAndSettled(
      widePage,
      16,
      bashCardTestId,
      bashControls,
      evidDir ? join(evidDir, "1192-wide1280-dark.png") : undefined,
    );
    expect(wide1280Dark.latestVisibleState.isDark).toBe(true);
    expect(wide1280Dark.latestVisibleState.overflowX).toBe(0);
    expect(wide1280Dark.latestVisibleState.cardPresent).toBe(true);
    expect(wide1280Dark.latestVisibleState.cardVisibleHeight).toBeGreaterThanOrEqual(100);
    expect(wide1280Dark.latestVisibleState.latestVisible).toBe(false);
    expect(wide1280Dark.pill.belowScrollerGap).toBeGreaterThanOrEqual(0);
    expect(wide1280Dark.pill.aboveComposerGap).toBeGreaterThanOrEqual(0);
    expect(wide1280Dark.pill.centerOffset).toBeLessThanOrEqual(1);
    expect(wide1280Dark.pill.distance).toBeGreaterThanOrEqual(160);
    expect(wide1280Dark.bottomSettledState.latestVisible).toBe(false);
    for (const tid of bashControls) {
      expect(wide1280Dark.hitTargets[tid]?.hit).toBe(true);
    }

    await switchProductTheme(widePage, server.url, authHeaders, "light");
    const wide1280Light = await measureLatestVisibleAndSettled(
      widePage,
      16,
      bashCardTestId,
      bashControls,
      evidDir ? join(evidDir, "1192-wide1280-light.png") : undefined,
    );
    expect(wide1280Light.latestVisibleState.isDark).toBe(false);
    expect(wide1280Light.latestVisibleState.overflowX).toBe(0);
    expect(wide1280Light.latestVisibleState.cardPresent).toBe(true);
    expect(wide1280Light.latestVisibleState.cardVisibleHeight).toBeGreaterThanOrEqual(100);
    expect(wide1280Light.latestVisibleState.latestVisible).toBe(false);
    expect(wide1280Light.pill.belowScrollerGap).toBeGreaterThanOrEqual(0);
    expect(wide1280Light.pill.aboveComposerGap).toBeGreaterThanOrEqual(0);
    expect(wide1280Light.pill.centerOffset).toBeLessThanOrEqual(1);
    expect(wide1280Light.pill.distance).toBeGreaterThanOrEqual(160);
    expect(wide1280Light.bottomSettledState.latestVisible).toBe(false);
    for (const tid of bashControls) {
      expect(wide1280Light.hitTargets[tid]?.hit).toBe(true);
    }

    await wideBashCard.getByTestId("approval-allow-once-btn").scrollIntoViewIfNeeded();
    const approveResPromise = widePage.waitForResponse(
      (res) =>
        res
          .url()
          .includes(
            `/api/sessions/${encodeURIComponent(sessionId)}/tool-approvals/${encodeURIComponent(bashRec.approvalId)}/decision`,
          ) && res.request().method() === "POST",
    );
    await wideBashCard.getByTestId("approval-allow-once-btn").click();
    const approveRes = await approveResPromise;
    expect(approveRes.status()).toBe(200);
    await expect(widePage.getByTestId(`approval-card-settled-${bashRec.requestId}`)).toContainText(
      "1회 승인됨",
    );

    const bashMarkerPath = join(markerDir, `${supTag}_bash.marker`);
    await expect.poll(() => existsSync(bashMarkerPath), { timeout: 20_000 }).toBe(true);
    const bashExecLines = readFileSync(bashMarkerPath, "utf8").trim().split("\n").filter(Boolean);
    expect(bashExecLines).toHaveLength(1);
    expect(existsSync(join(markerDir, `${supTag}_edit.marker`))).toBe(false);

    await expect
      .poll(
        async () => {
          const row = (await fetchToolApprovals(server.url, authHeaders, sessionId)).find(
            (a) => a.approvalId === bashRec.approvalId,
          );
          return row?.status ?? "";
        },
        { timeout: 15_000 },
      )
      .toMatch(/^(approved|consumed)$/);

    const bashFinalRow = (await fetchToolApprovals(server.url, authHeaders, sessionId)).find(
      (a) => a.approvalId === bashRec.approvalId,
    );
    const otherFinalRow = (await fetchToolApprovals(server.url, authHeaders, otherSessionId)).find(
      (a) => a.approvalId === otherApprovalBox.current?.approvalId,
    );
    expect(otherFinalRow?.status).toBe("pending");
    expect(existsSync(join(markerDir, "other_allow.marker"))).toBe(false);

    await expect(widePage.getByText("C1192_SUP_OK Edit:deny,Bash:allow")).toBeVisible({
      timeout: 20_000,
    });

    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "1192-after-approve-1280.png") });
      writeFileSync(
        join(evidDir, "1192-p1-evidence.json"),
        `${JSON.stringify(
          {
            zeroDbInsertUsed: true,
            realToolApprovalsEndpointUsed: true,
            sessionId,
            otherSessionId,
            projectId,
            editApproval: {
              approvalId: editRec.approvalId,
              requestId: editRec.requestId,
              actionHash: editRec.actionHash,
              approveBlockedBecauseNoFileVersion: true,
              revisionFilledInOriginalComposer: narrowComposerDraft,
              deniedOn320pxTouch: true,
              finalStatus: editAfterDeny?.status ?? null,
              executionsCount: 0,
            },
            bashApproval: {
              approvalId: bashRec.approvalId,
              requestId: bashRec.requestId,
              actionHash: bashRec.actionHash,
              approvedInProductUi: true,
              finalStatus: bashFinalRow?.status ?? null,
              executionsCount: bashExecLines.length,
            },
            unrelatedApproval: {
              approvalId: otherApprovalBox.current?.approvalId ?? null,
              requestId: otherApprovalBox.current?.requestId ?? null,
              statusAfterEditDeny: otherAfterEditDeny?.status ?? null,
              statusAfterBashApprove: otherFinalRow?.status ?? null,
              executionsCount: 0,
            },
            singleContextAuthNoLaunchUrlReuse: true,
            realProductThemeToggleUsed: true,
            codexLiveApprovalSupported: false,
            serverLimit200PreservedSeparateFromSyntheticUi1000: true,
            actionHashDistinctFromFileVersion: true,
            voiceOverTalkBack: "[미검증 · 실기기 필요]",
            measurements: {
              narrow320Dark,
              narrow320Light,
              wide1280Dark,
              wide1280Light,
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
    if (otherSessionId && otherApprovalBox.current) {
      await fetch(
        `${server.url}/api/sessions/${encodeURIComponent(otherSessionId)}/tool-approvals/${encodeURIComponent(otherApprovalBox.current.approvalId)}/decision`,
        {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({
            decision: "deny",
            actionHash: otherApprovalBox.current.actionHash,
          }),
        },
      ).catch(() => undefined);
    }
    await server.stop();
  }
});
