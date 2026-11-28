import { spawn } from "node:child_process";
import { existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import net from "node:net";
import { join } from "node:path";
import { expect } from "vitest";
import { REPO_ROOT, TEST_DIR, TOKEN, VERIFIER_BIN } from "./rust-api-shadow-process";

export const WAVE0_CASSETTE_PATH = join(TEST_DIR, "fixtures/rust-api-wave0-cassette.jsonl");
export const BOOTHOLD_CASSETTE_PATH = join(
  TEST_DIR,
  "fixtures/rust-api-wave0-boothold-cassette.jsonl",
);

export interface ShadowMismatch {
  case_id: string;
  kind: string;
  path: string;
  legacy: string;
  candidate: string;
  fingerprint: string;
}

export interface ShadowDiffReport {
  ok: boolean;
  total: number;
  matched: number;
  mismatched: number;
  mismatches: ShadowMismatch[];
  fingerprints: Record<string, number>;
}

export interface RawHttpResponse {
  statusLine: string;
  headers: Record<string, string>;
  body: string;
}

export async function runShadowVerifier(opts: {
  legacyUrl: string;
  candidateUrl: string;
  cassettePath: string;
  tokenFile: string;
}): Promise<{ exitCode: number; report: ShadowDiffReport; stderr: string }> {
  return new Promise((resolveRun, rejectRun) => {
    const child = spawn(
      VERIFIER_BIN,
      [
        "replay",
        "--legacy",
        opts.legacyUrl,
        "--candidate",
        opts.candidateUrl,
        "--cassette",
        opts.cassettePath,
        "--token-file",
        opts.tokenFile,
      ],
      {
        cwd: REPO_ROOT,
        stdio: ["ignore", "pipe", "pipe"],
      },
    );

    let stdout = "";
    let stderr = "";

    child.stdout?.setEncoding("utf8");
    child.stdout?.on("data", (chunk: string) => {
      stdout += chunk;
    });

    child.stderr?.setEncoding("utf8");
    child.stderr?.on("data", (chunk: string) => {
      stderr += chunk;
    });

    child.once("error", (err) => {
      rejectRun(err);
    });

    child.once("close", (code) => {
      try {
        const report = JSON.parse(stdout) as ShadowDiffReport;
        resolveRun({ exitCode: code ?? -1, report, stderr });
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        rejectRun(
          new Error(
            `Failed to parse af-shadow-verifier JSON (${message}); exit=${String(code)}\nstdout: ${stdout}\nstderr: ${stderr}`,
          ),
        );
      }
    });
  });
}

export async function sendRawRequest(port: number, payload: Buffer): Promise<RawHttpResponse> {
  return new Promise((resolveRaw, rejectRaw) => {
    const socket = net.connect(port, "127.0.0.1", () => {
      socket.write(payload);
    });
    const chunks: Buffer[] = [];
    socket.on("data", (chunk: Buffer) => {
      chunks.push(chunk);
    });
    socket.on("error", rejectRaw);
    socket.on("end", () => {
      const raw = Buffer.concat(chunks).toString("utf8");
      const sepIdx = raw.indexOf("\r\n\r\n");
      const head = sepIdx >= 0 ? raw.slice(0, sepIdx) : raw;
      const body = sepIdx >= 0 ? raw.slice(sepIdx + 4) : "";
      const lines = head.split("\r\n");
      const statusLine = lines[0] ?? "";
      const headers: Record<string, string> = {};
      for (const line of lines.slice(1)) {
        const colon = line.indexOf(":");
        if (colon > 0) {
          headers[line.slice(0, colon).trim().toLowerCase()] = line.slice(colon + 1).trim();
        }
      }
      resolveRaw({ statusLine, headers, body });
    });
  });
}

export function buildNonAsciiOriginRequest(port: number, token = TOKEN): Buffer {
  return Buffer.concat([
    Buffer.from(
      `GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nAuthorization: Bearer ${token}\r\nOrigin: http://`,
    ),
    Buffer.from([0x80]),
    Buffer.from("evil.example\r\nConnection: close\r\n\r\n"),
  ]);
}

export function writeCassetteLines(filePath: string, entries: readonly unknown[]): string {
  const body = entries.map((entry) => JSON.stringify(entry)).join("\n");
  writeFileSync(filePath, `${body}\n`, "utf8");
  return filePath;
}

export function countCassetteCases(cassettePath: string): number {
  const raw = readFileSync(cassettePath, "utf8");
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0).length;
}

export function loadBootHoldBlockedCases(): Array<{ id: string; path: string }> {
  const raw = readFileSync(BOOTHOLD_CASSETTE_PATH, "utf8");
  const out: Array<{ id: string; path: string }> = [];
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const parsed = JSON.parse(trimmed) as { id: string; method?: string; path: string };
    if (parsed.method === "POST" && parsed.path !== "/api/host/resume") {
      out.push({ id: parsed.id, path: parsed.path });
    }
  }
  return out;
}

export async function assertResume502ByteParity(opts: {
  legacyUrl: string;
  candidateUrl: string;
  cassettePath: string;
  tokenFile: string;
  expectedMessage: string;
}): Promise<void> {
  const diff = await runShadowVerifier({
    legacyUrl: opts.legacyUrl,
    candidateUrl: opts.candidateUrl,
    cassettePath: opts.cassettePath,
    tokenFile: opts.tokenFile,
  });
  expect(diff.exitCode).toBe(0);
  expect(diff.report.ok).toBe(true);
  expect(diff.report.total).toBe(1);
  expect(diff.report.matched).toBe(1);
  expect(diff.report.mismatched).toBe(0);

  const resumeReq = { method: "POST", headers: { authorization: `Bearer ${TOKEN}` } };
  const [tsRes, rustRes] = await Promise.all([
    fetch(`${opts.legacyUrl}/api/host/resume`, resumeReq),
    fetch(`${opts.candidateUrl}/api/host/resume`, resumeReq),
  ]);
  const tsText = await tsRes.text();
  const rustText = await rustRes.text();
  expect(tsRes.status).toBe(502);
  expect(rustRes.status).toBe(502);
  expect(rustText).toBe(tsText);

  const parsed = JSON.parse(rustText) as { error: { code: string; message: string } };
  expect(parsed).toEqual({
    error: {
      code: "host_resume_failed",
      message: opts.expectedMessage,
    },
  });
}

interface ParsedSseEvent {
  event: string | null;
  data: Record<string, unknown>;
}

function parseSseEvents(raw: string): ParsedSseEvent[] {
  const events: ParsedSseEvent[] = [];
  for (const block of raw.split(/\r?\n\r?\n/)) {
    const trimmed = block.trim();
    if (!trimmed) continue;
    let eventName: string | null = null;
    const dataLines: string[] = [];
    for (const line of trimmed.split(/\r?\n/)) {
      if (line.startsWith(":")) continue;
      if (line.startsWith("event:")) {
        eventName = line.slice(6).trim();
      } else if (line.startsWith("data:")) {
        dataLines.push(line.slice(5).trimStart());
      }
    }
    if (dataLines.length === 0) continue;
    const parsed = JSON.parse(dataLines.join("\n")) as Record<string, unknown>;
    expect(typeof parsed.timestamp).toBe("number");
    expect(Number(parsed.timestamp)).toBeGreaterThan(0);
    const { timestamp: _ts, ...rest } = parsed;
    events.push({ event: eventName, data: rest });
  }
  return events;
}

function normalizeHostCsp(csp: string | null, baseUrl: string): string | null {
  if (!csp) return null;
  const host = new URL(baseUrl).host;
  return csp.replaceAll(`ws://${host}`, "ws://<host>").replaceAll(`wss://${host}`, "wss://<host>");
}

interface SseChunkReader {
  read: () => Promise<{ value?: Uint8Array; done: boolean }>;
  cancel: () => Promise<unknown>;
}

async function readWithDeadline(
  reader: SseChunkReader,
  deadline: number,
): Promise<{ value?: Uint8Array; done: boolean }> {
  const remaining = Math.max(1, deadline - Date.now());
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      reader.read(),
      new Promise<never>((_, rejectTimeout) => {
        timer = setTimeout(() => {
          rejectTimeout(new Error("Timed out waiting for live SSE chunk"));
        }, remaining);
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

export async function assertSseStreamParity(opts: {
  legacyUrl: string;
  candidateUrl: string;
}): Promise<void> {
  const createRes = await fetch(`${opts.legacyUrl}/api/bots`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${TOKEN}`,
      "content-type": "application/json",
    },
    body: JSON.stringify({
      slug: `shadow-sse-bot-${Date.now()}`,
      displayName: "Shadow SSE Bot",
      role: "specialist",
    }),
  });
  expect(createRes.status).toBe(201);
  const created = (await createRes.json()) as { bot?: { botId?: string } };
  const botId = created.bot?.botId;
  expect(typeof botId).toBe("string");
  if (!botId) throw new Error("POST /api/bots did not return bot.botId");

  const sseHeaders = { authorization: `Bearer ${TOKEN}`, accept: "text/event-stream" };
  const [tsOnce, rustOnce] = await Promise.all([
    fetch(`${opts.legacyUrl}/api/ag-ui/bots/${botId}/stream?once=1`, { headers: sseHeaders }),
    fetch(`${opts.candidateUrl}/api/ag-ui/bots/${botId}/stream?once=1`, { headers: sseHeaders }),
  ]);

  expect(tsOnce.status).toBe(200);
  expect(rustOnce.status).toBe(200);
  expect(tsOnce.headers.get("content-type")).toBe("text/event-stream; charset=utf-8");
  expect(rustOnce.headers.get("content-type")).toBe("text/event-stream; charset=utf-8");
  expect(rustOnce.headers.get("cache-control")).toBe(tsOnce.headers.get("cache-control"));
  expect(rustOnce.headers.get("x-accel-buffering")).toBe(tsOnce.headers.get("x-accel-buffering"));
  const tsCsp = normalizeHostCsp(tsOnce.headers.get("content-security-policy"), opts.legacyUrl);
  const rustCsp = normalizeHostCsp(
    rustOnce.headers.get("content-security-policy"),
    opts.candidateUrl,
  );
  expect(tsCsp).not.toBeNull();
  expect(rustCsp).toBe(tsCsp);

  const [tsBody, rustBody] = await Promise.all([tsOnce.text(), rustOnce.text()]);
  const tsEvents = parseSseEvents(tsBody);
  const rustEvents = parseSseEvents(rustBody);
  expect(tsEvents.length).toBeGreaterThanOrEqual(1);
  expect(rustEvents).toEqual(tsEvents);

  const controller = new AbortController();
  const liveRes = await fetch(`${opts.candidateUrl}/api/ag-ui/bots/${botId}/stream`, {
    headers: sseHeaders,
    signal: controller.signal,
  });
  expect(liveRes.status).toBe(200);
  expect(liveRes.headers.get("content-type")).toBe("text/event-stream; charset=utf-8");
  const reader = liveRes.body?.getReader();
  if (!reader) throw new Error("Live SSE response body reader unavailable");
  let nextRead: Promise<{ value?: Uint8Array; done: boolean }> | undefined;
  try {
    const decoder = new TextDecoder();
    let buffer = "";
    const deadline = Date.now() + 5_000;
    while (!buffer.includes("\n\n") && Date.now() < deadline) {
      const chunk = await readWithDeadline(reader, deadline);
      expect(chunk.done).toBe(false);
      buffer += decoder.decode(chunk.value, { stream: true });
    }
    const liveEvents = parseSseEvents(buffer);
    expect(liveEvents.length).toBeGreaterThanOrEqual(1);
    expect(liveEvents[0]?.data.type).toBe("STATE_SNAPSHOT");

    const holdUntil = Date.now() + 150;
    while (Date.now() < holdUntil) {
      const pendingRead = reader.read();
      nextRead = pendingRead;
      let holdTimer: ReturnType<typeof setTimeout> | undefined;
      const holdOutcome = await Promise.race([
        pendingRead.then((res) => ({ kind: "read" as const, res })),
        new Promise<{ kind: "open" }>((resolveHold) => {
          holdTimer = setTimeout(
            () => resolveHold({ kind: "open" }),
            Math.max(1, holdUntil - Date.now()),
          );
        }),
      ]).finally(() => {
        if (holdTimer !== undefined) clearTimeout(holdTimer);
      });
      if (holdOutcome.kind === "open") break;
      expect(holdOutcome.res.done).toBe(false);
    }
  } finally {
    controller.abort();
    await reader.cancel().catch((err: unknown) => {
      if (err instanceof Error && err.name === "AbortError") return;
      throw err;
    });
    await nextRead?.catch((err: unknown) => {
      if (err instanceof Error && err.name === "AbortError") return;
      throw err;
    });
  }
}

export function assertShadowLogRedacted(
  shadowLog: string,
  forbiddenSecrets: readonly string[],
  requiredPathPrefixes: readonly string[] = [],
): void {
  expect(existsSync(shadowLog)).toBe(true);
  if (process.platform !== "win32") {
    expect(statSync(shadowLog).mode & 0o777).toBe(0o600);
  }
  const shadowText = readFileSync(shadowLog, "utf8");
  for (const secret of forbiddenSecrets) {
    expect(shadowText).not.toContain(secret);
  }
  const entries = shadowText
    .trim()
    .split(/\r?\n/)
    .filter(Boolean)
    .map((line) => JSON.parse(line) as { path?: unknown });
  for (const entry of entries) {
    expect(entry).not.toHaveProperty("body");
  }
  for (const prefix of requiredPathPrefixes) {
    expect(entries.some((e) => typeof e.path === "string" && e.path.startsWith(prefix))).toBe(true);
  }
}
