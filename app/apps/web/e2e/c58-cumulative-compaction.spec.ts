import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

function writeDeterministicUsageStub(base: string, callLogPath: string): string {
  mkdirSync(base, { recursive: true });
  const scriptPath = join(base, "usage-compaction-stub.mjs");
  const scriptSource = `
import { appendFileSync } from "node:fs";
import readline from "node:readline";

const args = process.argv.slice(2);
const joined = args.join(" ");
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

test("surfaces visible cumulative tokens on 390px and 1280px, hides unsupported compact-now, and persists compaction override/release across restart", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const tmp = mkdtempSync(join(tmpdir(), "af-860-e2e-"));
  const callLog = join(tmp, "provider-calls.jsonl");
  const server: E2eServer = await startE2eServer({
    env: (base, env) => ({
      ...env,
      AFDESK_TEST_PROVIDER_BIN: writeDeterministicUsageStub(join(base, "stub"), callLog),
      AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
    }),
  });

  try {
    await fetchJson(server.url, "POST", "/setup/complete", server.token, {});
    await fetchJson(server.url, "PATCH", "/settings", server.token, {
      appearance: { language: "ko" },
    });
    const snapInit = await fetchJson<{
      runner?: { providers?: Array<{ id: string; capabilities?: { compact?: boolean } }> };
    }>(server.url, "GET", "/snapshot", server.token);
    for (const provider of snapInit.runner?.providers ?? []) {
      expect(provider.capabilities?.compact).not.toBe(true);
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

    const sessionIds: Record<string, string> = {};
    for (const target of targets) {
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
      const wideChipText = (await wpage.getByTestId("session-cost").innerText()).trim();
      const wideDetailsText = (await wpage.getByTestId("details-total-tokens").innerText()).trim();
      const wideCheck = await wpage.evaluate(() => {
        const vw = window.innerWidth;
        const vh = window.innerHeight;
        const chip = document.querySelector('[data-testid="session-cost"]');
        const det = document.querySelector('[data-testid="details-total-tokens"]');
        const cr = chip?.getBoundingClientRect();
        const dr = det?.getBoundingClientRect();
        return {
          overflowX: document.documentElement.scrollWidth - vw,
          chipInViewport: Boolean(
            cr && cr.width > 0 && cr.height > 0 && cr.right <= vw + 1 && cr.bottom <= vh + 1,
          ),
          detailsInViewport: Boolean(
            dr && dr.width > 0 && dr.height > 0 && dr.right <= vw + 1 && dr.bottom <= vh + 1,
          ),
          compactNowCount: document.querySelectorAll('[data-testid="compact-now"]').length,
        };
      });
      expect(wideCheck.overflowX).toBe(0);
      expect(wideCheck.chipInViewport).toBe(true);
      expect(wideChipText).toContain(target.expectedTok);
      expect(wideChipText).toContain("$");
      expect(wideCheck.detailsInViewport).toBe(true);
      expect(wideDetailsText).toContain(`${target.expectedTok} · 2 turns`);
      expect(wideCheck.compactNowCount).toBe(0);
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
      await expect(tpage.getByTestId("session-cost")).toBeVisible();
      const touchHeaderVisibleText = (await tpage.getByTestId("session-cost").innerText()).trim();
      const touchHeader = await tpage.evaluate(() => {
        const vw = window.innerWidth;
        const vh = window.innerHeight;
        const chip = document.querySelector('[data-testid="session-cost"]');
        const cr = chip?.getBoundingClientRect();
        const childSpans = Array.from(chip?.querySelectorAll(":scope > span") ?? []).map((el) => {
          const r = el.getBoundingClientRect();
          const cs = getComputedStyle(el);
          return {
            display: cs.display,
            visible: cs.display !== "none" && r.width > 0 && r.height > 0,
          };
        });
        return {
          overflowX: document.documentElement.scrollWidth - vw,
          inViewport: Boolean(
            cr && cr.width > 0 && cr.height > 0 && cr.right <= vw + 1 && cr.bottom <= vh + 1,
          ),
          visibleChildSpans: childSpans.filter((c) => c.visible),
          hiddenChildSpans: childSpans.filter((c) => !c.visible),
        };
      });
      expect(touchHeader.overflowX).toBe(0);
      expect(touchHeader.inViewport).toBe(true);
      expect(touchHeaderVisibleText).toBe(target.expectedTok);
      expect(touchHeaderVisibleText).not.toContain("$");
      expect(touchHeader.visibleChildSpans).toHaveLength(0);
      expect(touchHeader.hiddenChildSpans.length).toBeGreaterThanOrEqual(2);

      await openDetailsTab(tpage, true);
      await expect(tpage.getByTestId("details-total-tokens")).toBeVisible();
      await expect(tpage.getByTestId("details-cost")).toBeVisible();
      const touchCostVisibleText = (await tpage.getByTestId("details-cost").innerText()).trim();
      const touchTotalVisibleText = (
        await tpage.getByTestId("details-total-tokens").innerText()
      ).trim();
      const touchDetails = await tpage.evaluate(() => {
        const cost = document.querySelector('[data-testid="details-cost"]');
        const tot = document.querySelector('[data-testid="details-total-tokens"]');
        const cr = cost?.getBoundingClientRect();
        const tr = tot?.getBoundingClientRect();
        return {
          costVisible: Boolean(cr && cr.width > 0 && cr.height > 0),
          totVisible: Boolean(tr && tr.width > 0 && tr.height > 0),
        };
      });
      expect(touchDetails.costVisible).toBe(true);
      expect(touchCostVisibleText).toContain("$");
      expect(touchDetails.totVisible).toBe(true);
      expect(touchTotalVisibleText).toContain(`${target.expectedTok} · 2 turns`);
      await touchCtx.close();
    }

    const claudeSid = sessionIds.claude ?? "";
    expect(claudeSid).not.toBe("");
    const lcCtx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      locale: "ko-KR",
    });
    const page = await lcCtx.newPage();
    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "domcontentloaded",
    });

    await page.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
    await page.getByTestId("global-compaction-input").fill("50");
    await page.getByTestId("global-compaction-apply").click();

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
    await openDetailsTab(page, false);
    await expect(page.getByTestId("context-compaction-policy")).toBeVisible();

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

    await fetchJson(
      server.url,
      "PATCH",
      `/sessions/${encodeURIComponent(claudeSid)}`,
      server.token,
      {
        model: "claude-sonnet-4-6[1m]",
      },
    );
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
    await openDetailsTab(page, false);
    await expect(page.getByTestId("details-total-tokens")).toContainText("756k tok · 4 turns");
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

    await lcCtx.close();
  } finally {
    await server.stop();
    rmSync(tmp, { recursive: true, force: true });
  }
});
