import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it } from "vitest";
import { MediaSlotLedger } from "../content/media-slot-ledger";
import { createDiskArtifactVault } from "../p45-wiring/adapters";
import { buildSyntheticPng } from "./fixtures/synthetic-media";
import {
  createMediaAdapterContext,
  createMediaArtifactSink,
  type MediaAdapter,
} from "./media-adapter";
import { computeMediaStepArtifactSha256, executeBotMediaStep } from "./media-step";
import { createVeniceMediaAdapter } from "./venice-adapter";

interface LoopbackFixture {
  readonly server: Server;
  readonly baseUrl: string;
  readonly close: () => Promise<void>;
}

async function startLoopbackServer(
  handler: (req: IncomingMessage, res: ServerResponse, bodyText: string) => void,
): Promise<LoopbackFixture> {
  const server = createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on("data", (chunk: Buffer) => chunks.push(chunk));
    req.on("end", () => {
      handler(req, res, Buffer.concat(chunks).toString("utf8"));
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  return {
    server,
    baseUrl: `http://127.0.0.1:${port}`,
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
}

const tempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "af-media-step-test-"));
  tempDirs.push(dir);
  return dir;
}

function createMcpTasksTable(db: DatabaseSync): void {
  db.exec(`
    CREATE TABLE IF NOT EXISTS bot_mcp_tasks (
      server_id TEXT NOT NULL,
      task_id TEXT NOT NULL,
      bot_id TEXT NOT NULL,
      run_id TEXT NOT NULL,
      status TEXT NOT NULL,
      terminal_at INTEGER,
      PRIMARY KEY (server_id, task_id)
    );
  `);
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

const INTENT_SHA = "1".repeat(64);

describe("media-step", () => {
  it("computes deterministic pre-generation artifactSha256", () => {
    const shaA = computeMediaStepArtifactSha256({
      runId: "run-1",
      seq: 0,
      adapter: "venice",
      model: "synthetic-video-model",
      params: { kind: "video", duration: "5s", resolution: "720p", audio: true },
      prompt: "sunrise over mountains",
    });
    const shaB = computeMediaStepArtifactSha256({
      runId: "run-1",
      seq: 0,
      adapter: "venice",
      model: "synthetic-video-model",
      params: { audio: true, resolution: "720p", duration: "5s", kind: "video" },
      prompt: "sunrise over mountains",
    });
    const shaDifferentSeq = computeMediaStepArtifactSha256({
      runId: "run-1",
      seq: 1,
      adapter: "venice",
      model: "synthetic-video-model",
      params: { kind: "video", duration: "5s", resolution: "720p", audio: true },
      prompt: "sunrise over mountains",
    });

    expect(shaA).toMatch(/^[0-9a-f]{64}$/);
    expect(shaA).toBe(shaB);
    expect(shaA).not.toBe(shaDifferentSeq);
  });

  it("reserves and commits a sync image step and returns media:<id> sha256:<hash>", async () => {
    const png = buildSyntheticPng(32, 32);
    const pngSha = createHash("sha256").update(png).digest("hex");
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/models?type=image") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ data: [] }));
        return;
      }
      expect(req.url).toBe("/api/v1/image/generate");
      res.writeHead(200, { "Content-Type": "image/png", "X-Venice-Request-Id": "rcpt-img-1" });
      res.end(png);
    });

    try {
      const db = new DatabaseSync(":memory:");
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
      const vault = createDiskArtifactVault(createTempDir());
      const tmpDir = createTempDir();
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const endpoint = `${fixture.baseUrl}/api/v1`;
      const ctx = createMediaAdapterContext({ endpoint, allowLoopback: true, tmpDir });

      const result = await executeBotMediaStep({
        db,
        ledger,
        adapter: createVeniceMediaAdapter(),
        ctx,
        sink,
        botId: "bot-media-1",
        runId: "run-img-1",
        seq: 0,
        accountId: "acct-venice",
        approvedIntentSha256: INTENT_SHA,
        endpoint,
        model: "synthetic-image-model",
        prompt: "minimal geometric poster",
        params: { kind: "image", estimatedCostMicros: 15_000 },
        budgetCeilingMicros: 500_000,
      });

      expect(result.kind).toBe("sync");
      if (result.kind === "sync") {
        expect(result.receiptId).toBe("rcpt-img-1");
        expect(result.stored.sha256).toBe(pngSha);
        expect(result.outputLine).toBe(`media:${result.effectId} sha256:${pngSha}`);
        const row = ledger.getEffect(result.effectId);
        expect(row?.state).toBe("committed");
        expect(row?.targetChannelOrRecipient).toBe("http-media:venice:synthetic-image-model");
        expect(row?.confirmedCostMicros).toBe(15_000);
        expect(row?.pendingCostMicros).toBe(0);
      }
      expect(ledger.getBudgetUsage("bot-media-1")).toEqual({
        confirmedCostMicros: 15_000,
        pendingCostMicros: 0,
        totalCostMicros: 15_000,
      });
    } finally {
      await fixture.close();
    }
  });

  it("quotes, reserves, and marks submitted for a queued video step", async () => {
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/video/quote") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.35 }));
        return;
      }
      if (req.url === "/api/v1/video/queue") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ queue_id: "queue-vid-42" }));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    try {
      const db = new DatabaseSync(":memory:");
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
      const vault = createDiskArtifactVault(createTempDir());
      const tmpDir = createTempDir();
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const endpoint = `${fixture.baseUrl}/api/v1`;
      const ctx = createMediaAdapterContext({ endpoint, allowLoopback: true, tmpDir });

      const result = await executeBotMediaStep({
        db,
        ledger,
        adapter: createVeniceMediaAdapter(),
        ctx,
        sink,
        botId: "bot-media-2",
        runId: "run-vid-1",
        seq: 0,
        accountId: "acct-venice",
        approvedIntentSha256: INTENT_SHA,
        endpoint,
        model: "synthetic-video-model",
        prompt: "drone flyover of alpine lake",
        params: { kind: "video", duration: "5s", resolution: "720p", audio: true },
        budgetCeilingMicros: 1_000_000,
      });

      expect(result.kind).toBe("queued");
      if (result.kind === "queued") {
        expect(result.remoteJobId).toBe("queue-vid-42");
        const row = ledger.getEffect(result.effectId);
        expect(row?.state).toBe("submitted");
        expect(row?.remoteJobId).toBe("queue-vid-42");
        expect(row?.pendingCostMicros).toBe(350_000);
      }
      expect(ledger.getBudgetUsage("bot-media-2").totalCostMicros).toBe(350_000);
    } finally {
      await fixture.close();
    }
  });

  it("releases reservation (and submitted effect when already submitted) on 4xx rejection, freeing budget", async () => {
    const secret = "sk-media-step-secret-99999";
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/video/quote") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.4 }));
        return;
      }
      res.writeHead(400, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ error: `Bad request with ${secret}` }));
    });

    try {
      const db = new DatabaseSync(":memory:");
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
      const vault = createDiskArtifactVault(createTempDir());
      const tmpDir = createTempDir();
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const endpoint = `${fixture.baseUrl}/api/v1`;
      const ctx = createMediaAdapterContext({
        endpoint,
        authorization: `Bearer ${secret}`,
        allowLoopback: true,
        tmpDir,
      });

      const rejected = await executeBotMediaStep({
        db,
        ledger,
        adapter: createVeniceMediaAdapter(),
        ctx,
        sink,
        botId: "bot-release",
        runId: "run-rel-1",
        seq: 0,
        accountId: "acct-venice",
        approvedIntentSha256: INTENT_SHA,
        endpoint,
        model: "synthetic-video-model",
        prompt: "rejected video prompt",
        params: { kind: "video", duration: "5s" },
        budgetCeilingMicros: 500_000,
      });

      expect(rejected.kind).toBe("rejected");
      if (rejected.kind === "rejected") {
        expect(rejected.httpStatus).toBe(400);
        expect(rejected.code).toBe("http_400");
        expect(rejected.effectId).not.toBeNull();
        if (rejected.effectId !== null) {
          expect(ledger.getEffect(rejected.effectId)?.state).toBe("released");
        }
      }
      expect(JSON.stringify(rejected)).not.toContain(secret);
      expect(ledger.getBudgetUsage("bot-release").totalCostMicros).toBe(0);

      const preSubmittedAdapter: MediaAdapter = {
        id: "pre-sub",
        kinds: ["image"],
        async submit() {
          const rows = ledger.listByRun("run-rel-2");
          const first = rows[0];
          if (first) {
            ledger.markSubmitted(first.effectId, { remoteJobId: "pre-1" });
          }
          return { kind: "rejected", httpStatus: 422, code: "http_422" };
        },
        async poll() {
          return { status: "pending" };
        },
      };

      const rejectedSubmitted = await executeBotMediaStep({
        db,
        ledger,
        adapter: preSubmittedAdapter,
        ctx,
        sink,
        botId: "bot-release",
        runId: "run-rel-2",
        seq: 0,
        accountId: "acct-venice",
        approvedIntentSha256: INTENT_SHA,
        endpoint,
        model: "synthetic-image-model",
        prompt: "pre-submitted then 4xx",
        params: { kind: "image", estimatedCostMicros: 120_000 },
        budgetCeilingMicros: 500_000,
      });

      expect(rejectedSubmitted.kind).toBe("rejected");
      if (rejectedSubmitted.kind === "rejected" && rejectedSubmitted.effectId) {
        expect(ledger.getEffect(rejectedSubmitted.effectId)?.state).toBe("released");
      }
      expect(ledger.getBudgetUsage("bot-release").totalCostMicros).toBe(0);
    } finally {
      await fixture.close();
    }
  });

  it("refuses immediately when same runId has any non-terminal bot_mcp_tasks row", async () => {
    let httpHits = 0;
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/models?type=image") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ data: [] }));
        return;
      }
      httpHits += 1;
      res.writeHead(200, { "Content-Type": "image/png" });
      res.end(buildSyntheticPng(16, 16));
    });

    try {
      const db = new DatabaseSync(":memory:");
      createMcpTasksTable(db);
      db.prepare(
        `INSERT INTO bot_mcp_tasks (server_id, task_id, bot_id, run_id, status, terminal_at)
         VALUES ('srv-1', 'task-1', 'bot-guard', 'run-guard-1', 'working', NULL)`,
      ).run();

      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
      const vault = createDiskArtifactVault(createTempDir());
      const tmpDir = createTempDir();
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const endpoint = `${fixture.baseUrl}/api/v1`;
      const ctx = createMediaAdapterContext({ endpoint, allowLoopback: true, tmpDir });

      const refused = await executeBotMediaStep({
        db,
        ledger,
        adapter: createVeniceMediaAdapter(),
        ctx,
        sink,
        botId: "bot-guard",
        runId: "run-guard-1",
        seq: 0,
        accountId: "acct-venice",
        approvedIntentSha256: INTENT_SHA,
        endpoint,
        model: "synthetic-image-model",
        prompt: "should be refused",
        params: { kind: "image" },
        budgetCeilingMicros: 500_000,
      });

      expect(refused).toMatchObject({
        kind: "refused",
        code: "active_mcp_task_in_run",
      });
      expect(httpHits).toBe(0);
      expect(ledger.listByRun("run-guard-1")).toHaveLength(0);

      db.prepare(
        `UPDATE bot_mcp_tasks SET status = 'completed', terminal_at = 1700000005000
         WHERE server_id = 'srv-1' AND task_id = 'task-1'`,
      ).run();

      const allowed = await executeBotMediaStep({
        db,
        ledger,
        adapter: createVeniceMediaAdapter(),
        ctx,
        sink,
        botId: "bot-guard",
        runId: "run-guard-1",
        seq: 0,
        accountId: "acct-venice",
        approvedIntentSha256: INTENT_SHA,
        endpoint,
        model: "synthetic-image-model",
        prompt: "allowed after mcp task terminates",
        params: { kind: "image" },
        budgetCeilingMicros: 500_000,
      });
      expect(allowed.kind).toBe("sync");
      expect(httpHits).toBe(1);
    } finally {
      await fixture.close();
    }
  });

  it("refuses when bot cumulative budget ceiling would be exceeded", async () => {
    let queueHits = 0;
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/video/quote") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.6 }));
        return;
      }
      queueHits += 1;
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ queue_id: "should-never-run" }));
    });

    try {
      const db = new DatabaseSync(":memory:");
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
      const vault = createDiskArtifactVault(createTempDir());
      const tmpDir = createTempDir();
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const endpoint = `${fixture.baseUrl}/api/v1`;
      const ctx = createMediaAdapterContext({ endpoint, allowLoopback: true, tmpDir });

      const first = ledger.reserveEffect({
        botId: "bot-budget",
        runId: "run-prev",
        slotIndex: 0,
        kind: "video",
        accountId: "acct-venice",
        targetChannelOrRecipient: "venice:synthetic-video-model",
        approvedIntentSha256: INTENT_SHA,
        artifactSha256: "2".repeat(64),
        estimatedCostMicros: 500_000,
        budgetCeilingMicros: 1_000_000,
      });
      expect(first.status).toBe("reserved");

      const refused = await executeBotMediaStep({
        db,
        ledger,
        adapter: createVeniceMediaAdapter(),
        ctx,
        sink,
        botId: "bot-budget",
        runId: "run-over",
        seq: 0,
        accountId: "acct-venice",
        approvedIntentSha256: INTENT_SHA,
        endpoint,
        model: "synthetic-video-model",
        prompt: "over budget video",
        params: { kind: "video", duration: "10s" },
        budgetCeilingMicros: 1_000_000,
      });

      expect(refused).toMatchObject({
        kind: "refused",
        code: "budget_ceiling_exceeded",
      });
      expect(queueHits).toBe(0);
      expect(ledger.listByRun("run-over")).toHaveLength(0);
    } finally {
      await fixture.close();
    }
  });

  it("marks effect uncertain without retry on abort or transport error during submit", async () => {
    let submitAttempts = 0;
    const abortController = new AbortController();
    const fixture = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/video/quote") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.25 }));
        return;
      }
      submitAttempts += 1;
      abortController.abort();
      setTimeout(() => {
        if (!res.writableEnded) {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ queue_id: "too-late" }));
        }
      }, 200);
    });

    try {
      const db = new DatabaseSync(":memory:");
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
      const vault = createDiskArtifactVault(createTempDir());
      const tmpDir = createTempDir();
      const sink = createMediaArtifactSink({ vault, tmpDir });
      const endpoint = `${fixture.baseUrl}/api/v1`;
      const ctx = createMediaAdapterContext({
        endpoint,
        allowLoopback: true,
        tmpDir,
        signal: abortController.signal,
      });

      const result = await executeBotMediaStep({
        db,
        ledger,
        adapter: createVeniceMediaAdapter(),
        ctx,
        sink,
        botId: "bot-abort",
        runId: "run-abort-1",
        seq: 0,
        accountId: "acct-venice",
        approvedIntentSha256: INTENT_SHA,
        endpoint,
        model: "synthetic-video-model",
        prompt: "aborted during submit",
        params: { kind: "video", duration: "5s" },
        budgetCeilingMicros: 1_000_000,
      });

      expect(result.kind).toBe("uncertain");
      if (result.kind === "uncertain") {
        expect(result.code).toBe("transfer_aborted");
        const row = ledger.getEffect(result.effectId);
        expect(row?.state).toBe("uncertain");
        expect(row?.pendingCostMicros).toBe(250_000);
      }
      expect(submitAttempts).toBe(1);
    } finally {
      await fixture.close();
    }
  });

  it("refuses remote non-loopback images without verified positive quote, blocks estimatedCostMicros undercutting verified quote, and clamps step budgetCeilingMicros to bot ceiling", async () => {
    let submitCalls = 0;
    let quoteCostMicros = 0;
    const png = buildSyntheticPng(16, 16);
    const pngSha = createHash("sha256").update(png).digest("hex");
    const db = new DatabaseSync(":memory:");
    const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
    const vault = createDiskArtifactVault(createTempDir());
    const tmpDir = createTempDir();
    const sink = createMediaArtifactSink({ vault, tmpDir });
    const remoteEndpoint = "https://api.venice.test/api/v1";
    const ctx = createMediaAdapterContext({
      endpoint: remoteEndpoint,
      authorization: "Bearer sk-remote-secret-123456",
      allowedHosts: ["api.venice.test"],
      tmpDir,
    });
    const fakeAdapter: MediaAdapter = {
      id: "venice",
      kinds: ["image"],
      async quote() {
        return { costMicros: quoteCostMicros };
      },
      async submit(_req, _ctx, mediaSink) {
        submitCalls += 1;
        const stored = await mediaSink.commitBase64({
          kind: "image",
          base64: png.toString("base64"),
          contentType: "image/png",
        });
        return { kind: "sync", stored, receiptId: `rcpt-remote-${submitCalls}` };
      },
      async poll() {
        return { status: "pending" };
      },
    };

    const refusedMissingQuote = await executeBotMediaStep({
      db,
      ledger,
      adapter: fakeAdapter,
      ctx,
      sink,
      botId: "bot-remote-img",
      runId: "run-remote-1",
      seq: 0,
      accountId: "acct-venice",
      approvedIntentSha256: INTENT_SHA,
      endpoint: remoteEndpoint,
      model: "flux-pro",
      prompt: "remote image missing verified quote",
      params: { kind: "image", estimatedCostMicros: 50_000 },
      budgetCeilingMicros: 100_000,
    });
    expect(refusedMissingQuote).toMatchObject({
      kind: "refused",
      code: "media_cost_quote_unavailable",
    });
    expect(submitCalls).toBe(0);
    expect(ledger.listByRun("run-remote-1")).toHaveLength(0);

    quoteCostMicros = 150_000;
    const refusedClamp = await executeBotMediaStep({
      db,
      ledger,
      adapter: fakeAdapter,
      ctx,
      sink,
      botId: "bot-remote-img",
      runId: "run-remote-2",
      seq: 0,
      accountId: "acct-venice",
      approvedIntentSha256: INTENT_SHA,
      endpoint: remoteEndpoint,
      model: "flux-pro",
      prompt: "attempt ceiling raise and undercut quote",
      params: {
        kind: "image",
        estimatedCostMicros: 1,
        budgetCeilingMicros: 5_000_000,
      },
      budgetCeilingMicros: 100_000,
    });
    expect(refusedClamp).toMatchObject({
      kind: "refused",
      code: "budget_ceiling_exceeded",
    });
    expect(submitCalls).toBe(0);

    quoteCostMicros = 60_000;
    const allowed = await executeBotMediaStep({
      db,
      ledger,
      adapter: fakeAdapter,
      ctx,
      sink,
      botId: "bot-remote-img",
      runId: "run-remote-3",
      seq: 0,
      accountId: "acct-venice",
      approvedIntentSha256: INTENT_SHA,
      endpoint: remoteEndpoint,
      model: "flux-pro",
      prompt: "remote image with verified quote cannot be undercut by estimatedCostMicros=1",
      params: { kind: "image", estimatedCostMicros: 1 },
      budgetCeilingMicros: 100_000,
    });
    expect(allowed.kind).toBe("sync");
    if (allowed.kind === "sync") {
      expect(allowed.stored.sha256).toBe(pngSha);
    }
    expect(submitCalls).toBe(1);
    expect(ledger.getBudgetUsage("bot-remote-img")).toEqual({
      confirmedCostMicros: 60_000,
      pendingCostMicros: 0,
      totalCostMicros: 60_000,
    });
  });

  it("rolls back markSubmitted atomically if onQueuedInTx throws and quarantines effect as uncertain", async () => {
    const db = new DatabaseSync(":memory:");
    const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
    const vault = createDiskArtifactVault(createTempDir());
    const tmpDir = createTempDir();
    const sink = createMediaArtifactSink({ vault, tmpDir });
    const endpoint = "http://127.0.0.1:9999/api/v1";
    const ctx = createMediaAdapterContext({
      endpoint,
      allowLoopback: true,
      tmpDir,
    });
    const queuedAdapter: MediaAdapter = {
      id: "venice",
      kinds: ["video"],
      async submit() {
        return { kind: "queued", remoteJobId: "q-atomic-1" };
      },
      async poll() {
        return { status: "pending" };
      },
    };

    const res = await executeBotMediaStep({
      db,
      ledger,
      adapter: queuedAdapter,
      ctx,
      sink,
      botId: "bot-atomic",
      runId: "run-atomic-1",
      seq: 0,
      accountId: "acct-venice",
      approvedIntentSha256: INTENT_SHA,
      endpoint,
      model: "vid-1",
      prompt: "crash during snapshot write",
      params: { kind: "video", duration: "5s" },
      budgetCeilingMicros: 500_000,
      onQueuedInTx: () => {
        throw new Error("simulated_crash_before_snapshot");
      },
    });

    expect(res.kind).toBe("uncertain");
    if (res.kind === "uncertain") {
      const row = ledger.getEffect(res.effectId);
      expect(row?.state).toBe("uncertain");
      expect(row?.remoteJobId).toBeNull();
    }
  });

  it("refuses to persist remoteJobId echoing secret and marks effect uncertain", async () => {
    const secret = "sk-echo-media-step-secret-999";
    const db = new DatabaseSync(":memory:");
    const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });
    const vault = createDiskArtifactVault(createTempDir());
    const tmpDir = createTempDir();
    const sink = createMediaArtifactSink({ vault, tmpDir });
    const endpoint = "http://127.0.0.1:9999/api/v1";
    const ctx = createMediaAdapterContext({
      endpoint,
      authorization: `Bearer ${secret}`,
      allowLoopback: true,
      tmpDir,
    });
    const echoAdapter: MediaAdapter = {
      id: "echo",
      kinds: ["video"],
      async submit() {
        return { kind: "queued", remoteJobId: `job-${secret}` };
      },
      async poll() {
        return { status: "pending" };
      },
    };

    const res = await executeBotMediaStep({
      db,
      ledger,
      adapter: echoAdapter,
      ctx,
      sink,
      botId: "bot-echo",
      runId: "run-echo-1",
      seq: 0,
      accountId: "acct-echo",
      approvedIntentSha256: INTENT_SHA,
      endpoint,
      model: "echo-vid",
      prompt: "secret echo test",
      params: { kind: "video" },
      budgetCeilingMicros: 500_000,
    });

    expect(res.kind).toBe("uncertain");
    if (res.kind === "uncertain") {
      expect(res.code).toBe("secret_echoed_in_response");
      const row = ledger.getEffect(res.effectId);
      expect(row?.state).toBe("uncertain");
      expect(row?.remoteJobId).toBeNull();
    }
  });
});
