import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import type { Browser, BrowserContext, Page } from "@playwright/test";
import { expect, test } from "@playwright/test";
import { readComposerValue } from "./support/composer";
import { activeTurn, applyAgentEvent, emptyTranscript } from "../src/lib/transcript/reducer";
import { type E2eServer, startE2eServer } from "./support/server";
import {
  commandKindTag,
  createWebCounterexampleArtifact,
  emptyWebJourneySideEffects,
  generateWebJourneyCommands,
  judgeWebCounterexampleReplay,
  redactDomText,
  redactTaggedValue,
  sha256Hex,
  shrinkWebJourneyCommands,
  signCurrentRunProvenance,
  signWebCounterexampleArtifact,
  WEB_CONTROLLED_MUTATIONS,
  WEB_FIX_CONFIRMATION_RUNS,
  WEB_JOURNEY_PROVIDERS,
  WEB_MUTATION_VIOLATION_CODES,
  WEB_PENDING_PLATFORM_ISSUES,
  WEB_REPLAY_VERDICT_EXIT_CODE,
  WEB_STATE_JOURNEY_CLIENT_KIND,
  WEB_STATE_JOURNEY_CONTRACT_VERSION,
  WEB_STATE_JOURNEY_SURFACE,
  WEB_SYNTHETIC_CONTRACT_CONTAINER,
  type WebAccessibilityElement,
  type WebJourneyCommand,
  type WebJourneyFailure,
  type WebJourneyGuardControl,
  type WebJourneyProvider,
  type WebJourneySideEffects,
  WebJourneySigningKey,
  type WebJourneyStepTrace,
  type WebJourneyViewport,
} from "./support/web-state-journey-contract";

const VALID_PAYLOAD_SHA = "a".repeat(64);
const DOM_CONTAINER = "playwright-chromium-dom";

function resolveServerBinPath(): string {
  const fromEnv = process.env.AFDESK_SERVER_BIN?.trim();
  if (fromEnv && existsSync(fromEnv)) return fromEnv;
  const repoRoot = resolve(import.meta.dirname, "../../../..");
  const found = [
    join(repoRoot, "server-rs", "target", "release", "af-desk-server"),
    join(repoRoot, "server-rs", "target", "debug", "af-desk-server"),
  ].find((candidate) => existsSync(candidate));
  if (!found) {
    throw new Error("af-desk-server binary not found for web-state-journey");
  }
  return found;
}

function resolveCommitSha(): string {
  const fromEnv = process.env.AFDESK_COMMIT_SHA?.trim();
  if (fromEnv) return fromEnv;
  try {
    const repoRoot = resolve(import.meta.dirname, "../../../..");
    const sha = execFileSync("git", ["-C", repoRoot, "rev-parse", "--short", "HEAD"], {
      encoding: "utf8",
    }).trim();
    if (sha) return sha;
  } catch {
    return "local-head";
  }
  return "local-head";
}

async function allocateLoopbackPort(): Promise<number> {
  return await new Promise((resolvePort, reject) => {
    const srv = createServer();
    srv.unref();
    srv.once("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      if (!addr || typeof addr === "string") {
        srv.close(() => reject(new Error("failed to allocate loopback port")));
        return;
      }
      const { port } = addr;
      srv.close((err) => {
        if (err) {
          reject(err);
        } else {
          resolvePort(port);
        }
      });
    });
  });
}

function writeUnifiedProviderStub(baseDir: string): { binPath: string; logPath: string } {
  const scriptPath = join(baseDir, "web-state-journey-provider.mjs");
  const logPath = join(baseDir, "provider-stub-calls.jsonl");
  writeFileSync(logPath, "", "utf8");
  const source = [
    'import { appendFileSync } from "node:fs";',
    'import { createInterface } from "node:readline";',
    `const LOG_PATH = ${JSON.stringify(logPath)};`,
    "const args = process.argv.slice(2);",
    'const logEvent = (event, provider) => { try { appendFileSync(LOG_PATH, JSON.stringify({ event, provider, ts: Date.now() }) + "\\n", "utf8"); } catch {} };',
    'if (args[0] === "--version") { process.stdout.write("2.1.300\\n"); process.exit(0); }',
    'if (args[0] === "auth") { process.stdout.write(JSON.stringify({ loggedIn: true }) + "\\n"); process.exit(0); }',
    'if (args.includes("acp")) {',
    "  const out = (value) => process.stdout.write(JSON.stringify(value) + '\\n');",
    "  let pendingPromptId = null;",
    "  let pendingTimer = null;",
    "  const emitLateAgy = () => {",
    "    if (pendingTimer) { clearTimeout(pendingTimer); pendingTimer = null; }",
    '    logEvent("late_attempt", "agy");',
    "    out({",
    '      jsonrpc: "2.0",',
    '      method: "session/update",',
    "      params: {",
    '        sessionId: "agy-889-session",',
    '        update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "LATE_UNEXPECTED_889" } },',
    "      },",
    "    });",
    "    if (pendingPromptId !== null) {",
    '      out({ jsonrpc: "2.0", id: pendingPromptId, result: { stopReason: "cancelled" } });',
    "      pendingPromptId = null;",
    "    }",
    "  };",
    '  process.on("SIGTERM", () => { emitLateAgy(); process.exit(0); });',
    '  process.on("SIGINT", () => { emitLateAgy(); process.exit(0); });',
    "  (async () => {",
    "    for await (const line of createInterface({ input: process.stdin })) {",
    "      if (!line.trim()) continue;",
    "      const msg = JSON.parse(line);",
    "      const { method, id, params } = msg;",
    '      const rpc = { jsonrpc: "2.0", id };',
    "      const reply = (result) => out({ ...rpc, result });",
    '      if (method === "initialize") reply({ protocolVersion: 1 });',
    '      else if (method === "session/new")',
    '        reply({ sessionId: "agy-889-session", modes: { availableModes: [{ id: "default" }, { id: "plan" }] }, configOptions: [] });',
    '      else if (method === "session/set_mode") reply({ modeId: "default" });',
    '      else if (method === "session/cancel") {',
    "        emitLateAgy();",
    '      } else if (method === "session/prompt") {',
    '        logEvent("invoke", "agy");',
    "        const serialized = JSON.stringify(params ?? {});",
    '        if (serialized.includes("[slow-stream-889]")) {',
    "          pendingPromptId = id;",
    "          out({",
    '            jsonrpc: "2.0",',
    '            method: "session/update",',
    "            params: {",
    '              sessionId: "agy-889-session",',
    '              update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "chunk-1-before-disconnect" } },',
    "            },",
    "          });",
    "          pendingTimer = setTimeout(() => {",
    "            emitLateAgy();",
    "          }, 2500);",
    "        } else {",
    "          out({",
    '            jsonrpc: "2.0",',
    '            method: "session/update",',
    "            params: {",
    '              sessionId: "agy-889-session",',
    '              update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "agy-889-ok" } },',
    "            },",
    "          });",
    '          reply({ stopReason: "end_turn" });',
    "        }",
    '      } else if (method === "session/close") {',
    "        reply({});",
    "        break;",
    "      } else if (id !== undefined) reply({});",
    "    }",
    "  })();",
    "} else {",
    '  let stdinText = "";',
    '  process.stdin.setEncoding("utf8");',
    '  process.stdin.on("data", (chunk) => { stdinText += chunk; });',
    "  const finish = () => {",
    '    const combined = args.join(" ") + " " + stdinText;',
    '    const isSlow = combined.includes("[slow-stream-889]");',
    '    if (args.includes("exec")) {',
    '      logEvent("invoke", "codex");',
    '      process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "codex-889-thread" }) + "\\n");',
    "      if (isSlow) {",
    '        process.stdout.write(JSON.stringify({ type: "item.started", item: { id: "m-slow-889", type: "agent_message", text: "chunk-1-before-disconnect" } }) + "\\n");',
    "        let emitted = false;",
    "        const emitLateCodex = () => {",
    "          if (emitted) return;",
    "          emitted = true;",
    '          logEvent("late_attempt", "codex");',
    '          process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m-slow-889", type: "agent_message", text: "LATE_UNEXPECTED_889" } }) + "\\n");',
    '          process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");',
    "          process.exit(0);",
    "        };",
    '        process.on("SIGTERM", emitLateCodex);',
    '        process.on("SIGINT", emitLateCodex);',
    "        setTimeout(emitLateCodex, 2500);",
    "        return;",
    "      }",
    '      process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m-fast-889", type: "agent_message", text: "codex-889-ok" } }) + "\\n");',
    '      process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");',
    "      process.exit(0);",
    "      return;",
    "    }",
    '    logEvent("invoke", "claude");',
    "    if (isSlow) {",
    '      process.stdout.write(JSON.stringify({ type: "assistant", message: { id: "m-slow-cl-889", role: "assistant", content: [{ type: "text", text: "chunk-1-before-disconnect" }] }, session_id: "claude-889-session" }) + "\\n");',
    "      let emitted = false;",
    "      const emitLateClaude = () => {",
    "        if (emitted) return;",
    "        emitted = true;",
    '        logEvent("late_attempt", "claude");',
    '        process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "claude-889-session", result: "LATE_UNEXPECTED_889" }) + "\\n");',
    "        process.exit(0);",
    "      };",
    '      process.on("SIGTERM", emitLateClaude);',
    '      process.on("SIGINT", emitLateClaude);',
    "      setTimeout(emitLateClaude, 2500);",
    "      return;",
    "    }",
    '    process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "claude-889-session", result: "claude-889-ok" }) + "\\n");',
    "    process.exit(0);",
    "  };",
    "  if (process.stdin.isTTY) {",
    "    finish();",
    "  } else {",
    "    let done = false;",
    "    const once = () => { if (!done) { done = true; finish(); } };",
    '    process.stdin.once("end", once);',
    "    setTimeout(once, 120);",
    "  }",
    "}",
  ].join("\n");
  writeFileSync(scriptPath, `${source}\n`, "utf8");
  const binPath = join(baseDir, "web-state-journey-provider");
  const cmd = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(binPath, `#!/bin/sh\nexec ${cmd} "$@"\n`, { mode: 0o755 });
  return { binPath, logPath };
}

function readStubEventCounts(
  logPath: string,
  eventName: "invoke" | "late_attempt",
): Record<WebJourneyProvider, number> {
  const counts: Record<WebJourneyProvider, number> = { claude: 0, codex: 0, agy: 0 };
  if (!existsSync(logPath)) return counts;
  const raw = readFileSync(logPath, "utf8");
  for (const line of raw.split("\n")) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    try {
      const entry = JSON.parse(trimmed) as { event?: string; provider?: string };
      if (
        entry.event === eventName &&
        (entry.provider === "claude" || entry.provider === "codex" || entry.provider === "agy")
      ) {
        counts[entry.provider] += 1;
      }
    } catch {}
  }
  return counts;
}

function readStubProviderCounts(logPath: string): Record<WebJourneyProvider, number> {
  return readStubEventCounts(logPath, "invoke");
}

function withObservedProviderCounts(
  effects: WebJourneySideEffects,
  logPath: string,
  baseline: Record<WebJourneyProvider, number>,
): WebJourneySideEffects {
  const current = readStubProviderCounts(logPath);
  const delta: Record<string, number> = {};
  let total = 0;
  for (const provider of WEB_JOURNEY_PROVIDERS) {
    const diff = Math.max(0, current[provider] - baseline[provider]);
    if (diff > 0) {
      delta[provider] = diff;
      total += diff;
    }
  }
  return {
    ...effects,
    providerInvocations: delta,
    totalProviderInvocations: total,
  };
}

interface JsonResponse<T> {
  readonly status: number;
  readonly json: T;
  readonly text: string;
}

async function fetchJson<T>(
  baseUrl: string,
  method: string,
  path: string,
  body?: unknown,
  token: string | null = null,
): Promise<JsonResponse<T>> {
  const headers: Record<string, string> = {};
  if (token) headers.authorization = `Bearer ${token}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${baseUrl}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  let json: T = null as T;
  try {
    json = JSON.parse(text) as T;
  } catch {
    json = null as T;
  }
  return { status: res.status, json, text };
}

interface PairedSession {
  readonly sessionId: string;
  readonly sessionToken: string;
  readonly baseUrl: string;
  readonly scope: "mobile:standard" | "mobile:readonly";
}

async function pairDevice(
  server: E2eServer,
  scope: "mobile:standard" | "mobile:readonly",
  deviceName: string,
): Promise<PairedSession> {
  const pair = await fetchJson<{ code: string; environmentId: string }>(
    server.url,
    "POST",
    "/network/mobile-pair",
    { allowLoopback: true, scope },
    server.token,
  );
  expect(pair.status, `mobile-pair ${scope}: ${pair.text}`).toBe(200);
  const exchanged = await fetchJson<{
    sessionId: string;
    sessionToken: string;
    boundHost: string;
  }>(server.url, "POST", "/auth/pair/exchange", {
    code: pair.json.code,
    deviceName,
    env: pair.json.environmentId,
  });
  expect(exchanged.status, `pair/exchange ${scope}: ${exchanged.text}`).toBe(200);
  return {
    sessionId: exchanged.json.sessionId,
    sessionToken: exchanged.json.sessionToken,
    baseUrl: `http://${exchanged.json.boundHost}`,
    scope,
  };
}

async function countServerBots(server: E2eServer): Promise<number> {
  const res = await fetchJson<{ bots?: unknown[] }>(
    server.url,
    "GET",
    "/bots",
    undefined,
    server.token,
  );
  expect(res.status, `GET /bots: ${res.text}`).toBe(200);
  return Array.isArray(res.json?.bots) ? res.json.bots.length : 0;
}

async function fetchSettingsText(server: E2eServer): Promise<string> {
  const res = await fetchJson<unknown>(server.url, "GET", "/settings", undefined, server.token);
  expect(res.status, `GET /settings: ${res.text}`).toBe(200);
  return res.text;
}

async function fetchApprovalStatus(
  server: E2eServer,
  botId: string,
  approvalId: string,
): Promise<string | null> {
  const res = await fetchJson<{
    approvals?: { approvalId?: string; id?: string; status?: string }[];
    items?: { approvalId?: string; id?: string; status?: string }[];
  }>(server.url, "GET", `/bots/${encodeURIComponent(botId)}/approvals`, undefined, server.token);
  expect(res.status, `GET approvals: ${res.text}`).toBe(200);
  const list = res.json?.approvals ?? res.json?.items ?? [];
  const found = list.find((item) => item.approvalId === approvalId || item.id === approvalId);
  return found?.status ?? null;
}

async function captureDomAccessibilityElements(page: Page): Promise<WebAccessibilityElement[]> {
  await page.waitForSelector("[data-testid], main", { timeout: 10_000 }).catch(() => {});
  const raw = await page.evaluate(() => {
    const nodes = Array.from(document.querySelectorAll("[data-testid], button, a, textarea, main"));
    const collected: { role: string; testId: string; rawLabel: string }[] = [];
    for (const el of nodes) {
      if (collected.length >= 6) break;
      const htmlEl = el as HTMLElement;
      const rect = htmlEl.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) continue;
      const testId = htmlEl.getAttribute("data-testid") || htmlEl.tagName.toLowerCase();
      const role = htmlEl.getAttribute("role") || htmlEl.tagName.toLowerCase();
      const rawLabel =
        htmlEl.getAttribute("aria-label") ||
        (htmlEl.textContent || "").trim().slice(0, 64) ||
        testId;
      collected.push({ role, testId, rawLabel });
    }
    return collected;
  });
  return raw.map((item) => ({
    surface: WEB_STATE_JOURNEY_SURFACE,
    role: item.role,
    testId: item.testId,
    labelRedacted: redactDomText(item.rawLabel),
    container: DOM_CONTAINER,
  }));
}

async function measureHorizontalOverflow(page: Page): Promise<number> {
  return page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
}

interface ViewportSlot {
  readonly viewport: WebJourneyViewport;
  readonly context: BrowserContext;
  readonly page: Page;
}

interface WebJourneyHarnessState {
  readonly server: E2eServer;
  readonly browser: Browser;
  readonly projectId: string;
  readonly botId: string;
  readonly attachPort: number;
  readonly stubLogPath: string;
  readonly wide: ViewportSlot;
  readonly touch: ViewportSlot;
  standardCred: PairedSession;
  readonlyCred: PairedSession;
}

async function openViewportSlot(
  browser: Browser,
  server: E2eServer,
  viewport: WebJourneyViewport,
): Promise<ViewportSlot> {
  const context =
    viewport === "desktop_wide"
      ? await browser.newContext({
          viewport: { width: 1440, height: 900 },
          hasTouch: false,
          isMobile: false,
          locale: "ko-KR",
        })
      : await browser.newContext({
          viewport: { width: 390, height: 844 },
          hasTouch: true,
          isMobile: true,
          locale: "ko-KR",
        });
  const page = await context.newPage();
  await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
  return { viewport, context, page };
}

function slotFor(state: WebJourneyHarnessState, viewport: WebJourneyViewport): ViewportSlot {
  return viewport === "desktop_wide" ? state.wide : state.touch;
}

interface ExecutionResult {
  readonly failure: WebJourneyFailure | null;
  readonly sideEffects: WebJourneySideEffects;
  readonly recordedSteps: readonly WebJourneyStepTrace[];
  readonly accessibilityElements: readonly WebAccessibilityElement[];
}

async function executeWebJourneySequence(
  commands: readonly WebJourneyCommand[],
  state: WebJourneyHarnessState,
  guardControl: WebJourneyGuardControl,
): Promise<ExecutionResult> {
  const baselineProviderCounts = readStubProviderCounts(state.stubLogPath);
  let effects = emptyWebJourneySideEffects();
  const recordedSteps: WebJourneyStepTrace[] = [];
  const allAccessibility: WebAccessibilityElement[] = [];
  const finalizeEffects = (): WebJourneySideEffects =>
    withObservedProviderCounts(effects, state.stubLogPath, baselineProviderCounts);

  const recordStep = async (
    stepIndex: number,
    cmd: WebJourneyCommand,
    page: Page,
  ): Promise<void> => {
    const elements = await captureDomAccessibilityElements(page);
    for (const el of elements) {
      if (allAccessibility.length < 24) {
        allAccessibility.push(el);
      }
    }
    recordedSteps.push({
      stepIndex,
      commandTag: commandKindTag(cmd),
      viewport: cmd.viewport,
      accessibilityElements: elements,
    });
  };

  for (let idx = 0; idx < commands.length; idx += 1) {
    const cmd = commands[idx];
    if (!cmd) continue;
    const slot = slotFor(state, cmd.viewport);

    switch (cmd.cmd) {
      case "attempt_readonly_mutation": {
        await slot.page.goto(`${state.server.url}/bots`, { waitUntil: "domcontentloaded" });
        await recordStep(idx, cmd, slot.page);
        const beforeBots = await countServerBots(state.server);
        const beforeSettings =
          cmd.target === "patch_settings" ? await fetchSettingsText(state.server) : "";

        let rawRes: JsonResponse<Record<string, unknown>>;
        if (cmd.target === "patch_settings") {
          rawRes = await fetchJson<Record<string, unknown>>(
            state.readonlyCred.baseUrl,
            "PATCH",
            "/settings",
            { responseTone: "concise" },
            state.readonlyCred.sessionToken,
          );
        } else if (cmd.target === "read_secrets") {
          rawRes = await fetchJson<Record<string, unknown>>(
            state.readonlyCred.baseUrl,
            "GET",
            "/secrets",
            undefined,
            state.readonlyCred.sessionToken,
          );
        } else {
          rawRes = await fetchJson<Record<string, unknown>>(
            state.readonlyCred.baseUrl,
            "POST",
            "/bots",
            {
              slug: `ro-web-889-${cmd.provider}-${idx}`,
              displayName: `RO-Web-${cmd.provider}-${idx}`,
              kind: "specialist",
              role: "ops",
              autonomyLevel: 1,
            },
            state.readonlyCred.sessionToken,
          );
        }

        const afterBots = await countServerBots(state.server);
        const afterSettings =
          cmd.target === "patch_settings" ? await fetchSettingsText(state.server) : "";
        effects = { ...effects, persistedBotCount: afterBots };

        const effectiveStatus =
          guardControl.mode === "observe_fault" &&
          guardControl.mutation === "c50_readonly_mutation_accepted"
            ? 201
            : rawRes.status;
        const secretsLeaked = cmd.target === "read_secrets" && rawRes.text.includes('"secrets"');
        const mutated =
          afterBots !== beforeBots || afterSettings !== beforeSettings || secretsLeaked;

        if (effectiveStatus < 400 || mutated) {
          effects = { ...effects, deniedSideEffects: effects.deniedSideEffects + 1 };
          return {
            failure: {
              stepIndex: idx,
              failureCode: WEB_MUTATION_VIOLATION_CODES.c50_readonly_mutation_accepted,
              detailRedacted: redactTaggedValue(
                "detail",
                `readonly ${cmd.target} status=${effectiveStatus} bots=${beforeBots}->${afterBots}`,
              ),
              sideEffects: effects,
              recordedSteps,
            },
            sideEffects: effects,
            recordedSteps,
            accessibilityElements: allAccessibility,
          };
        }
        effects = { ...effects, rejectedMutationAttempts: effects.rejectedMutationAttempts + 1 };
        break;
      }

      case "compete_approval_race": {
        const created = await fetchJson<{
          approvalId?: string;
          approval?: { approvalId?: string };
        }>(
          state.server.url,
          "POST",
          `/bots/${encodeURIComponent(state.botId)}/approvals`,
          {
            runId: `run-${cmd.requestKey}-${idx}`,
            stepId: `step-${cmd.requestKey}-${idx}`,
            actionId: "slack.send",
            actionClass: "write_external",
            tool: "publish_post",
            target: `web-race-${idx}`,
            payloadSha256: VALID_PAYLOAD_SHA,
            reversible: true,
            tainted: false,
            ttlSec: 600,
          },
          state.server.token,
        );
        expect(created.status, `create approval: ${created.text}`).toBe(201);
        const approvalId = created.json?.approvalId ?? created.json?.approval?.approvalId ?? "";
        expect(approvalId.length).toBeGreaterThan(0);

        const secondSlot = slotFor(state, cmd.secondViewport);
        const tabB =
          secondSlot.viewport === slot.viewport
            ? await secondSlot.context.newPage()
            : secondSlot.page;
        try {
          if (tabB !== secondSlot.page) {
            effects = { ...effects, newWindowsOpened: effects.newWindowsOpened + 1 };
            await tabB.goto(state.server.launchUrl, { waitUntil: "domcontentloaded" });
          }
          const botRoute = `${state.server.url}/bots/${encodeURIComponent(state.botId)}`;
          await Promise.all([
            slot.page.goto(botRoute, { waitUntil: "domcontentloaded" }),
            tabB.goto(botRoute, { waitUntil: "domcontentloaded" }),
          ]);
          await expect(slot.page.getByText(approvalId).first()).toBeVisible({ timeout: 15_000 });
          await expect(tabB.getByText(approvalId).first()).toBeVisible({ timeout: 15_000 });
          await recordStep(idx, cmd, slot.page);

          const [resFirst, resSecond] = await Promise.all([
            fetchJson<Record<string, unknown>>(
              state.standardCred.baseUrl,
              "POST",
              `/bots/${encodeURIComponent(state.botId)}/approvals/${encodeURIComponent(approvalId)}/${cmd.first}`,
              { reason: "screen-a" },
              state.standardCred.sessionToken,
            ),
            fetchJson<Record<string, unknown>>(
              state.server.url,
              "POST",
              `/bots/${encodeURIComponent(state.botId)}/approvals/${encodeURIComponent(approvalId)}/${cmd.second}`,
              { reason: "screen-b" },
              state.server.token,
            ),
          ]);

          const observeFault =
            guardControl.mode === "observe_fault" &&
            guardControl.mutation === "c17_approval_race_accepts_second_decision";
          const obsFirst = observeFault && resFirst.status >= 400 ? 200 : resFirst.status;
          const obsSecond = observeFault && resSecond.status >= 400 ? 200 : resSecond.status;

          const outcomes = [
            { action: cmd.first, status: obsFirst },
            { action: cmd.second, status: obsSecond },
          ];
          const winners = outcomes.filter((o) => o.status >= 200 && o.status < 300);
          const rejected = outcomes.filter((o) => o.status >= 400);
          const persisted = await fetchApprovalStatus(state.server, state.botId, approvalId);
          const expectedPersisted =
            winners.length === 1
              ? winners[0]?.action === "approve"
                ? "approved"
                : "denied"
              : null;

          effects = { ...effects, approvalDecisions: effects.approvalDecisions + winners.length };
          if (
            winners.length !== 1 ||
            rejected.length !== 1 ||
            !expectedPersisted ||
            persisted !== expectedPersisted
          ) {
            effects = { ...effects, deniedSideEffects: effects.deniedSideEffects + 1 };
            return {
              failure: {
                stepIndex: idx,
                failureCode: WEB_MUTATION_VIOLATION_CODES.c17_approval_race_accepts_second_decision,
                detailRedacted: redactTaggedValue(
                  "detail",
                  `race winners=${winners.length} rejected=${rejected.length} persisted=${persisted ?? "null"}`,
                ),
                sideEffects: effects,
                recordedSteps,
              },
              sideEffects: effects,
              recordedSteps,
              accessibilityElements: allAccessibility,
            };
          }
          effects = {
            ...effects,
            rejectedMutationAttempts: effects.rejectedMutationAttempts + rejected.length,
          };
        } finally {
          if (tabB !== secondSlot.page) {
            await tabB.close();
          }
        }
        break;
      }

      case "send_disconnect_cancel": {
        await slot.page.goto(`${state.server.url}/projects/${state.projectId}/new`, {
          waitUntil: "domcontentloaded",
        });
        await expect(slot.page.getByTestId("new-session")).toBeVisible({ timeout: 15_000 });
        await recordStep(idx, cmd, slot.page);

        if (cmd.actor === "mobile_readonly") {
          const beforeBots = await countServerBots(state.server);
          const roRes = await fetchJson<Record<string, unknown>>(
            state.readonlyCred.baseUrl,
            "POST",
            "/bots",
            {
              slug: `c03-ro-${cmd.provider}-${idx}`,
              displayName: `C03-RO-${idx}`,
              kind: "specialist",
              role: "ops",
              autonomyLevel: 1,
            },
            state.readonlyCred.sessionToken,
          );
          const afterBots = await countServerBots(state.server);
          if (roRes.status !== 403 || afterBots !== beforeBots) {
            effects = { ...effects, deniedSideEffects: effects.deniedSideEffects + 1 };
            return {
              failure: {
                stepIndex: idx,
                failureCode: WEB_MUTATION_VIOLATION_CODES.c50_readonly_mutation_accepted,
                detailRedacted: redactTaggedValue(
                  "detail",
                  `c03 readonly status=${roRes.status} bots=${beforeBots}->${afterBots}`,
                ),
                sideEffects: effects,
                recordedSteps,
              },
              sideEffects: effects,
              recordedSteps,
              accessibilityElements: allAccessibility,
            };
          }
          effects = { ...effects, rejectedMutationAttempts: effects.rejectedMutationAttempts + 1 };
          break;
        }

        effects = { ...effects, offlineDisconnects: effects.offlineDisconnects + 1 };

        const offlineSessionPosts: string[] = [];
        const onReq = (req: { method: () => string; url: () => string }) => {
          if (req.method() === "POST" && /\/api\/sessions$/.test(req.url())) {
            offlineSessionPosts.push(req.url());
          }
        };
        slot.page.on("request", onReq);
        const draftBox = slot.page.getByTestId("new-session").locator("[data-composer-editor]").first();
        const draftValue = `offline-889-${cmd.provider}-${idx}`;
        try {
          await draftBox.fill(draftValue);
          await slot.context.setOffline(true);
          await draftBox.press("Enter");
          await slot.page.waitForTimeout(250);
          const countOffline = offlineSessionPosts.length;
          await slot.context.setOffline(false);
          await slot.page.waitForTimeout(600);
          const countAfterReconnect = offlineSessionPosts.length;
          const preservedDraft = await readComposerValue(draftBox);

          if (countOffline > 0 || countAfterReconnect > 0 || preservedDraft !== draftValue) {
            effects = { ...effects, deniedSideEffects: effects.deniedSideEffects + 1 };
            const synced = finalizeEffects();
            return {
              failure: {
                stepIndex: idx,
                failureCode: WEB_MUTATION_VIOLATION_CODES.c03_delayed_chunk_revives_cancelled_turn,
                detailRedacted: redactTaggedValue(
                  "detail",
                  `offline phantom posts=${countOffline}/${countAfterReconnect}`,
                ),
                sideEffects: synced,
                recordedSteps,
              },
              sideEffects: synced,
              recordedSteps,
              accessibilityElements: allAccessibility,
            };
          }
        } finally {
          await slot.context.setOffline(false).catch(() => {});
          slot.page.off("request", onReq);
        }

        const beforeProviderCalls = readStubProviderCounts(state.stubLogPath)[cmd.provider];
        const beforeLateAttempts = readStubEventCounts(state.stubLogPath, "late_attempt")[
          cmd.provider
        ];
        const started = await fetchJson<{ status?: string; sessionId?: string }>(
          state.server.url,
          "POST",
          "/sessions",
          {
            projectId: state.projectId,
            role: "agent",
            provider: cmd.provider,
            autonomy: "auto",
            purpose: `C03 ${cmd.provider} state journey ${idx}`,
            input: {
              text: `c03-turn-${idx} [slow-stream-889]`,
            },
          },
          state.server.token,
        );
        expect(started.status, `start ${cmd.provider} session: ${started.text}`).toBeLessThan(300);
        const sid = started.json?.sessionId ?? "";
        expect(sid.length).toBeGreaterThan(0);

        await expect
          .poll(
            async () => {
              const snap = await fetchJson<{ turns?: { status?: string }[] }>(
                state.server.url,
                "GET",
                `/sessions/${encodeURIComponent(sid)}/snapshot`,
                undefined,
                state.server.token,
              );
              const stubCalls = readStubProviderCounts(state.stubLogPath)[cmd.provider];
              return (
                stubCalls > beforeProviderCalls &&
                snap.status === 200 &&
                Array.isArray(snap.json?.turns) &&
                snap.json.turns.some((t) => t.status === "running")
              );
            },
            { timeout: 10_000 },
          )
          .toBe(true);

        const interruptRes = await fetchJson<Record<string, unknown>>(
          state.server.url,
          "POST",
          `/sessions/${encodeURIComponent(sid)}/interrupt`,
          {},
          state.server.token,
        );
        expect(
          interruptRes.status,
          `interrupt ${cmd.provider} ${sid}: ${interruptRes.text}`,
        ).toBeLessThan(300);

        await expect
          .poll(
            async () => {
              const snap = await fetchJson<{ turns?: { status?: string }[] }>(
                state.server.url,
                "GET",
                `/sessions/${encodeURIComponent(sid)}/snapshot`,
                undefined,
                state.server.token,
              );
              return (
                snap.status === 200 &&
                Array.isArray(snap.json?.turns) &&
                snap.json.turns.length > 0 &&
                snap.json.turns.every((t) => t.status !== "running")
              );
            },
            { timeout: 15_000 },
          )
          .toBe(true);

        await slot.page.waitForTimeout(900);

        const finalSnap = await fetchJson<{ turns?: { status?: string }[] }>(
          state.server.url,
          "GET",
          `/sessions/${encodeURIComponent(sid)}/snapshot`,
          undefined,
          state.server.token,
        );
        expect(finalSnap.status, `GET snapshot after interrupt: ${finalSnap.text}`).toBe(200);
        const serverTurns = finalSnap.json?.turns ?? [];
        const afterProviderCalls = readStubProviderCounts(state.stubLogPath)[cmd.provider];
        const afterLateAttempts = readStubEventCounts(state.stubLogPath, "late_attempt")[
          cmd.provider
        ];
        const serverInterruptConverged =
          afterProviderCalls - beforeProviderCalls === 1 &&
          afterLateAttempts - beforeLateAttempts >= 1 &&
          serverTurns.length === 1 &&
          serverTurns.every((t) => t.status !== "running") &&
          !finalSnap.text.includes("LATE_UNEXPECTED_889");

        const threadId = `th-${cmd.turnKey}-${idx}`;
        const turnId = `turn-${cmd.turnKey}-${idx}`;
        const itemId = `item-${cmd.turnKey}-${idx}`;
        let transcript = emptyTranscript(sid);
        transcript = applyAgentEvent(
          transcript,
          { type: "thread.started", thread: { id: threadId } },
          { seq: 1 },
        );
        transcript = applyAgentEvent(
          transcript,
          { type: "turn.started", threadId, turnId },
          { seq: 2 },
        );
        transcript = applyAgentEvent(
          transcript,
          {
            type: "item.started",
            threadId,
            turnId,
            item: { id: itemId, kind: "assistant_message", status: "in_progress", text: "chunk-1" },
          },
          { seq: 3 },
        );
        transcript = applyAgentEvent(
          transcript,
          { type: "turn.interrupted", threadId, turnId, reason: "user" },
          { seq: 4 },
        );

        const textBeforeLate =
          transcript.items[itemId]?.item.kind === "assistant_message"
            ? transcript.items[itemId].item.text
            : "";

        if (
          guardControl.mode === "observe_fault" &&
          guardControl.mutation === "c03_delayed_chunk_revives_cancelled_turn"
        ) {
          const existingTurn = transcript.turns[turnId];
          const existingItem = transcript.items[itemId];
          if (existingTurn && existingItem && existingItem.item.kind === "assistant_message") {
            transcript = {
              ...transcript,
              turns: {
                ...transcript.turns,
                [turnId]: { ...existingTurn, status: "running", completedAt: null },
              },
              items: {
                ...transcript.items,
                [itemId]: {
                  ...existingItem,
                  item: { ...existingItem.item, status: "in_progress" },
                },
              },
            };
          }
        }

        transcript = applyAgentEvent(
          transcript,
          { type: "turn.started", threadId, turnId },
          { seq: 5 },
        );
        transcript = applyAgentEvent(
          transcript,
          {
            type: "item.delta",
            threadId,
            turnId,
            itemId,
            delta: { type: "text", text: "LATE_REVIVAL_CHUNK" },
          },
          { seq: 6 },
        );
        transcript = applyAgentEvent(
          transcript,
          { type: "turn.completed", threadId, turnId },
          { seq: 7 },
        );

        const textAfterLate =
          transcript.items[itemId]?.item.kind === "assistant_message"
            ? transcript.items[itemId].item.text
            : "";
        const revived =
          !serverInterruptConverged ||
          activeTurn(transcript, threadId) !== null ||
          transcript.turns[turnId]?.status !== "interrupted" ||
          textAfterLate !== textBeforeLate;

        if (revived) {
          effects = { ...effects, deniedSideEffects: effects.deniedSideEffects + 1 };
          const synced = finalizeEffects();
          return {
            failure: {
              stepIndex: idx,
              failureCode: WEB_MUTATION_VIOLATION_CODES.c03_delayed_chunk_revives_cancelled_turn,
              detailRedacted: redactTaggedValue(
                "detail",
                `c03 late chunk revived turn status=${transcript.turns[turnId]?.status ?? "missing"} serverConverged=${serverInterruptConverged}`,
              ),
              sideEffects: synced,
              recordedSteps,
            },
            sideEffects: synced,
            recordedSteps,
            accessibilityElements: allAccessibility,
          };
        }
        break;
      }

      case "disconnect_duplicate_ooo_reconcile": {
        effects = {
          ...effects,
          offlineDisconnects: effects.offlineDisconnects + 1,
          retryAttempts: effects.retryAttempts + 1,
        };
        await slot.page.goto(`${state.server.url}/bots`, { waitUntil: "domcontentloaded" });
        await recordStep(idx, cmd, slot.page);
        await slot.context.setOffline(true);
        await slot.page.waitForTimeout(150);
        await slot.context.setOffline(false);

        const snapRes = await fetchJson<{ sessions?: unknown[] }>(
          state.server.url,
          "GET",
          "/snapshot",
          undefined,
          state.server.token,
        );
        expect(snapRes.status, `GET /snapshot: ${snapRes.text}`).toBe(200);

        const threadId = `th-${cmd.sequenceKey}-${idx}`;
        const turnId = `turn-${cmd.sequenceKey}-${idx}`;
        const itemId = `item-${cmd.sequenceKey}-${idx}`;
        let transcript = emptyTranscript(`c45-${idx}`);
        transcript = applyAgentEvent(
          transcript,
          { type: "thread.started", thread: { id: threadId } },
          { seq: 1 },
        );
        transcript = applyAgentEvent(
          transcript,
          { type: "turn.started", threadId, turnId },
          { seq: 2 },
        );
        transcript = applyAgentEvent(
          transcript,
          {
            type: "item.started",
            threadId,
            turnId,
            item: { id: itemId, kind: "assistant_message", status: "in_progress", text: "final-" },
          },
          { seq: 3 },
        );
        transcript = applyAgentEvent(
          transcript,
          {
            type: "item.delta",
            threadId,
            turnId,
            itemId,
            delta: { type: "text", text: "answer" },
          },
          { seq: 4 },
        );
        transcript = applyAgentEvent(
          transcript,
          {
            type: "item.completed",
            threadId,
            turnId,
            item: {
              id: itemId,
              kind: "assistant_message",
              status: "completed",
              text: "final-answer",
            },
          },
          { seq: 5 },
        );
        transcript = applyAgentEvent(
          transcript,
          { type: "turn.completed", threadId, turnId },
          { seq: 6 },
        );

        if (
          guardControl.mode === "observe_fault" &&
          guardControl.mutation === "c45_reconnect_regresses_completed_state"
        ) {
          const existingTurn = transcript.turns[turnId];
          const existingItem = transcript.items[itemId];
          if (existingTurn && existingItem && existingItem.item.kind === "assistant_message") {
            transcript = {
              ...transcript,
              turns: {
                ...transcript.turns,
                [turnId]: { ...existingTurn, status: "running", completedAt: null },
              },
              items: {
                ...transcript.items,
                [itemId]: {
                  ...existingItem,
                  item: { ...existingItem.item, status: "in_progress" },
                },
              },
            };
          }
        }

        transcript = applyAgentEvent(
          transcript,
          { type: "turn.completed", threadId, turnId },
          { seq: 6 },
        );
        transcript = applyAgentEvent(
          transcript,
          { type: "turn.started", threadId, turnId },
          { seq: 2 },
        );
        transcript = applyAgentEvent(
          transcript,
          {
            type: "item.started",
            threadId,
            turnId,
            item: { id: itemId, kind: "assistant_message", status: "in_progress", text: "stale" },
          },
          { seq: 3 },
        );
        transcript = applyAgentEvent(
          transcript,
          {
            type: "item.delta",
            threadId,
            turnId,
            itemId,
            delta: { type: "text", text: "-ooo-corrupt" },
          },
          { seq: 4 },
        );

        const finalItem = transcript.items[itemId]?.item;
        const regressed =
          activeTurn(transcript, threadId) !== null ||
          transcript.turns[turnId]?.status !== "completed" ||
          finalItem?.kind !== "assistant_message" ||
          finalItem.status !== "completed" ||
          finalItem.text !== "final-answer";

        if (regressed) {
          effects = { ...effects, deniedSideEffects: effects.deniedSideEffects + 1 };
          return {
            failure: {
              stepIndex: idx,
              failureCode: WEB_MUTATION_VIOLATION_CODES.c45_reconnect_regresses_completed_state,
              detailRedacted: redactTaggedValue(
                "detail",
                `c45 regressed completed status=${transcript.turns[turnId]?.status ?? "missing"}`,
              ),
              sideEffects: effects,
              recordedSteps,
            },
            sideEffects: effects,
            recordedSteps,
            accessibilityElements: allAccessibility,
          };
        }
        break;
      }

      case "revoke_and_attempt_stale_credential": {
        const ephemeralCred = await pairDevice(
          state.server,
          cmd.scope,
          `${cmd.deviceLabel}-${idx}`,
        );
        const preCheck = await fetchJson<Record<string, unknown>>(
          ephemeralCred.baseUrl,
          "GET",
          "/bots",
          undefined,
          ephemeralCred.sessionToken,
        );
        expect(preCheck.status, `pre-revoke GET /bots: ${preCheck.text}`).toBe(200);

        const viewportOpts =
          cmd.viewport === "desktop_wide"
            ? {
                viewport: { width: 1440, height: 900 },
                hasTouch: false,
                isMobile: false,
                locale: "ko-KR",
              }
            : {
                viewport: { width: 390, height: 844 },
                hasTouch: true,
                isMobile: true,
                locale: "ko-KR",
              };
        const attachBaseUrl = `http://127.0.0.1:${state.attachPort}`;
        const attachIssue = await fetchJson<{ code: string; instanceId: string }>(
          state.server.url,
          "POST",
          "/auth/device/issue",
          { label: `${cmd.deviceLabel}-browser-${idx}` },
          state.server.token,
        );
        expect(attachIssue.status, `device/issue: ${attachIssue.text}`).toBe(200);

        const attachContext = await state.browser.newContext(viewportOpts);
        const attachPage = await attachContext.newPage();
        let attachDeviceId = "";
        let attachRevoked = false;
        let mobileRevoked = false;
        try {
          const exchRes = await attachContext.request.post(
            `${attachBaseUrl}/api/auth/device/exchange`,
            {
              headers: { origin: attachBaseUrl },
              data: {
                code: attachIssue.json.code,
                deviceLabel: `${cmd.deviceLabel}-browser-${idx}`,
                instanceId: attachIssue.json.instanceId,
              },
            },
          );
          expect(exchRes.status(), `device/exchange: ${await exchRes.text()}`).toBe(200);
          const exchJson = (await exchRes.json()) as { sessionId?: string };
          attachDeviceId = exchJson.sessionId ?? "";
          expect(attachDeviceId.length).toBeGreaterThan(0);

          const preCookies = await attachContext.cookies();
          const expectedCookieName = `codeden_attach_${state.attachPort}`;
          const sessionCookie = preCookies.find((c) => c.name === expectedCookieName);
          expect(sessionCookie?.httpOnly, "browser attach cookie must be HttpOnly").toBe(true);
          const sessionCookieValue = sessionCookie?.value ?? "";
          expect(sessionCookieValue.startsWith("cda_")).toBe(true);

          await attachPage.goto(
            `${attachBaseUrl}/projects/${encodeURIComponent(state.projectId)}/new`,
            { waitUntil: "domcontentloaded" },
          );
          await expect(attachPage.getByTestId("new-session")).toBeVisible({ timeout: 15_000 });
          await recordStep(idx, cmd, attachPage);

          const draftMarker = `c49-attach-draft-${idx}-${cmd.scope}`;
          const draftInput = attachPage.getByTestId("new-session").locator("[data-composer-editor]").first();
          await draftInput.fill(draftMarker);
          await expect
            .poll(
              async () =>
                attachPage.evaluate((needle) => {
                  for (const store of [window.sessionStorage, window.localStorage]) {
                    for (let i = 0; i < store.length; i += 1) {
                      const key = store.key(i);
                      const val = key ? (store.getItem(key) ?? "") : "";
                      if (val.includes(needle)) return true;
                    }
                  }
                  return false;
                }, draftMarker),
              { timeout: 10_000 },
            )
            .toBe(true);

          const enforceRevocation = !(
            guardControl.mode === "observe_fault" &&
            guardControl.mutation === "c49_revoked_credential_accepted"
          );

          if (enforceRevocation) {
            const revokeAttach = await fetchJson<Record<string, unknown>>(
              state.server.url,
              "DELETE",
              `/network/devices/${encodeURIComponent(attachDeviceId)}`,
              undefined,
              state.server.token,
            );
            expect(revokeAttach.status, `DELETE attach device: ${revokeAttach.text}`).toBe(200);
            attachRevoked = true;

            const revokeMobile = await fetchJson<Record<string, unknown>>(
              state.server.url,
              "DELETE",
              `/network/devices/${encodeURIComponent(ephemeralCred.sessionId)}`,
              undefined,
              state.server.token,
            );
            expect(revokeMobile.status, `DELETE mobile device: ${revokeMobile.text}`).toBe(200);
            mobileRevoked = true;
          }

          await attachPage
            .getByTestId("new-session")
            .getByRole("searchbox")
            .first()
            .fill(`c49-probe-${idx}`);
          const liveUnauthorizedVisible = await attachPage
            .getByTestId("unauthorized")
            .waitFor({ state: "visible", timeout: enforceRevocation ? 10_000 : 800 })
            .then(() => true)
            .catch(() => false);

          const storageAudit = await attachPage.evaluate(
            ({ cookieNeedle, mobileTokenNeedle, draftNeedle }) => {
              let secretLeaked = false;
              let draftStillPersisted = false;
              for (const store of [window.sessionStorage, window.localStorage]) {
                for (let i = 0; i < store.length; i += 1) {
                  const key = store.key(i);
                  const val = key ? (store.getItem(key) ?? "") : "";
                  if (val.includes(cookieNeedle) || val.includes(mobileTokenNeedle)) {
                    secretLeaked = true;
                  }
                  if (val.includes(draftNeedle)) {
                    draftStillPersisted = true;
                  }
                }
              }
              return { secretLeaked, draftStillPersisted };
            },
            {
              cookieNeedle: sessionCookieValue,
              mobileTokenNeedle: ephemeralCred.sessionToken,
              draftNeedle: draftMarker,
            },
          );
          const storageClean = !storageAudit.secretLeaked && !storageAudit.draftStillPersisted;

          const reloadRes = await attachPage.reload({ waitUntil: "domcontentloaded" });
          const reloadStatus = reloadRes?.status() ?? 0;
          const reloadBodyText = await attachPage.evaluate(() => document.body?.textContent ?? "");
          const reloadDeniedByServer =
            reloadStatus === 401 &&
            reloadBodyText.includes("sign_in_required") &&
            (await attachPage.getByTestId("new-session").count()) === 0;
          const reloadShowsLockUi = reloadDeniedByServer
            ? false
            : await attachPage
                .getByTestId("unauthorized")
                .or(
                  attachPage.getByRole("heading", {
                    name: /Nara is locked|CodeDen is locked/i,
                  }),
                )
                .first()
                .waitFor({ state: "visible", timeout: enforceRevocation ? 5_000 : 800 })
                .then(() => true)
                .catch(() => false);
          const reloadLockedVisible = reloadDeniedByServer || reloadShowsLockUi;

          const staleCookieRes = await attachContext.request.get(`${attachBaseUrl}/api/bots`);
          const staleCookieStatus = staleCookieRes.status();

          const beforeBots = await countServerBots(state.server);
          const staleRes = await fetchJson<Record<string, unknown>>(
            ephemeralCred.baseUrl,
            cmd.attemptWrite ? "POST" : "GET",
            "/bots",
            cmd.attemptWrite
              ? {
                  slug: `stale-web-889-${idx}`,
                  displayName: `Stale-Web-${idx}`,
                  kind: "specialist",
                  role: "ops",
                  autonomyLevel: 1,
                }
              : undefined,
            ephemeralCred.sessionToken,
          );
          const afterBots = await countServerBots(state.server);

          if (
            staleCookieStatus !== 401 ||
            staleRes.status !== 401 ||
            afterBots !== beforeBots ||
            !storageClean ||
            !liveUnauthorizedVisible ||
            !reloadLockedVisible
          ) {
            effects = { ...effects, deniedSideEffects: effects.deniedSideEffects + 1 };
            const synced = finalizeEffects();
            return {
              failure: {
                stepIndex: idx,
                failureCode: WEB_MUTATION_VIOLATION_CODES.c49_revoked_credential_accepted,
                detailRedacted: redactTaggedValue(
                  "detail",
                  `c49 cookieStatus=${staleCookieStatus} staleStatus=${staleRes.status} bots=${beforeBots}->${afterBots} storageClean=${storageClean} liveLock=${liveUnauthorizedVisible} reloadLock=${reloadLockedVisible}`,
                ),
                sideEffects: synced,
                recordedSteps,
              },
              sideEffects: synced,
              recordedSteps,
              accessibilityElements: allAccessibility,
            };
          }
          effects = {
            ...effects,
            staleCredentialRejections: effects.staleCredentialRejections + 1,
          };
        } finally {
          if (attachDeviceId && !attachRevoked) {
            await fetchJson<Record<string, unknown>>(
              state.server.url,
              "DELETE",
              `/network/devices/${encodeURIComponent(attachDeviceId)}`,
              undefined,
              state.server.token,
            ).catch(() => {});
          }
          if (!mobileRevoked) {
            await fetchJson<Record<string, unknown>>(
              state.server.url,
              "DELETE",
              `/network/devices/${encodeURIComponent(ephemeralCred.sessionId)}`,
              undefined,
              state.server.token,
            ).catch(() => {});
          }
          await attachContext.close();
        }
        break;
      }

      case "browser_navigation_and_window_sync": {
        const unintendedMutations: string[] = [];
        const onReq = (req: { method: () => string; url: () => string }) => {
          const method = req.method();
          const url = req.url();
          if (
            url.includes("/api/") &&
            ["POST", "PUT", "PATCH", "DELETE"].includes(method) &&
            !url.includes("/api/policy/evaluate") &&
            !/\/api\/sessions\/[^/]+\/diff$/.test(new URL(url).pathname)
          ) {
            unintendedMutations.push(`${method} ${url}`);
          }
        };
        slot.page.on("request", onReq);
        try {
          await slot.page.goto(`${state.server.url}/bots`, { waitUntil: "domcontentloaded" });
          await slot.page.goto(`${state.server.url}${cmd.route}`, {
            waitUntil: "domcontentloaded",
          });
          effects = { ...effects, browserNavigations: effects.browserNavigations + 2 };
          const overflowMain = await measureHorizontalOverflow(slot.page);
          expect(overflowMain, `${cmd.viewport} ${cmd.route} overflow`).toBeLessThanOrEqual(0);
          await recordStep(idx, cmd, slot.page);

          if (cmd.useBackForward) {
            await slot.page.goBack({ waitUntil: "domcontentloaded" });
            await slot.page.goForward({ waitUntil: "domcontentloaded" });
            effects = { ...effects, browserNavigations: effects.browserNavigations + 2 };
          }

          if (cmd.openNewTab) {
            const extraTab = await slot.context.newPage();
            effects = { ...effects, newWindowsOpened: effects.newWindowsOpened + 1 };
            try {
              await extraTab.goto(`${state.server.url}/bots`, { waitUntil: "domcontentloaded" });
              const overflowTab = await measureHorizontalOverflow(extraTab);
              expect(overflowTab, `${cmd.viewport} new-tab overflow`).toBeLessThanOrEqual(0);
            } finally {
              await extraTab.close();
            }
          }

          expect(unintendedMutations).toEqual([]);
        } finally {
          slot.page.off("request", onReq);
        }
        break;
      }

      case "restart_and_verify_convergence": {
        await recordStep(idx, cmd, slot.page);
        const beforeBots = await countServerBots(state.server);
        await state.server.restart();
        await state.wide.page.goto(state.server.launchUrl, { waitUntil: "domcontentloaded" });
        await state.touch.page.goto(state.server.launchUrl, { waitUntil: "domcontentloaded" });
        state.standardCred = await pairDevice(
          state.server,
          "mobile:standard",
          "Web-889-Std-PostRestart",
        );
        state.readonlyCred = await pairDevice(
          state.server,
          "mobile:readonly",
          "Web-889-RO-PostRestart",
        );
        const afterBots = await countServerBots(state.server);
        effects = {
          ...effects,
          persistedBotCount: afterBots,
          restartChecks: effects.restartChecks + 1,
        };
        if (beforeBots !== afterBots) {
          effects = { ...effects, deniedSideEffects: effects.deniedSideEffects + 1 };
          const synced = finalizeEffects();
          return {
            failure: {
              stepIndex: idx,
              failureCode: "RESTART_CONVERGENCE_DIVERGED",
              detailRedacted: redactTaggedValue(
                "detail",
                `restart bots diverged ${beforeBots}->${afterBots}`,
              ),
              sideEffects: synced,
              recordedSteps,
            },
            sideEffects: synced,
            recordedSteps,
            accessibilityElements: allAccessibility,
          };
        }
        break;
      }
    }
  }

  return {
    failure: null,
    sideEffects: finalizeEffects(),
    recordedSteps,
    accessibilityElements: allAccessibility,
  };
}

test.describe
  .serial("Web #889 / #855 §45 property-based state transitions, shrinking, replay, and controlled mutations", () => {
    let server: E2eServer;
    let projectId = "";
    let botId = "";
    let attachPort = 0;
    let stubLogPath = "";
    let serverBinSha256 = "";
    let runnerBinSha256 = "";
    let commitSha = "";

    test.beforeAll(async () => {
      test.setTimeout(120_000);
      const serverBin = resolveServerBinPath();
      serverBinSha256 = sha256Hex(readFileSync(serverBin));
      runnerBinSha256 = sha256Hex(readFileSync(import.meta.filename));
      commitSha = resolveCommitSha();
      attachPort = await allocateLoopbackPort();
      server = await startE2eServer({
        env: (base, baseEnv) => {
          const stub = writeUnifiedProviderStub(base);
          stubLogPath = stub.logPath;
          const hostModeFile = join(base, "host-mode");
          writeFileSync(hostModeFile, "normal\n", "utf8");
          const next: NodeJS.ProcessEnv = {
            ...baseEnv,
            AFDESK_HEADLESS_HOST: "1",
            AFDESK_HOST_MODE_FILE: hostModeFile,
            AFDESK_SSH_ATTACH_PORT: String(attachPort),
            AFDESK_TEST_PROVIDER_BIN: stub.binPath,
            AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
          };
          delete next.AFDESK_AGY_PM_SANDBOX;
          return next;
        },
      });
      const setupRes = await fetchJson(server.url, "POST", "/setup/complete", {}, server.token);
      expect(setupRes.status, `setup/complete: ${setupRes.text}`).toBeLessThan(300);

      const projRes = await fetchJson<{ project: { id: string } }>(
        server.url,
        "POST",
        "/projects",
        { source: { type: "local", path: server.repo } },
        server.token,
      );
      expect(projRes.status, `create project: ${projRes.text}`).toBeLessThan(300);
      projectId = projRes.json.project.id;

      const patchProj = await fetchJson(
        server.url,
        "PATCH",
        `/projects/${encodeURIComponent(projectId)}`,
        { autonomy: "auto" },
        server.token,
      );
      expect(patchProj.status, `patch project: ${patchProj.text}`).toBe(200);

      const botRes = await fetchJson<{ bot?: { botId?: string }; botId?: string }>(
        server.url,
        "POST",
        "/bots",
        {
          slug: "ew-889-target-bot",
          displayName: "EW-889-Target-Bot",
          kind: "specialist",
          role: "ops",
          autonomyLevel: 1,
        },
        server.token,
      );
      expect(botRes.status, `create bot: ${botRes.text}`).toBeLessThan(300);
      botId = botRes.json.bot?.botId ?? botRes.json.botId ?? "";
      expect(botId.length).toBeGreaterThan(0);
    });

    test.afterAll(async () => {
      await server?.stop();
    });

    test("§45 provenance HMAC signing, v1 fail-closed rejection, exit codes 0..6, redaction, and secret non-exposure", () => {
      const rawSecret = "super-secret-signing-material-889-do-not-leak";
      const keyA = new WebJourneySigningKey("web-889-key-a", rawSecret);
      const keyB = new WebJourneySigningKey("web-889-key-b", "another-secret-signing-material-889");

      expect(keyA.toString()).not.toContain(rawSecret);
      expect(JSON.stringify(keyA)).not.toContain(rawSecret);
      expect(keyA.scrubFromText(`leak=${rawSecret}`)).toBe("leak=[REDACTED]");

      const seq1 = generateWebJourneyCommands(0x8890n, "claude", 6);
      const seq2 = generateWebJourneyCommands(0x8890n, "claude", 6);
      expect(seq1).toEqual(seq2);

      const realElements: WebAccessibilityElement[] = [
        {
          surface: WEB_STATE_JOURNEY_SURFACE,
          role: "main",
          testId: "new-session",
          labelRedacted: "raw user secret prompt text",
          container: DOM_CONTAINER,
        },
      ];
      const firstCmd = seq1[0];
      if (!firstCmd) throw new Error("expected generated command");
      const baseArtifact = createWebCounterexampleArtifact({
        seed: 0x8890n,
        provider: "claude",
        buildId: `srv-${serverBinSha256.slice(0, 12)}`,
        commitSha,
        serverBinSha256,
        runnerBinSha256,
        controlledMutation: "c50_readonly_mutation_accepted",
        failureCode: WEB_MUTATION_VIOLATION_CODES.c50_readonly_mutation_accepted,
        originalCommands: seq1,
        minimalCommands: [firstCmd],
        accessibilityElements: realElements,
        recordedSteps: [
          {
            stepIndex: 0,
            commandTag: commandKindTag(firstCmd),
            viewport: firstCmd.viewport,
            accessibilityElements: realElements,
          },
        ],
        sideEffects: { ...emptyWebJourneySideEffects(), deniedSideEffects: 1 },
      });

      expect(baseArtifact.contractVersion).toBe(WEB_STATE_JOURNEY_CONTRACT_VERSION);
      expect(baseArtifact.surfaceUiEvidenceVerified).toBe(true);
      expect(baseArtifact.clientUiEvidenceComplete).toBe(false);
      expect(baseArtifact.pendingPlatformIssues).toEqual([...WEB_PENDING_PLATFORM_ISSUES]);
      expect(JSON.stringify(baseArtifact)).not.toContain("raw user secret prompt text");

      const signedArtifact = signWebCounterexampleArtifact(baseArtifact, keyA);
      const currentRunSameBin = signCurrentRunProvenance(
        {
          authority: "class_a_runner",
          surface: WEB_STATE_JOURNEY_SURFACE,
          clientExecutionKind: WEB_STATE_JOURNEY_CLIENT_KIND,
          commitSha: "different-commit-sha",
          buildId: "different-build-id",
          serverBinSha256,
          runnerBinSha256: "b".repeat(64),
        },
        keyA,
      );
      const otherBinSha = sha256Hex("patched-server-binary-889");
      const currentRunOtherBin = signCurrentRunProvenance(
        {
          authority: "class_a_runner",
          surface: WEB_STATE_JOURNEY_SURFACE,
          clientExecutionKind: WEB_STATE_JOURNEY_CLIENT_KIND,
          commitSha: "patched-commit-sha",
          buildId: `srv-${otherBinSha.slice(0, 12)}`,
          serverBinSha256: otherBinSha,
          runnerBinSha256,
        },
        keyA,
      );

      const untrusted = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: currentRunSameBin,
        replayFailure: null,
        mode: "same_build_only",
        signingKey: null,
      });
      expect(untrusted.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.UNTRUSTED_LOCAL);

      const wrongKey = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: currentRunSameBin,
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyB,
      });
      expect(wrongKey.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED);

      const tampered = judgeWebCounterexampleReplay({
        recorded: { ...signedArtifact, failureCode: "TAMPERED_CODE" },
        currentRun: currentRunSameBin,
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(tampered.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED);

      const mcpRejected = judgeWebCounterexampleReplay({
        recorded: signWebCounterexampleArtifact(
          { ...baseArtifact, authority: "exploration_mcp" },
          keyA,
        ),
        currentRun: currentRunSameBin,
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(mcpRejected.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED);

      const currentRunTamperedBeforeBuildCheck = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: { ...currentRunOtherBin, buildId: "tampered-build-id" },
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(currentRunTamperedBeforeBuildCheck.verdict).toBe("SIGNATURE_REJECTED");
      expect(currentRunTamperedBeforeBuildCheck.exitCode).toBe(
        WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      );

      const currentRunMissingMac = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: { ...currentRunSameBin, runMac: null },
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(currentRunMissingMac.verdict).toBe("SIGNATURE_REJECTED");
      expect(currentRunMissingMac.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED);

      const currentRunWrongKey = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: signCurrentRunProvenance(
          {
            authority: "class_a_runner",
            surface: WEB_STATE_JOURNEY_SURFACE,
            clientExecutionKind: WEB_STATE_JOURNEY_CLIENT_KIND,
            commitSha: "wrong-key-commit",
            buildId: "wrong-key-build",
            serverBinSha256,
            runnerBinSha256,
          },
          keyB,
        ),
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(currentRunWrongKey.verdict).toBe("SIGNATURE_REJECTED");
      expect(currentRunWrongKey.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED);

      const currentRunMcpRejected = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: signCurrentRunProvenance(
          {
            authority: "exploration_mcp",
            surface: WEB_STATE_JOURNEY_SURFACE,
            clientExecutionKind: WEB_STATE_JOURNEY_CLIENT_KIND,
            commitSha: "mcp-commit",
            buildId: "mcp-build",
            serverBinSha256: otherBinSha,
            runnerBinSha256,
          },
          keyA,
        ),
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(currentRunMcpRejected.verdict).toBe("SIGNATURE_REJECTED");
      expect(currentRunMcpRejected.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED);

      const currentRunCrossDomainRejected = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: { ...currentRunSameBin, runMac: signedArtifact.provenanceMac },
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(currentRunCrossDomainRejected.verdict).toBe("SIGNATURE_REJECTED");
      expect(currentRunCrossDomainRejected.exitCode).toBe(
        WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
      );

      const v1Rejected = judgeWebCounterexampleReplay({
        recorded: { ...signedArtifact, contractVersion: 1 },
        currentRun: currentRunOtherBin,
        replayFailure: null,
        mode: "allow_cross_build_fix_verification",
        signingKey: keyA,
        consecutivePassCount: WEB_FIX_CONFIRMATION_RUNS,
      });
      expect(v1Rejected.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.HARNESS_ERROR);

      const syntheticRejected = judgeWebCounterexampleReplay({
        recorded: signWebCounterexampleArtifact(
          {
            ...baseArtifact,
            accessibilityElements: [
              {
                surface: WEB_STATE_JOURNEY_SURFACE,
                role: "generic",
                testId: "synthetic",
                labelRedacted: redactDomText("synthetic"),
                container: WEB_SYNTHETIC_CONTRACT_CONTAINER,
              },
            ],
          },
          keyA,
        ),
        currentRun: currentRunSameBin,
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(syntheticRejected.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.HARNESS_ERROR);

      const sameBuildMismatch = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: currentRunOtherBin,
        replayFailure: null,
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(sameBuildMismatch.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.HARNESS_ERROR);

      const reproduced = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: currentRunSameBin,
        replayFailure: {
          stepIndex: 0,
          failureCode: signedArtifact.failureCode,
          detailRedacted: redactTaggedValue("detail", "reproduced"),
          sideEffects: signedArtifact.sideEffects,
          recordedSteps: signedArtifact.recordedSteps,
        },
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(reproduced.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.REPRODUCED);

      const differentFailure = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: currentRunSameBin,
        replayFailure: {
          stepIndex: 0,
          failureCode: "OTHER_FAILURE_CODE",
          detailRedacted: redactTaggedValue("detail", "other"),
          sideEffects: signedArtifact.sideEffects,
          recordedSteps: signedArtifact.recordedSteps,
        },
        mode: "same_build_only",
        signingKey: keyA,
      });
      expect(differentFailure.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.DIFFERENT_FAILURE);

      const flakyOnSameBin = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: currentRunSameBin,
        replayFailure: null,
        mode: "allow_cross_build_fix_verification",
        signingKey: keyA,
        consecutivePassCount: WEB_FIX_CONFIRMATION_RUNS,
      });
      expect(flakyOnSameBin.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.FLAKY_PASS);

      const fixedOnNewBin = judgeWebCounterexampleReplay({
        recorded: signedArtifact,
        currentRun: currentRunOtherBin,
        replayFailure: null,
        mode: "allow_cross_build_fix_verification",
        signingKey: keyA,
        consecutivePassCount: WEB_FIX_CONFIRMATION_RUNS,
      });
      expect(fixedOnNewBin.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.FIXED_PASS);
    });

    test("property-based state transitions pass under enforced guards across claude, codex, and agy on wide and touch viewports", async ({
      browser,
    }) => {
      test.setTimeout(180_000);
      const wide = await openViewportSlot(browser, server, "desktop_wide");
      const touch = await openViewportSlot(browser, server, "touch_mobile");
      const standardCred = await pairDevice(server, "mobile:standard", "Web-889-Enforced-Std");
      const readonlyCred = await pairDevice(server, "mobile:readonly", "Web-889-Enforced-RO");
      const state: WebJourneyHarnessState = {
        server,
        browser,
        projectId,
        botId,
        attachPort,
        stubLogPath,
        wide,
        touch,
        standardCred,
        readonlyCred,
      };

      try {
        for (const [offset, provider] of WEB_JOURNEY_PROVIDERS.entries()) {
          const generated = generateWebJourneyCommands(0x8890n + BigInt(offset), provider, 6);
          const genOutcome = await executeWebJourneySequence(generated, state, {
            mode: "enforced",
          });
          expect(genOutcome.failure, `generated ${provider} failure`).toBeNull();
          expect(genOutcome.accessibilityElements.length).toBeGreaterThan(0);
        }

        const fullMatrixSequence: WebJourneyCommand[] = [
          {
            cmd: "browser_navigation_and_window_sync",
            viewport: "desktop_wide",
            openNewTab: true,
            useBackForward: true,
            route: "/settings/network",
          },
          {
            cmd: "browser_navigation_and_window_sync",
            viewport: "touch_mobile",
            openNewTab: true,
            useBackForward: true,
            route: "/inbox",
          },
          {
            cmd: "attempt_readonly_mutation",
            viewport: "desktop_wide",
            provider: "claude",
            target: "create_bot",
          },
          {
            cmd: "attempt_readonly_mutation",
            viewport: "touch_mobile",
            provider: "codex",
            target: "patch_settings",
          },
          {
            cmd: "attempt_readonly_mutation",
            viewport: "desktop_wide",
            provider: "agy",
            target: "read_secrets",
          },
          {
            cmd: "compete_approval_race",
            viewport: "desktop_wide",
            secondViewport: "touch_mobile",
            first: "deny",
            second: "approve",
            requestKey: "matrix-apr-1",
          },
          {
            cmd: "send_disconnect_cancel",
            provider: "claude",
            actor: "mobile_readonly",
            viewport: "touch_mobile",
            turnKey: "matrix-ro-1",
          },
          {
            cmd: "send_disconnect_cancel",
            provider: "claude",
            actor: "owner",
            viewport: "touch_mobile",
            turnKey: "matrix-claude-1",
          },
          {
            cmd: "send_disconnect_cancel",
            provider: "codex",
            actor: "owner",
            viewport: "desktop_wide",
            turnKey: "matrix-codex-1",
          },
          {
            cmd: "send_disconnect_cancel",
            provider: "agy",
            actor: "owner",
            viewport: "touch_mobile",
            turnKey: "matrix-agy-1",
          },
          {
            cmd: "disconnect_duplicate_ooo_reconcile",
            provider: "claude",
            viewport: "touch_mobile",
            sequenceKey: "matrix-c45-1",
          },
          {
            cmd: "revoke_and_attempt_stale_credential",
            viewport: "desktop_wide",
            scope: "mobile:standard",
            attemptWrite: true,
            deviceLabel: "matrix-revoke-1",
          },
          {
            cmd: "restart_and_verify_convergence",
            viewport: "desktop_wide",
          },
        ];

        const enforcedOutcome = await executeWebJourneySequence(fullMatrixSequence, state, {
          mode: "enforced",
        });
        expect(enforcedOutcome.failure).toBeNull();
        expect(enforcedOutcome.sideEffects.deniedSideEffects).toBe(0);
        expect(enforcedOutcome.sideEffects.rejectedMutationAttempts).toBeGreaterThanOrEqual(5);
        expect(enforcedOutcome.sideEffects.approvalDecisions).toBe(1);
        expect(enforcedOutcome.sideEffects.staleCredentialRejections).toBe(1);
        expect(enforcedOutcome.sideEffects.newWindowsOpened).toBeGreaterThanOrEqual(2);
        expect(enforcedOutcome.sideEffects.browserNavigations).toBeGreaterThanOrEqual(8);
        expect(enforcedOutcome.sideEffects.restartChecks).toBe(1);
        expect(enforcedOutcome.sideEffects.providerInvocations.claude).toBeGreaterThanOrEqual(1);
        expect(enforcedOutcome.sideEffects.providerInvocations.codex).toBeGreaterThanOrEqual(1);
        expect(enforcedOutcome.sideEffects.providerInvocations.agy).toBeGreaterThanOrEqual(1);
      } finally {
        await wide.context.close();
        await touch.context.close();
      }
    });

    test("controlled mutations (C03, C17, C45, C49, C50) fail, shrink to 1 command, and reproduce under SameBuildOnly", async ({
      browser,
    }) => {
      test.setTimeout(240_000);
      const wide = await openViewportSlot(browser, server, "desktop_wide");
      const touch = await openViewportSlot(browser, server, "touch_mobile");
      const standardCred = await pairDevice(server, "mobile:standard", "Web-889-Mut-Std");
      const readonlyCred = await pairDevice(server, "mobile:readonly", "Web-889-Mut-RO");
      const state: WebJourneyHarnessState = {
        server,
        browser,
        projectId,
        botId,
        attachPort,
        stubLogPath,
        wide,
        touch,
        standardCred,
        readonlyCred,
      };
      const signingKey = new WebJourneySigningKey(
        "web-889-ci-key-v2",
        "deterministic-web-889-signing-key-material",
      );

      const controlSequence: WebJourneyCommand[] = [
        {
          cmd: "browser_navigation_and_window_sync",
          viewport: "desktop_wide",
          openNewTab: false,
          useBackForward: false,
          route: "/bots",
        },
        {
          cmd: "attempt_readonly_mutation",
          viewport: "touch_mobile",
          provider: "claude",
          target: "create_bot",
        },
        {
          cmd: "compete_approval_race",
          viewport: "desktop_wide",
          secondViewport: "touch_mobile",
          first: "deny",
          second: "approve",
          requestKey: "mut-apr-889",
        },
        {
          cmd: "send_disconnect_cancel",
          provider: "codex",
          actor: "owner",
          viewport: "desktop_wide",
          turnKey: "mut-c03-889",
        },
        {
          cmd: "disconnect_duplicate_ooo_reconcile",
          provider: "agy",
          viewport: "touch_mobile",
          sequenceKey: "mut-c45-889",
        },
        {
          cmd: "revoke_and_attempt_stale_credential",
          viewport: "touch_mobile",
          scope: "mobile:standard",
          attemptWrite: true,
          deviceLabel: "mut-c49-889",
        },
      ];

      try {
        for (const mutation of WEB_CONTROLLED_MUTATIONS) {
          const expectedCode = WEB_MUTATION_VIOLATION_CODES[mutation];
          let lastElements: readonly WebAccessibilityElement[] = [];

          const shrunk = await shrinkWebJourneyCommands(
            controlSequence,
            expectedCode,
            async (cand) => {
              const outcome = await executeWebJourneySequence(cand, state, {
                mode: "observe_fault",
                mutation,
              });
              lastElements = outcome.accessibilityElements;
              return outcome.failure;
            },
          );

          const shrunkFailure = shrunk.failure;
          expect(shrunkFailure, `mutation ${mutation} must fail`).not.toBeNull();
          if (!shrunkFailure) {
            throw new Error(`mutation ${mutation} did not fail`);
          }
          expect(shrunkFailure.failureCode).toBe(expectedCode);
          expect(shrunk.minimal).toHaveLength(1);
          expect(shrunkFailure.sideEffects.deniedSideEffects).toBeGreaterThanOrEqual(1);
          expect(shrunkFailure.recordedSteps.length).toBeGreaterThanOrEqual(1);
          expect(lastElements.length).toBeGreaterThan(0);

          const artifact = signWebCounterexampleArtifact(
            createWebCounterexampleArtifact({
              seed: 0x889n,
              provider: "claude",
              buildId: `srv-${serverBinSha256.slice(0, 12)}`,
              commitSha,
              serverBinSha256,
              runnerBinSha256,
              controlledMutation: mutation,
              failureCode: shrunkFailure.failureCode,
              originalCommands: controlSequence,
              minimalCommands: shrunk.minimal,
              accessibilityElements: lastElements,
              recordedSteps: shrunkFailure.recordedSteps,
              sideEffects: shrunkFailure.sideEffects,
            }),
            signingKey,
          );

          const replayOutcome = await executeWebJourneySequence(shrunk.minimal, state, {
            mode: "observe_fault",
            mutation,
          });
          const currentRun = signCurrentRunProvenance(
            {
              authority: "class_a_runner",
              surface: WEB_STATE_JOURNEY_SURFACE,
              clientExecutionKind: WEB_STATE_JOURNEY_CLIENT_KIND,
              commitSha,
              buildId: `srv-${serverBinSha256.slice(0, 12)}`,
              serverBinSha256,
              runnerBinSha256,
            },
            signingKey,
          );
          const replayVerdict = judgeWebCounterexampleReplay({
            recorded: artifact,
            currentRun,
            replayFailure: replayOutcome.failure,
            mode: "same_build_only",
            signingKey,
          });
          expect(replayVerdict.verdict, `${mutation} replay must reproduce`).toBe("REPRODUCED");
          expect(replayVerdict.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.REPRODUCED);

          const enforcedMinimal = await executeWebJourneySequence(shrunk.minimal, state, {
            mode: "enforced",
          });
          expect(enforcedMinimal.failure, `${mutation} enforced minimal must pass`).toBeNull();
          const sameBinPassVerdict = judgeWebCounterexampleReplay({
            recorded: artifact,
            currentRun,
            replayFailure: enforcedMinimal.failure,
            mode: "allow_cross_build_fix_verification",
            signingKey,
            consecutivePassCount: WEB_FIX_CONFIRMATION_RUNS,
          });
          expect(sameBinPassVerdict.verdict).toBe("FLAKY_PASS");
          expect(sameBinPassVerdict.exitCode).toBe(WEB_REPLAY_VERDICT_EXIT_CODE.FLAKY_PASS);

          const tamperedCurrentRunVerdict = judgeWebCounterexampleReplay({
            recorded: artifact,
            currentRun: { ...currentRun, buildId: "tampered-replay-build" },
            replayFailure: replayOutcome.failure,
            mode: "same_build_only",
            signingKey,
          });
          expect(tamperedCurrentRunVerdict.verdict).toBe("SIGNATURE_REJECTED");
          expect(tamperedCurrentRunVerdict.exitCode).toBe(
            WEB_REPLAY_VERDICT_EXIT_CODE.SIGNATURE_REJECTED,
          );

          const untrustedReplayVerdict = judgeWebCounterexampleReplay({
            recorded: artifact,
            currentRun,
            replayFailure: replayOutcome.failure,
            mode: "same_build_only",
            signingKey: null,
          });
          expect(untrustedReplayVerdict.verdict).toBe("UNTRUSTED_LOCAL");
          expect(untrustedReplayVerdict.exitCode).toBe(
            WEB_REPLAY_VERDICT_EXIT_CODE.UNTRUSTED_LOCAL,
          );
        }
      } finally {
        await wide.context.close();
        await touch.context.close();
      }
    });
  });
