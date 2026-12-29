import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import {
  assertNoStandaloneComposerContextBetweenModelAndMic,
  assertStablePlusInputToolsMenu,
  openPlusContextDialog,
} from "./support/composer-context-check";
import { type E2eServer, startE2eServer } from "./support/server";

function writeDeterministicUsageStub(base: string, callLogPath: string): string {
  mkdirSync(base, { recursive: true });
  const scriptPath = join(base, "usage-compaction-stub.mjs");
  const scriptSource = `
import { appendFileSync, readFileSync } from "node:fs";
import readline from "node:readline";

const args = process.argv.slice(2);
const versionAsked = args.includes("--version") || args.includes("-v");
const stdin = args[0] === "acp" || versionAsked ? "" : readFileSync(0, "utf8");
const joined = args.join(" ") + "\\n" + stdin;
const callLog = ${JSON.stringify(callLogPath)};

if (!args.includes("--version") && !args.includes("-v")) {
  try {
    appendFileSync(
      callLog,
      JSON.stringify({
        isAcp: args[0] === "acp",
        isCodex: args.includes("exec"),
        hasResume: args.includes("--resume") || args.includes("resume"),
      }) + "\\n",
    );
  } catch {}
}

if (args.includes("--version") || args.includes("-v")) {
  process.stdout.write("1.0.0-stub\\n");
  process.exit(0);
}

function classifyMode(text) {
  if (text.includes("[USAGE:tokens2]")) return "tokens2";
  if (text.includes("[USAGE:tokens]")) return "tokens";
  return "default";
}

if (args[0] === "acp") {
  let currentModel = "gemini-4-neon";
  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
  const send = (obj) => process.stdout.write(JSON.stringify(obj) + "\\n");
  rl.on("line", (rawLine) => {
    const line = rawLine.trim();
    if (!line) return;
    let msg;
    try { msg = JSON.parse(line); } catch { return; }
    const id = msg.id;
    switch (msg.method) {
      case "initialize":
        send({ jsonrpc: "2.0", id, result: { protocolVersion: 1 } });
        break;
      case "session/new":
        send({
          jsonrpc: "2.0",
          id,
          result: {
            sessionId: "e2e-860-agy-sess",
            modes: { availableModes: [{ id: "default" }, { id: "plan" }] },
            models: { currentModelId: currentModel },
          },
        });
        break;
      case "session/load":
      case "session/resume":
        send({ jsonrpc: "2.0", id, result: { sessionId: msg.params?.sessionId ?? "e2e-860-agy-sess" } });
        break;
      case "session/set_mode":
        send({ jsonrpc: "2.0", id, result: { modeId: msg.params?.modeId ?? "default" } });
        break;
      case "session/set_config_option":
        send({ jsonrpc: "2.0", id, result: {} });
        break;
      case "session/set_model":
        if (typeof msg.params?.modelId === "string" && msg.params.modelId) currentModel = msg.params.modelId;
        send({ jsonrpc: "2.0", id, result: {} });
        break;
      case "session/prompt": {
        const mode = classifyMode(JSON.stringify(msg.params ?? {}));
        send({
          jsonrpc: "2.0",
          method: "session/update",
          params: {
            sessionId: msg.params?.sessionId ?? "e2e-860-agy-sess",
            update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "agy ok" } },
          },
        });
        const usage =
          mode === "tokens2"
            ? { inputTokens: 160000, outputTokens: 2000, thoughtTokens: 300, cachedReadTokens: 40000, cachedWriteTokens: 0 }
            : { inputTokens: 120000, outputTokens: 1500, thoughtTokens: 200, cachedReadTokens: 30000, cachedWriteTokens: 0 };
        send({ jsonrpc: "2.0", id, result: { stopReason: "end_turn", usage } });
        break;
      }
      case "session/close":
        send({ jsonrpc: "2.0", id, result: {} });
        process.exit(0);
        break;
      default:
        if (id !== undefined) send({ jsonrpc: "2.0", id, result: {} });
        break;
    }
  });
} else if (args.includes("exec")) {
  const mode = classifyMode(joined);
  process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-860-codex-thread" }) + "\\n");
  process.stdout.write(
    JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text: "codex ok" } }) + "\\n",
  );
  if (mode === "tokens2") {
    process.stdout.write(
      JSON.stringify({
        type: "token_count",
        info: { last_token_usage: { input_tokens: 200000, cached_input_tokens: 40000, output_tokens: 1600 } },
      }) + "\\n",
    );
    process.stdout.write(
      JSON.stringify({
        type: "turn.completed",
        usage: { input_tokens: 200000, cached_input_tokens: 40000, output_tokens: 1600, reasoning_output_tokens: 150 },
      }) + "\\n",
    );
  } else {
    process.stdout.write(
      JSON.stringify({
        type: "token_count",
        info: { last_token_usage: { input_tokens: 150000, cached_input_tokens: 30000, output_tokens: 1200 } },
      }) + "\\n",
    );
    process.stdout.write(
      JSON.stringify({
        type: "turn.completed",
        usage: { input_tokens: 150000, cached_input_tokens: 30000, output_tokens: 1200, reasoning_output_tokens: 100 },
      }) + "\\n",
    );
  }
} else {
  const mode = classifyMode(joined);
  if (mode === "tokens2") {
    process.stdout.write(
      JSON.stringify({
        type: "result",
        subtype: "success",
        is_error: false,
        session_id: "e2e-860-claude-sess",
        result: "claude ok 2",
        total_cost_usd: 0.18,
        usage: { input_tokens: 160000, output_tokens: 1600, cache_read_input_tokens: 40000, cache_creation_input_tokens: 0 },
      }) + "\\n",
    );
  } else {
    process.stdout.write(
      JSON.stringify({
        type: "result",
        subtype: "success",
        is_error: false,
        session_id: "e2e-860-claude-sess",
        result: "claude ok 1",
        total_cost_usd: 0.12,
        usage: { input_tokens: 120000, output_tokens: 1200, cache_read_input_tokens: 30000, cache_creation_input_tokens: 0 },
      }) + "\\n",
    );
  }
}
`;
  writeFileSync(scriptPath, scriptSource, "utf8");
  const binPath = join(base, "usage-compaction-stub");
  const escaped = [process.execPath, scriptPath]
    .map((x) => `'${x.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(binPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return binPath;
}

async function fetchJson<T>(
  baseUrl: string,
  method: string,
  path: string,
  token: string,
  body?: unknown,
): Promise<T> {
  const headers: Record<string, string> = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${baseUrl}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  expect(res.ok, `${method} ${path}: ${res.status}`).toBe(true);
  return (await res.json()) as T;
}

async function waitIdle(baseUrl: string, token: string, sessionId: string) {
  await expect
    .poll(
      async () => {
        const snap = await fetchJson<{ sessions: { id: string; status: string }[] }>(
          baseUrl,
          "GET",
          "/snapshot",
          token,
        );
        return snap.sessions.find((s) => s.id === sessionId)?.status;
      },
      { timeout: 25_000 },
    )
    .toMatch(/^(idle|stopped|failed)$/);
}

function readCalls(path: string): Array<{ hasResume: boolean; isCodex: boolean; isAcp: boolean }> {
  if (!existsSync(path)) return [];
  return readFileSync(path, "utf8")
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
}

async function openDetailsTab(page: Page, isTouch: boolean) {
  const reading = page.getByTestId("context-window-reading").first();
  if (!(await reading.isVisible().catch(() => false))) {
    const moreBtn = page.locator('button[aria-label="더보기"], button[aria-label="More"]').first();
    await expect(moreBtn).toBeVisible();
    if (isTouch) await moreBtn.tap();
    else await moreBtn.click();
    const detailsItem = page
      .locator('[role="menuitem"]')
      .filter({ hasText: /세션 세부 정보|Session details/i })
      .first();
    await expect(detailsItem).toBeVisible();
    if (isTouch) await detailsItem.tap();
    else await detailsItem.click();
  }
  await expect(reading).toBeVisible();
}

async function closeMobileRightSheet(page: Page) {
  const sheet = page.getByTestId("right-sheet");
  const backButton = sheet.getByRole("button", { name: "뒤로" });
  await expect(backButton).toBeVisible();
  await backButton.tap();
  await expect(sheet).toHaveCount(0);
}

test("surfaces visible cumulative tokens on 390px and 1280px, offers compact-now for every provider, and persists compaction override/release across restart", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const tmp = mkdtempSync(join(tmpdir(), "af-860-e2e-"));
  const callLog = join(tmp, "provider-calls.jsonl");
  const server: E2eServer = await startE2eServer({
    env: (base, env) => {
      const stub = writeDeterministicUsageStub(join(base, "stub"), callLog);
      return {
        ...env,
        AFDESK_TEST_PROVIDER_BIN: stub,
        AFDESK_TEST_DISCOVERY_BIN_CLAUDE: stub,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: stub,
        AFDESK_TEST_DISCOVERY_BIN_AGY: stub,
        AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
      };
    },
  });

  try {
    await fetchJson(server.url, "POST", "/setup/complete", server.token, {});
    await fetchJson(server.url, "PATCH", "/settings", server.token, {
      appearance: { language: "ko" },
    });
    const snapInit = await fetchJson<{
      runner?: { providers?: Array<{ id: string; capabilities?: { compact?: boolean } }> };
    }>(server.url, "GET", "/snapshot", server.token);
    expect(snapInit.runner?.providers?.map((provider) => provider.id)).toEqual(
      expect.arrayContaining(["claude", "codex", "agy"]),
    );
    for (const provider of snapInit.runner?.providers ?? []) {
      expect(provider.capabilities?.compact).toBe(true);
    }

    const { project } = await fetchJson<{ project: { id: string } }>(
      server.url,
      "POST",
      "/projects",
      server.token,
      { source: { type: "local", path: server.repo } },
    );

    const targets = [
      { id: "claude", model: "claude-sonnet-4-6", expectedTok: "353k tok" },
      { id: "codex", model: "gpt-5.4", expectedTok: "202k tok" },
      { id: "agy", model: "gemini-4-neon", expectedTok: "354k tok" },
    ] as const;

    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) mkdirSync(evidenceDir, { recursive: true });
    const c58ProviderReports: Array<Record<string, unknown>> = [];
    const sessionIds: Record<string, string> = {};
    for (const target of targets) {
      const stubCallsBefore = readCalls(callLog).length;
      const created = await fetchJson<{ session?: { id: string }; sessionId?: string }>(
        server.url,
        "POST",
        "/sessions",
        server.token,
        {
          projectId: project.id,
          role: "agent",
          provider: target.id,
          model: target.model,
          purpose: `E2E #860 ${target.id}`,
          workKey: `task:e2e860-${target.id}`,
        },
      );
      const sid = created.session?.id ?? created.sessionId ?? "";
      expect(sid).not.toBe("");
      sessionIds[target.id] = sid;

      const usageBefore = await fetchJson<{
        totals: { turns: number; usageStatus?: string; totalTokens?: number };
        contextUsage?: { usageStatus?: string; usedTokens?: number | null };
      }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(sid)}`, server.token);
      expect(usageBefore.totals.turns).toBe(0);
      expect(usageBefore.totals.usageStatus).toBe("no_data");
      expect(usageBefore.contextUsage?.usedTokens ?? null).toBeNull();

      const preTouchCtx = await browser.newContext({
        viewport: { width: 390, height: 844 },
        hasTouch: true,
        isMobile: true,
        locale: "ko-KR",
      });
      const prePage = await preTouchCtx.newPage();
      await prePage.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
        waitUntil: "domcontentloaded",
      });
      await prePage.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`, {
        waitUntil: "networkidle",
      });
      await openDetailsTab(prePage, true);
      await expect(prePage.getByTestId("details-total-tokens")).toHaveCount(0);
      await expect(prePage.getByTestId("details-cost")).toHaveCount(0);
      await expect(prePage.getByTestId("right-sheet").getByText("아직 사용량 없음")).toBeVisible();
      const preReading = prePage.getByTestId("context-window-reading");
      await expect(preReading).toHaveAttribute("data-usage-status", "unknown");
      const preReadingText = (await preReading.textContent())?.trim() ?? "";
      expect(preReadingText).toContain("—");
      expect(preReadingText).not.toMatch(/^0\s*\//);
      await closeMobileRightSheet(prePage);
      await preTouchCtx.close();

      await fetchJson(
        server.url,
        "POST",
        `/sessions/${encodeURIComponent(sid)}/messages`,
        server.token,
        {
          text: `[USAGE:tokens] turn 1 ${target.id}`,
        },
      );
      await waitIdle(server.url, server.token, sid);
      await fetchJson(
        server.url,
        "POST",
        `/sessions/${encodeURIComponent(sid)}/messages`,
        server.token,
        {
          text: `[USAGE:tokens2] turn 2 ${target.id}`,
        },
      );
      await waitIdle(server.url, server.token, sid);
      const stubCallsAfter = readCalls(callLog).length;
      const usageAfter = await fetchJson<{
        totals: { turns: number; usageStatus?: string; totalTokens?: number };
        contextUsage?: { usageStatus?: string; usedTokens?: number | null };
      }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(sid)}`, server.token);
      expect(usageAfter.totals.turns).toBe(2);
      expect(usageAfter.totals.usageStatus).toBe("observed");
      expect(usageAfter.totals.totalTokens ?? 0).toBeGreaterThan(0);

      const wideCtx = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        locale: "ko-KR",
      });
      const wpage = await wideCtx.newPage();
      await wpage.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
        waitUntil: "domcontentloaded",
      });
      await wpage.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`, {
        waitUntil: "networkidle",
      });
      await openDetailsTab(wpage, false);
      await expect(wpage.getByTestId("details-total-tokens")).toBeVisible();
      await expect(wpage.getByTestId("details-cost")).toBeVisible();
      const wideCostText = (await wpage.getByTestId("details-cost").innerText()).trim();
      const wideDetailsText = (await wpage.getByTestId("details-total-tokens").innerText()).trim();
      const wideCheck = await wpage.evaluate(() => {
        const vw = window.innerWidth;
        const vh = window.innerHeight;
        const cost = document.querySelector('[data-testid="details-cost"]');
        const det = document.querySelector('[data-testid="details-total-tokens"]');
        const cr = cost?.getBoundingClientRect();
        const dr = det?.getBoundingClientRect();
        return {
          overflowX: document.documentElement.scrollWidth - vw,
          costInViewport: Boolean(
            cr && cr.width > 0 && cr.height > 0 && cr.right <= vw + 1 && cr.bottom <= vh + 1,
          ),
          detailsInViewport: Boolean(
            dr && dr.width > 0 && dr.height > 0 && dr.right <= vw + 1 && dr.bottom <= vh + 1,
          ),
          compactNowCount: document.querySelectorAll('[data-testid="compact-now"]').length,
        };
      });
      expect(wideCheck.overflowX).toBe(0);
      expect(wideCheck.costInViewport).toBe(true);
      expect(wideCostText).toContain("$");
      expect(wideCheck.detailsInViewport).toBe(true);
      expect(wideDetailsText).toContain(`${target.expectedTok} · 2 턴`);
      expect(wideCheck.compactNowCount).toBe(1);
      await wideCtx.close();

      const touchCtx = await browser.newContext({
        viewport: { width: 390, height: 844 },
        hasTouch: true,
        isMobile: true,
        locale: "ko-KR",
      });
      const tpage = await touchCtx.newPage();
      await tpage.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
        waitUntil: "domcontentloaded",
      });
      await tpage.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`, {
        waitUntil: "networkidle",
      });
      const touchHeader = await tpage.evaluate(() => {
        const vw = window.innerWidth;
        const vh = window.innerHeight;
        const header = document.querySelector('header[data-chat-header="true"]');
        const hr = header?.getBoundingClientRect();
        return {
          overflowX: document.documentElement.scrollWidth - vw,
          inViewport: Boolean(
            hr && hr.width > 0 && hr.height > 0 && hr.right <= vw + 1 && hr.bottom <= vh + 1,
          ),
        };
      });
      expect(touchHeader.overflowX).toBe(0);
      expect(touchHeader.inViewport).toBe(true);

      await openDetailsTab(tpage, true);
      await expect(tpage.getByTestId("details-total-tokens")).toBeVisible();
      await expect(tpage.getByTestId("details-cost")).toBeVisible();
      const touchCostVisibleText = (await tpage.getByTestId("details-cost").innerText()).trim();
      const touchTotalVisibleText = (
        await tpage.getByTestId("details-total-tokens").innerText()
      ).trim();
      await expect
        .poll(async () =>
          tpage.evaluate(() => {
            const vw = window.innerWidth;
            const cost = document.querySelector('[data-testid="details-cost"]');
            const tot = document.querySelector('[data-testid="details-total-tokens"]');
            const cr = cost?.getBoundingClientRect();
            const tr = tot?.getBoundingClientRect();
            return Boolean(
              cr &&
                cr.width > 0 &&
                cr.height > 0 &&
                cr.left >= -1 &&
                cr.right <= vw + 1 &&
                tr &&
                tr.width > 0 &&
                tr.height > 0 &&
                tr.left >= -1 &&
                tr.right <= vw + 1,
            );
          }),
        )
        .toBe(true);
      const touchDetails = await tpage.evaluate(() => {
        const vw = window.innerWidth;
        const cost = document.querySelector('[data-testid="details-cost"]');
        const tot = document.querySelector('[data-testid="details-total-tokens"]');
        const cr = cost?.getBoundingClientRect();
        const tr = tot?.getBoundingClientRect();
        return {
          costVisible: Boolean(
            cr && cr.width > 0 && cr.height > 0 && cr.left >= -1 && cr.right <= vw + 1,
          ),
          totVisible: Boolean(
            tr && tr.width > 0 && tr.height > 0 && tr.left >= -1 && tr.right <= vw + 1,
          ),
        };
      });
      expect(touchDetails.costVisible).toBe(true);
      expect(touchCostVisibleText).toContain("$");
      expect(touchDetails.totVisible).toBe(true);
      expect(touchTotalVisibleText).toContain(`${target.expectedTok} · 2 턴`);

      const themeChecks: Record<string, unknown> = {};
      for (const theme of ["dark", "light"] as const) {
        await tpage.evaluate((mode) => {
          document.documentElement.classList.toggle("dark", mode === "dark");
          document.documentElement.style.colorScheme = mode;
        }, theme);
        await expect(tpage.getByTestId("right-sheet")).toBeVisible();
        await expect
          .poll(async () =>
            tpage.evaluate(() => {
              const vw = window.innerWidth;
              const sheet = document.querySelector('[data-testid="right-sheet"]');
              const sr = sheet?.getBoundingClientRect();
              const tot = document.querySelector('[data-testid="details-total-tokens"]');
              const cost = document.querySelector('[data-testid="details-cost"]');
              const tr = tot?.getBoundingClientRect();
              const cr = cost?.getBoundingClientRect();
              const back = sheet?.querySelector('[data-testid="nara-dock-back"]');
              const br = back?.getBoundingClientRect();
              return Boolean(
                sr &&
                  sr.width > 0 &&
                  sr.right <= vw + 1 &&
                  tr &&
                  tr.width > 0 &&
                  tr.height > 0 &&
                  tr.left >= -1 &&
                  tr.right <= vw + 1 &&
                  cr &&
                  cr.width > 0 &&
                  cr.height > 0 &&
                  cr.left >= -1 &&
                  cr.right <= vw + 1 &&
                  br &&
                  br.width >= 44 &&
                  br.height >= 44,
              );
            }),
          )
          .toBe(true);
        const sheetMetrics = await tpage.evaluate(() => {
          const vw = window.innerWidth;
          const sheet = document.querySelector('[data-testid="right-sheet"]');
          const sr = sheet?.getBoundingClientRect();
          const tot = document.querySelector('[data-testid="details-total-tokens"]');
          const cost = document.querySelector('[data-testid="details-cost"]');
          const tr = tot?.getBoundingClientRect();
          const cr = cost?.getBoundingClientRect();
          const back = sheet?.querySelector('[data-testid="nara-dock-back"]');
          const br = back?.getBoundingClientRect();
          return {
            overflowX: Math.max(0, document.documentElement.scrollWidth - vw),
            sheetVisible: Boolean(sr && sr.width > 0 && sr.height > 0 && sr.right <= vw + 1),
            totInViewport: Boolean(
              tr && tr.width > 0 && tr.height > 0 && tr.left >= -1 && tr.right <= vw + 1,
            ),
            costInViewport: Boolean(
              cr && cr.width > 0 && cr.height > 0 && cr.left >= -1 && cr.right <= vw + 1,
            ),
            backTouchTargetOk: Boolean(br && br.width >= 44 && br.height >= 44),
            bodyBg: getComputedStyle(document.body).backgroundColor,
          };
        });
        expect(sheetMetrics.overflowX).toBe(0);
        expect(sheetMetrics.sheetVisible).toBe(true);
        expect(sheetMetrics.totInViewport).toBe(true);
        expect(sheetMetrics.costInViewport).toBe(true);
        expect(sheetMetrics.backTouchTargetOk).toBe(true);
        if (evidenceDir) {
          await tpage.screenshot({
            path: join(evidenceDir, `c58-2-${target.id}-390-${theme}-sheet.png`),
            animations: "disabled",
          });
        }
        await closeMobileRightSheet(tpage);
        const headerMetrics = await tpage.evaluate(() => {
          const header = document.querySelector('header[data-chat-header="true"]');
          if (!header) return null;
          const cs = getComputedStyle(header);
          const hr = header.getBoundingClientRect();
          return {
            overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
            inViewport: hr.width > 0 && hr.height > 0 && hr.right <= window.innerWidth + 1,
            symmetricPadDiffPx: Math.abs(
              Number.parseFloat(cs.paddingTop) - Number.parseFloat(cs.paddingBottom),
            ),
          };
        });
        expect(headerMetrics?.overflowX).toBe(0);
        expect(headerMetrics?.inViewport).toBe(true);
        expect(headerMetrics?.symmetricPadDiffPx).toBeLessThanOrEqual(1.5);
        if (evidenceDir) {
          await tpage.screenshot({
            path: join(evidenceDir, `c58-2-${target.id}-390-${theme}-header.png`),
            animations: "disabled",
          });
        }
        themeChecks[theme] = { sheetMetrics, headerMetrics, closedCleanly: true };
        if (theme === "dark") {
          await openDetailsTab(tpage, true);
        }
      }
      const dBg = (themeChecks.dark as { sheetMetrics?: { bodyBg?: string } })?.sheetMetrics
        ?.bodyBg;
      const lBg = (themeChecks.light as { sheetMetrics?: { bodyBg?: string } })?.sheetMetrics
        ?.bodyBg;
      expect(dBg).not.toBe(lBg);
      c58ProviderReports.push({
        provider: target.id,
        model: target.model,
        sessionId: sid,
        usageBefore: {
          turns: usageBefore.totals.turns,
          usageStatus: usageBefore.totals.usageStatus,
          contextUsedTokens: usageBefore.contextUsage?.usedTokens ?? null,
          preReadingText,
        },
        usageAfter: {
          turns: usageAfter.totals.turns,
          usageStatus: usageAfter.totals.usageStatus,
          totalTokens: usageAfter.totals.totalTokens,
          contextUsedTokens: usageAfter.contextUsage?.usedTokens ?? null,
        },
        wideCostText,
        wideDetailsText,
        touchCostVisibleText,
        touchTotalVisibleText,
        themeChecks,
        stubCallsExecuted: stubCallsAfter - stubCallsBefore,
        paidModelCalls: 0,
      });
      await touchCtx.close();
    }
    if (evidenceDir) {
      writeFileSync(
        join(evidenceDir, "c58-2-providers.json"),
        `${JSON.stringify(c58ProviderReports, null, 2)}\n`,
      );
    }

    const claudeSid = sessionIds.claude ?? "";
    expect(claudeSid).not.toBe("");
    const measurements: Record<string, unknown> = {};

    const measureControls = async (targetPage: Page, testId: string) =>
      targetPage.evaluate((id) => {
        const root = document.querySelector(`[data-testid="${id}"]`);
        if (!root) return null;
        const rootRect = root.getBoundingClientRect();
        const items = Array.from(root.querySelectorAll("input, button"));
        const rects = items.map((el) => {
          const r = el.getBoundingClientRect();
          const cs = getComputedStyle(el);
          return {
            tag: el.tagName.toLowerCase(),
            testId: el.getAttribute("data-testid") ?? "",
            left: r.left,
            right: r.right,
            top: r.top,
            bottom: r.bottom,
            width: r.width,
            height: r.height,
            topPad: Number.parseFloat(cs.paddingTop),
            bottomPad: Number.parseFloat(cs.paddingBottom),
            symmetricPadDiffPx: Math.abs(
              Number.parseFloat(cs.paddingTop) - Number.parseFloat(cs.paddingBottom),
            ),
            bg: cs.backgroundColor,
          };
        });
        let overlap = false;
        for (let i = 0; i < rects.length; i += 1) {
          for (let j = i + 1; j < rects.length; j += 1) {
            const a = rects[i];
            const b = rects[j];
            if (!a || !b) continue;
            const sameRow = a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5;
            const horizOverlap = a.left < b.right - 0.5 && b.left < a.right - 0.5;
            if (sameRow && horizOverlap) overlap = true;
          }
        }
        const clipped = rects.some(
          (r) =>
            r.width <= 0 ||
            r.height <= 0 ||
            r.left < -0.5 ||
            r.right > window.innerWidth + 0.5 ||
            r.left < rootRect.left - 1.5 ||
            r.right > rootRect.right + 1.5,
        );
        const maxSymmetricPadDiffPx = rects.reduce(
          (acc, r) => Math.max(acc, r.symmetricPadDiffPx),
          0,
        );
        const rootCs = getComputedStyle(document.body);
        return {
          viewportWidth: window.innerWidth,
          overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
          bodyBg: rootCs.backgroundColor,
          itemCount: rects.length,
          overlap,
          clipped,
          maxSymmetricPadDiffPx,
        };
      }, testId);

    const lcCtx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      locale: "ko-KR",
    });
    const page = await lcCtx.newPage();
    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "domcontentloaded",
    });

    const expectCompactionError = async (
      targetPage: Page,
      inputTestId: string,
      applyTestId: string,
      expectedText: string,
    ) => {
      const input = targetPage.getByTestId(inputTestId);
      await expect(input).toHaveAttribute("aria-invalid", "true");
      const errorId = await input.getAttribute("aria-describedby");
      expect(errorId).toBeTruthy();
      const errorEl = targetPage.locator(`[id=${JSON.stringify(errorId ?? "")}]`);
      await expect(errorEl).toBeVisible();
      await expect(errorEl).toHaveAttribute("role", "alert");
      await expect(errorEl).toHaveText(expectedText);
      await expect(targetPage.getByTestId(applyTestId)).toBeDisabled();
    };

    const expectErrorInsideCardAt320 = async (targetPage: Page, inputTestId: string) => {
      await targetPage.setViewportSize({ width: 320, height: 740 });
      await targetPage.getByTestId(inputTestId).scrollIntoViewIfNeeded();
      const metrics = await targetPage.evaluate((id) => {
        const input = document.querySelector(`[data-testid="${id}"]`);
        const describedBy = input?.getAttribute("aria-describedby");
        const errorEl = describedBy ? document.getElementById(describedBy) : null;
        const card = input?.closest('[data-part="form"]');
        if (!errorEl || !card) return null;
        const errRect = errorEl.getBoundingClientRect();
        const cardRect = card.getBoundingClientRect();
        return {
          insideLeft: errRect.left >= cardRect.left - 0.5,
          insideRight: errRect.right <= cardRect.right + 0.5,
          errInViewport: errRect.left >= -0.5 && errRect.right <= window.innerWidth + 0.5,
          errScrollFits: errorEl.scrollWidth <= errorEl.clientWidth + 1,
          nonEmpty: errRect.width > 0 && errRect.height > 0,
        };
      }, inputTestId);
      expect(metrics, `${inputTestId} at 320px`).toEqual({
        insideLeft: true,
        insideRight: true,
        errInViewport: true,
        errScrollFits: true,
        nonEmpty: true,
      });
      await targetPage.setViewportSize({ width: 1280, height: 800 });
    };

    await page.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
    await expect(page.getByTestId("global-compaction-setting")).toBeVisible();
    const defaultSettings = await fetchJson<{
      compaction?: { idleCompactEnabled?: boolean | null };
    }>(server.url, "GET", "/settings", server.token);
    expect(defaultSettings.compaction?.idleCompactEnabled).toBe(false);
    await expect(page.getByTestId("idle-compaction-setting")).toBeVisible();
    await expect(page.getByTestId("idle-compaction-switch")).toHaveAttribute(
      "aria-checked",
      "false",
    );
    await expect(page.getByTestId("idle-compaction-switch")).toBeEnabled();
    await expect(page.getByTestId("idle-compaction-min-input")).toBeHidden();
    for (const invalidVal of ["0", "101", "65.9", ""]) {
      await page.getByTestId("global-compaction-input").fill(invalidVal);
      await expectCompactionError(
        page,
        "global-compaction-input",
        "global-compaction-apply",
        "1부터 100까지의 정수를 넣어 주세요.",
      );
    }
    await expectErrorInsideCardAt320(page, "global-compaction-input");
    await page.getByTestId("global-compaction-input").fill("50");
    await expect(page.getByTestId("global-compaction-input")).not.toHaveAttribute("aria-invalid");
    await expect(page.getByTestId("global-compaction-input")).not.toHaveAttribute(
      "aria-describedby",
    );
    await expect(page.getByTestId("global-compaction-apply")).toBeEnabled();
    await page.getByTestId("global-compaction-apply").click();
    await expect
      .poll(async () => {
        const s = await fetchJson<{
          compaction?: { autoCompactThresholdPercent?: number | null };
        }>(server.url, "GET", "/settings", server.token);
        return s.compaction?.autoCompactThresholdPercent ?? null;
      })
      .toBe(50);

    for (const theme of ["dark", "light"] as const) {
      await page.evaluate((mode) => {
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.style.colorScheme = mode;
      }, theme);
      for (const vp of [
        { name: "1280x800", width: 1280, height: 800 },
        { name: "390x844", width: 390, height: 844 },
      ]) {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.getByTestId("global-compaction-setting").scrollIntoViewIfNeeded();
        const m = await measureControls(page, "global-compaction-setting");
        expect(m, `global ${theme} ${vp.name}`).not.toBeNull();
        expect(m?.overflowX).toBe(0);
        expect(m?.overlap).toBe(false);
        expect(m?.clipped).toBe(false);
        expect(m?.maxSymmetricPadDiffPx).toBeLessThanOrEqual(1.5);
        measurements[`global-${theme}-${vp.name}`] = m;
        if (evidenceDir) {
          await page.screenshot({
            path: join(evidenceDir, `global-compaction-${theme}-${vp.name}.png`),
            animations: "disabled",
          });
        }
      }
    }
    const gDark = measurements["global-dark-1280x800"] as { bodyBg?: string };
    const gLight = measurements["global-light-1280x800"] as { bodyBg?: string };
    expect(gDark.bodyBg).not.toBe(gLight.bodyBg);
    await page.setViewportSize({ width: 1280, height: 800 });

    await fetchJson(server.url, "PATCH", "/settings", server.token, {
      compaction: { idleCompactEnabled: false },
    });
    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("idle-compaction-switch")).toHaveAttribute(
      "aria-checked",
      "false",
    );
    await expect(page.getByTestId("idle-compaction-min-input")).toBeHidden();
    await page.getByTestId("idle-compaction-switch").click();
    await expect(page.getByTestId("idle-compaction-switch")).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await expect(page.getByTestId("idle-compaction-min-input")).toHaveValue("50");
    for (const invalidIdle of ["39", "91", "55.5", ""]) {
      await page.getByTestId("idle-compaction-min-input").fill(invalidIdle);
      await expectCompactionError(
        page,
        "idle-compaction-min-input",
        "idle-compaction-min-apply",
        "40부터 90까지의 정수를 넣어 주세요.",
      );
    }
    await expectErrorInsideCardAt320(page, "idle-compaction-min-input");
    await page.getByTestId("idle-compaction-min-input").fill("70");
    await expect(page.getByTestId("idle-compaction-min-input")).not.toHaveAttribute("aria-invalid");
    await expect(page.getByTestId("idle-compaction-min-input")).not.toHaveAttribute(
      "aria-describedby",
    );
    await expect(page.getByTestId("idle-compaction-min-apply")).toBeEnabled();
    await page.getByTestId("idle-compaction-min-apply").click();
    await expect
      .poll(async () => {
        const s = await fetchJson<{
          compaction?: {
            idleCompactEnabled?: boolean | null;
            idleCompactMinUsedPercent?: number | null;
          };
        }>(server.url, "GET", "/settings", server.token);
        return `${s.compaction?.idleCompactEnabled}:${s.compaction?.idleCompactMinUsedPercent}`;
      })
      .toBe("true:70");
    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("idle-compaction-switch")).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await expect(page.getByTestId("idle-compaction-min-input")).toHaveValue("70");
    await fetchJson(server.url, "PATCH", "/settings", server.token, {
      compaction: { idleCompactEnabled: null, idleCompactMinUsedPercent: null },
    });

    await expect
      .poll(async () => {
        const u = await fetchJson<{
          contextUsage?: { compaction?: { source?: string; thresholdPercent?: number | null } };
        }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
        return `${u.contextUsage?.compaction?.source}:${u.contextUsage?.compaction?.thresholdPercent}`;
      })
      .toBe("user_setting:50");

    await page.goto(`${server.url}/sessions/${encodeURIComponent(claudeSid)}`, {
      waitUntil: "networkidle",
    });
    const desktopComposer = page.locator(".message-box").first();
    await assertNoStandaloneComposerContextBetweenModelAndMic(desktopComposer, "c58-desktop-1280");
    await assertStablePlusInputToolsMenu(desktopComposer, "c58-desktop-1280");
    const desktopComposerContext = await openPlusContextDialog(page, desktopComposer, {
      label: "c58-desktop-1280",
    });
    expect(desktopComposerContext.source).toBe("plus_extras");
    await expect(
      desktopComposerContext.surface.getByTestId("context-window-reading"),
    ).toBeVisible();
    await expect(
      desktopComposerContext.surface.getByTestId("context-compaction-policy"),
    ).toBeVisible();
    await expect(
      desktopComposerContext.surface.getByTestId("session-compaction-toggle"),
    ).toBeVisible();
    await expect(
      desktopComposerContext.surface.getByTestId("session-compaction-controls"),
    ).toBeHidden();
    await desktopComposerContext.surface.getByTestId("session-compaction-toggle").click();
    await expect(
      desktopComposerContext.surface.getByTestId("session-compaction-controls"),
    ).toBeVisible();
    const desktopDialogMeasure = await measureControls(page, "session-compaction-controls");
    expect(desktopDialogMeasure, "composer context dialog 1280x800").not.toBeNull();
    expect(desktopDialogMeasure?.overflowX).toBe(0);
    expect(desktopDialogMeasure?.overlap).toBe(false);
    expect(desktopDialogMeasure?.clipped).toBe(false);
    expect(desktopDialogMeasure?.maxSymmetricPadDiffPx).toBeLessThanOrEqual(1.5);
    await desktopComposerContext.surface.getByTestId("open-compaction-settings").click();
    await expect(page).toHaveURL(/\/settings\/general#compaction$/);
    await expect(page.getByTestId("global-compaction-setting")).toBeInViewport();
    await page.goBack();
    await expect(desktopComposer).toBeVisible();
    await openDetailsTab(page, false);
    await expect(page.getByTestId("context-compaction-policy")).toBeVisible();
    await expect(page.getByTestId("session-compaction-toggle")).toBeVisible();
    await expect(page.getByTestId("session-compaction-controls")).toBeHidden();
    await page.getByTestId("session-compaction-toggle").click();
    await expect(page.getByTestId("session-compaction-controls")).toBeVisible();

    for (const invalidVal of ["0", "101", "65.9"]) {
      await page.getByTestId("compaction-threshold-input").fill(invalidVal);
      await expect(page.getByTestId("compaction-apply-custom")).toBeDisabled();
    }

    for (const theme of ["dark", "light"] as const) {
      await page.evaluate((mode) => {
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.style.colorScheme = mode;
      }, theme);
      const m = await measureControls(page, "session-compaction-controls");
      expect(m, `session-details ${theme} 1280x800`).not.toBeNull();
      expect(m?.overflowX).toBe(0);
      expect(m?.overlap).toBe(false);
      expect(m?.clipped).toBe(false);
      expect(m?.maxSymmetricPadDiffPx).toBeLessThanOrEqual(1.5);
      measurements[`session-details-${theme}-1280x800`] = m;
      if (evidenceDir) {
        await page.screenshot({
          path: join(evidenceDir, `session-details-${theme}-1280x800.png`),
          animations: "disabled",
        });
      }
    }

    const touchMeasureCtx = await browser.newContext({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      isMobile: true,
      locale: "ko-KR",
    });
    const touchMeasurePage = await touchMeasureCtx.newPage();
    await touchMeasurePage.goto(
      `${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`,
      { waitUntil: "domcontentloaded" },
    );
    await touchMeasurePage.goto(`${server.url}/sessions/${encodeURIComponent(claudeSid)}`, {
      waitUntil: "networkidle",
    });
    const touchComposer = touchMeasurePage.locator(".message-box").first();
    await assertNoStandaloneComposerContextBetweenModelAndMic(touchComposer, "c58-narrow-390");
    await assertStablePlusInputToolsMenu(touchComposer, "c58-narrow-390");
    const touchComposerContext = await openPlusContextDialog(touchMeasurePage, touchComposer, {
      isTouch: true,
      label: "c58-narrow-390",
    });
    expect(touchComposerContext.source).toBe("plus_extras");
    await expect(touchComposerContext.surface.getByTestId("context-window-reading")).toBeVisible();
    await expect(
      touchComposerContext.surface.getByTestId("context-compaction-policy"),
    ).toBeVisible();
    await expect(
      touchComposerContext.surface.getByTestId("session-compaction-toggle"),
    ).toBeVisible();
    await expect(
      touchComposerContext.surface.getByTestId("session-compaction-controls"),
    ).toBeHidden();
    await touchComposerContext.surface.getByTestId("session-compaction-toggle").click();
    await expect(
      touchComposerContext.surface.getByTestId("session-compaction-controls"),
    ).toBeVisible();
    const touchDialogMeasure = await measureControls(
      touchMeasurePage,
      "session-compaction-controls",
    );
    expect(touchDialogMeasure, "composer context dialog 390x844").not.toBeNull();
    expect(touchDialogMeasure?.overflowX).toBe(0);
    expect(touchDialogMeasure?.overlap).toBe(false);
    expect(touchDialogMeasure?.clipped).toBe(false);
    expect(touchDialogMeasure?.maxSymmetricPadDiffPx).toBeLessThanOrEqual(1.5);
    await touchComposerContext.close();
    await openDetailsTab(touchMeasurePage, true);
    await expect(touchMeasurePage.getByTestId("session-compaction-toggle")).toBeVisible();
    await expect(touchMeasurePage.getByTestId("session-compaction-controls")).toBeHidden();
    await touchMeasurePage.getByTestId("session-compaction-toggle").click();
    await expect(touchMeasurePage.getByTestId("session-compaction-controls")).toBeVisible();
    for (const theme of ["dark", "light"] as const) {
      await touchMeasurePage.evaluate((mode) => {
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.style.colorScheme = mode;
      }, theme);
      const m = await measureControls(touchMeasurePage, "session-compaction-controls");
      expect(m, `session-details ${theme} 390x844`).not.toBeNull();
      expect(m?.overflowX).toBe(0);
      expect(m?.overlap).toBe(false);
      expect(m?.clipped).toBe(false);
      expect(m?.maxSymmetricPadDiffPx).toBeLessThanOrEqual(1.5);
      measurements[`session-details-${theme}-390x844`] = m;
      if (evidenceDir) {
        await touchMeasurePage.screenshot({
          path: join(evidenceDir, `session-details-${theme}-390x844.png`),
          animations: "disabled",
        });
      }
    }
    await touchMeasureCtx.close();

    if (evidenceDir) {
      writeFileSync(
        join(evidenceDir, "layout-measurements.json"),
        `${JSON.stringify(measurements, null, 2)}\n`,
      );
    }

    await page.getByTestId("compaction-threshold-input").fill("65");
    await page.getByTestId("compaction-apply-custom").click();
    await expect
      .poll(async () => {
        const u = await fetchJson<{
          contextUsage?: { compaction?: { source?: string; thresholdPercent?: number | null } };
        }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
        return `${u.contextUsage?.compaction?.source}:${u.contextUsage?.compaction?.thresholdPercent}`;
      })
      .toBe("session_override:65");

    await page.getByTestId("compaction-delegate-provider").click();
    await expect
      .poll(async () => {
        const u = await fetchJson<{
          contextUsage?: { compaction?: { source?: string; thresholdPercent?: number | null } };
        }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
        return `${u.contextUsage?.compaction?.source}:${u.contextUsage?.compaction?.thresholdPercent}`;
      })
      .toBe("session_provider_delegation:null");

    const callsBeforeDelegated = readCalls(callLog).length;
    await fetchJson(
      server.url,
      "POST",
      `/sessions/${encodeURIComponent(claudeSid)}/messages`,
      server.token,
      { text: "[USAGE:tokens2] turn 3 under provider delegation" },
    );
    await waitIdle(server.url, server.token, claudeSid);
    const delegatedCall = readCalls(callLog).slice(callsBeforeDelegated).at(-1);
    expect(delegatedCall?.hasResume).toBe(true);

    await page.reload({ waitUntil: "networkidle" });
    await openDetailsTab(page, false);
    await page.getByTestId("session-compaction-toggle").click();
    await page.getByTestId("compaction-release-override").click();
    await expect(page.getByTestId("compaction-release-override")).toBeDisabled();
    await expect
      .poll(async () => {
        const u = await fetchJson<{
          contextUsage?: { compaction?: { source?: string; thresholdPercent?: number | null } };
        }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
        return `${u.contextUsage?.compaction?.source}:${u.contextUsage?.compaction?.thresholdPercent}`;
      })
      .toBe("user_setting:50");

    const callsBeforeAuto = readCalls(callLog).length;
    await fetchJson(
      server.url,
      "POST",
      `/sessions/${encodeURIComponent(claudeSid)}/messages`,
      server.token,
      { text: "[USAGE:tokens] turn 4 auto compaction reseed" },
    );
    await waitIdle(server.url, server.token, claudeSid);
    const autoCall = readCalls(callLog).slice(callsBeforeAuto).at(-1);
    expect(autoCall?.hasResume).toBe(false);

    const afterAuto = await fetchJson<{
      contextUsage?: { compaction?: { autoCompactCount?: number; totalCompactCount?: number } };
    }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
    expect(afterAuto.contextUsage?.compaction?.autoCompactCount).toBe(1);
    expect(afterAuto.contextUsage?.compaction?.totalCompactCount).toBe(1);

    const targetSession = `/sessions/${encodeURIComponent(claudeSid)}`;
    const beforeSwitch = await fetchJson<{
      settings: { providers: { allowlist?: unknown } };
      sessions: Array<{ id: string; model: string; accountId?: string | null }>;
    }>(server.url, "GET", "/snapshot", server.token);
    const originalAllowlist = beforeSwitch.settings.providers.allowlist ?? null;
    const active = beforeSwitch.sessions.find((session) => session.id === claudeSid);
    if (!active?.model.trim()) throw new Error("Missing active session model");
    const baseModel = active.model;
    expect(baseModel).not.toMatch(/\[1m\]$/i);
    const current = {
      provider: "claude",
      account: active.accountId ?? "default",
      model: baseModel,
    };
    const expandedModel = `${baseModel}[1m]`;
    try {
      await fetchJson(server.url, "PATCH", "/settings", server.token, {
        providers: { allowlist: [current] },
      });
      const denied = await fetch(`${server.url}/api${targetSession}`, {
        method: "PATCH",
        headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
        body: JSON.stringify({ model: expandedModel }),
      });
      expect(denied.status).toBe(409);
      expect(await denied.json()).toMatchObject({ error: { code: "model_not_allowed" } });
      const unchanged = await fetchJson<{ sessions: Array<{ id: string; model: string }> }>(
        server.url,
        "GET",
        "/snapshot",
        server.token,
      );
      expect(unchanged.sessions.find((session) => session.id === claudeSid)?.model).toBe(baseModel);
      await fetchJson(server.url, "PATCH", "/settings", server.token, {
        providers: { allowlist: [current, { ...current, model: expandedModel }] },
      });
      await fetchJson(server.url, "PATCH", targetSession, server.token, { model: expandedModel });
    } finally {
      await fetchJson(server.url, "PATCH", "/settings", server.token, {
        providers: { allowlist: originalAllowlist },
      });
    }
    const restored = await fetchJson<{ providers: { allowlist?: unknown } }>(
      server.url,
      "GET",
      "/settings",
      server.token,
    );
    expect(restored.providers.allowlist ?? null).toEqual(originalAllowlist);
    const afterSwitch = await fetchJson<{
      contextUsage?: {
        contextWindowTokens?: number;
        compaction?: { wouldTrigger?: boolean; autoCompactCount?: number };
      };
    }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
    expect(afterSwitch.contextUsage?.contextWindowTokens).toBe(1_000_000);
    expect(afterSwitch.contextUsage?.compaction?.wouldTrigger).toBe(false);
    expect(afterSwitch.contextUsage?.compaction?.autoCompactCount).toBe(1);

    await server.restart();
    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "domcontentloaded",
    });
    await page.goto(`${server.url}/sessions/${encodeURIComponent(claudeSid)}`, {
      waitUntil: "networkidle",
    });
    const restartedDesktopComposer = page.locator(".message-box").first();
    await assertNoStandaloneComposerContextBetweenModelAndMic(
      restartedDesktopComposer,
      "c58-desktop-1280-after-restart",
    );
    await assertStablePlusInputToolsMenu(
      restartedDesktopComposer,
      "c58-desktop-1280-after-restart",
    );
    const restartedDesktopComposerContext = await openPlusContextDialog(
      page,
      restartedDesktopComposer,
      { label: "c58-desktop-1280-after-restart" },
    );
    expect(restartedDesktopComposerContext.source).toBe("plus_extras");
    await expect(
      restartedDesktopComposerContext.surface.getByTestId("context-window-reading"),
    ).toBeVisible();
    await expect(
      restartedDesktopComposerContext.surface.getByTestId("context-compaction-policy"),
    ).toBeVisible();
    await expect(
      restartedDesktopComposerContext.surface.getByTestId("session-compaction-toggle"),
    ).toBeVisible();
    await expect(
      restartedDesktopComposerContext.surface.getByTestId("session-compaction-controls"),
    ).toBeHidden();
    await restartedDesktopComposerContext.surface.getByTestId("session-compaction-toggle").click();
    await expect(
      restartedDesktopComposerContext.surface.getByTestId("session-compaction-controls"),
    ).toBeVisible();
    await restartedDesktopComposerContext.close();
    await openDetailsTab(page, false);
    await expect(page.getByTestId("details-total-tokens")).toContainText("756k tok · 4 턴");
    await expect(page.getByTestId("context-compaction-counts")).toContainText("자동 1");

    const afterRestart = await fetchJson<{
      totals: { totalTokens: number };
      contextUsage?: {
        contextWindowTokens?: number;
        compaction?: {
          source?: string;
          thresholdPercent?: number | null;
          autoCompactCount?: number;
        };
      };
    }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
    expect(afterRestart.totals.totalTokens).toBe(756_000);
    expect(afterRestart.contextUsage?.contextWindowTokens).toBe(1_000_000);
    expect(afterRestart.contextUsage?.compaction?.source).toBe("user_setting");
    expect(afterRestart.contextUsage?.compaction?.thresholdPercent).toBe(50);
    expect(afterRestart.contextUsage?.compaction?.autoCompactCount).toBe(1);

    const persistedSettings = await fetchJson<{
      compaction?: { autoCompactThresholdPercent?: number | null };
    }>(server.url, "GET", "/settings", server.token);
    expect(persistedSettings.compaction?.autoCompactThresholdPercent).toBe(50);

    await page.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
    await expect(page.getByTestId("global-compaction-input")).toHaveValue("50");
    await expect(page.getByTestId("global-compaction-clear")).toBeEnabled();
    await page.getByTestId("global-compaction-clear").click();
    await expect(page.getByTestId("global-compaction-clear")).toBeDisabled();

    await expect
      .poll(async () => {
        const s = await fetchJson<{
          compaction?: { autoCompactThresholdPercent?: number | null };
        }>(server.url, "GET", "/settings", server.token);
        return s.compaction?.autoCompactThresholdPercent ?? null;
      })
      .toBeNull();
    await expect
      .poll(async () => {
        const u = await fetchJson<{
          contextUsage?: { compaction?: { source?: string; thresholdPercent?: number | null } };
        }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
        return `${u.contextUsage?.compaction?.source}:${u.contextUsage?.compaction?.thresholdPercent}`;
      })
      .toBe("provider_default:null");

    await server.restart();
    const afterClearRestart = await fetchJson<{
      compaction?: { autoCompactThresholdPercent?: number | null };
    }>(server.url, "GET", "/settings", server.token);
    expect(afterClearRestart.compaction?.autoCompactThresholdPercent ?? null).toBeNull();
    const usageAfterClearRestart = await fetchJson<{
      contextUsage?: { compaction?: { source?: string; thresholdPercent?: number | null } };
    }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(claudeSid)}`, server.token);
    expect(usageAfterClearRestart.contextUsage?.compaction?.source).toBe("provider_default");
    expect(usageAfterClearRestart.contextUsage?.compaction?.thresholdPercent ?? null).toBeNull();

    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "domcontentloaded",
    });
    for (let i = 0; i < targets.length; i += 1) {
      const target = targets[i];
      if (!target) continue;
      const sid = sessionIds[target.id] ?? "";
      const usageBeforeManual = await fetchJson<{
        contextUsage?: {
          compaction?: { totalCompactCount?: number; manualCompactCount?: number };
        };
      }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(sid)}`, server.token);
      const totalBefore = usageBeforeManual.contextUsage?.compaction?.totalCompactCount ?? 0;
      const manualBefore = usageBeforeManual.contextUsage?.compaction?.manualCompactCount ?? 0;

      await page.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`, {
        waitUntil: "networkidle",
      });
      const turnText = `[USAGE:tokens] turn 1 ${target.id}`;
      const replyPattern = new RegExp(`${target.id} ok`);
      const draftText = `보존 초안 ${target.id}`;
      const transcriptScroll = page.getByTestId("transcript-scroll");
      const composerField = page.locator(".message-box .message-body").first();
      await expect(transcriptScroll, target.id).toBeVisible();
      await expect(transcriptScroll.getByText(turnText).first(), target.id).toBeVisible();
      await expect(transcriptScroll.getByText(replyPattern).first(), target.id).toBeVisible();
      await composerField.fill(draftText);
      await expect(composerField, target.id).toHaveText(draftText);
      await openDetailsTab(page, false);
      await page.getByTestId("compact-now").click();
      const confirmDialog = page.getByRole("dialog");
      await expect(confirmDialog, target.id).toBeVisible();
      await confirmDialog.getByRole("button", { name: "지금 압축" }).click();
      const statusBar = page.getByTestId("compaction-status-bar");
      await expect(statusBar, target.id).toHaveCount(1);
      await expect(statusBar, target.id).toBeVisible();
      await expect(statusBar, target.id).toHaveAttribute("data-phase", "done");
      await expect
        .poll(async () => {
          const u = await fetchJson<{
            contextUsage?: {
              compaction?: { totalCompactCount?: number; manualCompactCount?: number };
            };
          }>(server.url, "GET", `/usage/sessions/${encodeURIComponent(sid)}`, server.token);
          return `${u.contextUsage?.compaction?.totalCompactCount ?? 0}:${u.contextUsage?.compaction?.manualCompactCount ?? 0}`;
        })
        .toBe(`${totalBefore + 1}:${manualBefore + 1}`);
      await expect(composerField, target.id).toHaveText(draftText);
      await expect(transcriptScroll.getByText(turnText).first(), target.id).toBeVisible();
      await expect(transcriptScroll.getByText(replyPattern).first(), target.id).toBeVisible();

      if (i === 1) {
        const siblingTarget = targets[2];
        const siblingSid = siblingTarget ? (sessionIds[siblingTarget.id] ?? "") : "";
        expect(siblingSid).not.toBe("");
        const siblingLink = page.locator(`a[href="/sessions/${siblingSid}"]`).first();
        const originLink = page.locator(`a[href="/sessions/${sid}"]`).first();
        await expect(siblingLink, `${target.id} sidebar link`).toBeVisible();
        await siblingLink.click();
        await expect(page).toHaveURL(new RegExp(`/sessions/${siblingSid}$`));
        await expect(page.getByTestId("transcript-scroll")).toBeVisible();
        await expect(page.getByTestId("compaction-status-bar")).toHaveCount(0);

        await expect(originLink, `${target.id} return sidebar link`).toBeVisible();
        await originLink.click();
        await expect(page).toHaveURL(new RegExp(`/sessions/${sid}$`));
        await expect(page.getByTestId("compaction-status-bar")).toHaveCount(1);
        await expect(page.getByTestId("compaction-status-bar")).toBeVisible();
        await expect(page.getByTestId("compaction-status-bar")).toHaveAttribute(
          "data-phase",
          "done",
        );
        await expect(page.locator(".message-box .message-body").first()).toHaveText(draftText);
        await expect(
          page.getByTestId("transcript-scroll").getByText(turnText).first(),
        ).toBeVisible();
        await expect(
          page.getByTestId("transcript-scroll").getByText(replyPattern).first(),
        ).toBeVisible();

        const followupText = `[USAGE:tokens] post-compact turn ${target.id}`;
        await page.locator(".message-box .message-body").first().fill(followupText);
        await page.locator(".message-box button[data-composer-submit]").first().click();
        await expect(
          page.getByTestId("transcript-scroll").getByText(followupText).first(),
        ).toBeVisible();
        await waitIdle(server.url, server.token, sid);
        await expect(page.getByTestId("compaction-status-bar")).toHaveCount(0);
      }

      if (i === 2) {
        const cleanSiblingTarget = targets[1];
        const cleanSiblingSid = cleanSiblingTarget ? (sessionIds[cleanSiblingTarget.id] ?? "") : "";
        expect(cleanSiblingSid).not.toBe("");
        const cleanSiblingLink = page.locator(`a[href="/sessions/${cleanSiblingSid}"]`).first();
        const originLink = page.locator(`a[href="/sessions/${sid}"]`).first();
        await expect(cleanSiblingLink, `${target.id} sidebar link`).toBeVisible();
        await cleanSiblingLink.click();
        await expect(page).toHaveURL(new RegExp(`/sessions/${cleanSiblingSid}$`));
        await expect(page.getByTestId("transcript-scroll")).toBeVisible();
        await expect(page.getByTestId("compaction-status-bar")).toHaveCount(0);

        const remoteReplyText = `[USAGE:tokens] remote reply after compact ${target.id}`;
        await fetchJson(
          server.url,
          "POST",
          `/sessions/${encodeURIComponent(sid)}/messages`,
          server.token,
          { text: remoteReplyText },
        );
        await waitIdle(server.url, server.token, sid);

        await expect(originLink, `${target.id} return sidebar link`).toBeVisible();
        await originLink.click();
        await expect(page).toHaveURL(new RegExp(`/sessions/${sid}$`));
        await expect(page.getByTestId("transcript-scroll")).toBeVisible();
        await expect(
          page.getByTestId("transcript-scroll").getByText(remoteReplyText).first(),
        ).toBeVisible();
        await expect(
          page.getByTestId("transcript-scroll").getByText(turnText).first(),
        ).toBeVisible();
        await expect(page.getByTestId("compaction-status-bar")).toHaveCount(0);
        await expect(page.locator(".message-box .message-body").first()).toHaveText(draftText);
      }
    }

    await lcCtx.close();
  } finally {
    await server.stop();
    rmSync(tmp, { recursive: true, force: true });
  }
});
