import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import {
  createServer,
  request as httpRequest,
  type IncomingMessage,
  type Server,
  type ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Settings } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import {
  type AfDelegationManager,
  SqliteAfDelegationStore,
} from "../src/bots/af-delegation/af-delegation";
import {
  createPollerBackedEffectReadbackPort,
  MediaRecovery,
} from "../src/bots/content/media-recovery";
import { MediaSlotLedger } from "../src/bots/content/media-slot-ledger";
import { approveRequestRecord } from "../src/bots/core/bot-approvals-store";
import { BotStore } from "../src/bots/core/bot-store";
import { FakeHarness } from "../src/bots/harness/fake-harness";
import { buildSyntheticMp4, buildSyntheticPng } from "../src/bots/media/fixtures/synthetic-media";
import {
  createDefaultMediaAdapterRegistry,
  createMediaJobPoller,
} from "../src/bots/media/media-job-poller";
import { parseProviderVaultRef } from "../src/bots/media/provider-secret";
import {
  createBotPlatformWiring,
  createDiskArtifactVault,
  recoverBotPlatformOnBoot,
} from "../src/bots/p45-wiring/adapters";
import { P45RunDriver } from "../src/bots/p45-wiring/run-driver";
import {
  type BotModelExecutionRequest,
  createCompositeBotModelExecutor,
  createFakeHarnessModelExecutor,
  executeBotRunLive,
} from "../src/bots/runtime/bot-live-run";
import { createHttpTextBotModelExecutor } from "../src/bots/runtime/http-text-executor";
import { BotRunRuntime } from "../src/bots/runtime/run-fsm";
import { openDatabase } from "../src/db/client";
import { dispatchBot } from "../src/mcp/tools/orchestrator/bots";
import { createBotsRoutes } from "../src/routes/bots";
import { secretRoutes } from "../src/routes/system";
import type {
  PinnedHttpTransport,
  PinnedTransportRequest,
} from "../src/security/pinned-https-stream";
import type { DnsResolveAll } from "../src/security/ssrf-policy";
import type { AppServices } from "../src/services/container";
import type { RunnerRouter } from "../src/services/runner-port";
import { MemorySecretStore, type SecretStore } from "../src/services/secrets";

const PUBLIC_DNS: DnsResolveAll = async () => [{ address: "93.184.216.34", family: 4 }];
const MOCK_VENICE_HOST = "api.venice.test";
const MOCK_VENICE_ENDPOINT = `https://${MOCK_VENICE_HOST}/api/v1`;
const MOCK_OPENAI_HOST = "api.openai-compat.test";
const MOCK_OPENAI_ENDPOINT = `https://${MOCK_OPENAI_HOST}/v1`;
const LOOPBACK_ENV = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };

interface LoopbackFixture {
  readonly server: Server;
  readonly port: number;
  readonly close: () => Promise<void>;
}

const activeTempDirs: string[] = [];
const activeClosers: Array<() => Promise<void> | void> = [];

afterEach(async () => {
  while (activeClosers.length > 0) {
    await activeClosers.pop()?.();
  }
  while (activeTempDirs.length > 0) {
    const dir = activeTempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function createTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  activeTempDirs.push(dir);
  return dir;
}

function sha256Hex(value: string | Buffer): string {
  return createHash("sha256").update(value).digest("hex");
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
  const fixture: LoopbackFixture = {
    server,
    port,
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
  activeClosers.push(() => fixture.close());
  return fixture;
}

function createLoopbackHostRouterTransport(
  portByHost: Readonly<Record<string, number>>,
  recorded: PinnedTransportRequest[],
): PinnedHttpTransport {
  return (reqInput) => {
    recorded.push(reqInput);
    const targetPort = portByHost[reqInput.url.hostname.toLowerCase()];
    if (targetPort === undefined) {
      throw new Error(`No mock port registered for host ${reqInput.url.hostname}`);
    }
    const localUrl = new URL(
      `${reqInput.url.pathname}${reqInput.url.search}`,
      `http://127.0.0.1:${targetPort}`,
    );
    let clientReq: ReturnType<typeof httpRequest> | null = null;
    const response = new Promise<IncomingMessage>((resolvePromise, rejectPromise) => {
      const req = httpRequest(
        localUrl,
        {
          method: reqInput.method,
          headers: { ...reqInput.headers },
          agent: false,
        },
        (res) => resolvePromise(res),
      );
      clientReq = req;
      req.on("error", rejectPromise);
      if (reqInput.body !== undefined) {
        req.write(reqInput.body);
      }
      req.end();
    });
    return {
      response,
      destroy: () => clientReq?.destroy(),
    };
  };
}

function createEmptyRunnerRouter(): RunnerRouter {
  const emptyPort = {
    isConnected: () => false,
    runnerId: () => "runner-none",
    providers: () => [],
    mcpProxyUrl: () => null,
    waitForConnection: async () => false,
    request: async () => {
      throw new Error("runner_unavailable");
    },
  };
  return {
    home: () => emptyPort,
    forSession: () => emptyPort,
    forRunnerId: () => emptyPort,
  };
}

function makeMinimalSettings(allowedHosts: readonly string[]): Settings {
  return {
    providers: {
      disabled: [],
      httpEndpointHosts: [...allowedHosts],
    },
  } as unknown as Settings;
}

describe("HTTP text + media end-to-end wiring", () => {
  it("runs full pipeline (binding/steps APIs -> openai-compat draft -> Venice queued video with reference image -> restart recovery -> drainOnce -> AWAITING_SIGNOFF -> owner signoff -> DONE)", async () => {
    let nowMs = Date.now();
    const homeDir = createTempDir("af-http-media-e2e-full-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;

    const refPng = buildSyntheticPng(48, 32);
    const syntheticMp4 = buildSyntheticMp4({
      width: 1280,
      height: 720,
      durationSec: 5,
      fps: 24,
      videoCodec: "avc1",
      hasAudioTrack: true,
      audioCodec: "mp4a",
    });

    const recordedRequests: PinnedTransportRequest[] = [];
    const veniceCalls: Array<{ readonly path: string; readonly body: Record<string, unknown> }> =
      [];
    let retrievePollCount = 0;
    let completeCount = 0;
    let queueSubmitCount = 0;
    const readyAfterPolls = 1;

    const mockServer = await startLoopbackServer((req, res, bodyText) => {
      const urlPath = req.url ?? "";
      const parsedBody = bodyText ? (JSON.parse(bodyText) as Record<string, unknown>) : {};

      if (urlPath === "/v1/chat/completions") {
        expect(req.headers.authorization).toBe("Bearer text-secret-token");
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            model: "draft-model-v1",
            choices: [
              {
                message: {
                  role: "assistant",
                  content: "Cinematic aerial shot of lantern-lit harbor at dusk",
                },
              },
            ],
            usage: { prompt_tokens: 18, completion_tokens: 12, total_tokens: 30 },
          }),
        );
        return;
      }

      if (urlPath === "/api/v1/video/quote") {
        expect(req.headers.authorization).toBe("Bearer venice-secret-token");
        veniceCalls.push({ path: urlPath, body: parsedBody });
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.45 }));
        return;
      }

      if (urlPath === "/api/v1/video/queue") {
        expect(req.headers.authorization).toBe("Bearer venice-secret-token");
        queueSubmitCount += 1;
        veniceCalls.push({ path: urlPath, body: parsedBody });
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ queue_id: "venice-q-e2e-1" }));
        return;
      }

      if (urlPath === "/api/v1/video/retrieve") {
        expect(req.headers.authorization).toBe("Bearer venice-secret-token");
        retrievePollCount += 1;
        veniceCalls.push({ path: urlPath, body: parsedBody });
        if (retrievePollCount <= readyAfterPolls) {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ status: "PROCESSING", average_execution_time: 12 }));
          return;
        }
        res.writeHead(200, {
          "Content-Type": "video/mp4",
          "Content-Length": String(syntheticMp4.byteLength),
        });
        res.end(syntheticMp4);
        return;
      }

      if (urlPath === "/api/v1/video/complete") {
        expect(req.headers.authorization).toBe("Bearer venice-secret-token");
        completeCount += 1;
        veniceCalls.push({ path: urlPath, body: parsedBody });
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ ok: true }));
        return;
      }

      res.writeHead(404, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ error: "not_found" }));
    });

    const transport = createLoopbackHostRouterTransport(
      {
        [MOCK_OPENAI_HOST]: mockServer.port,
        [MOCK_VENICE_HOST]: mockServer.port,
      },
      recordedRequests,
    );
    const ssrfOptions = { resolveAll: PUBLIC_DNS };
    const secrets = new MemorySecretStore();
    await secrets.set("provider.openai-text.apiKey", "text-secret-token");
    await secrets.set("provider.venice.apiKey", "venice-secret-token");
    const settingsObj = makeMinimalSettings([MOCK_OPENAI_HOST, MOCK_VENICE_HOST]);

    const botPlatform = createBotPlatformWiring({
      db,
      homeDir,
      runners: createEmptyRunnerRouter(),
      settings: () => settingsObj,
      secrets,
      mediaSsrfOptions: ssrfOptions,
      mediaTransport: transport,
    });
    const refStored = botPlatform.ports.vault.put(refPng);

    const botStore = new BotStore(db, {
      skipSchemaInit: true,
      allowedEndpointHosts: [MOCK_OPENAI_HOST, MOCK_VENICE_HOST],
      now: () => nowMs,
    });
    const bot = botStore.createBot({
      botId: "bot-media-e2e-1",
      slug: "media-e2e-bot",
      displayName: "Media Pipeline Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-media-e2e"),
      autonomyLevel: 3,
      execTier: 1,
    }).bot;

    const app = new Hono();
    app.route(
      "/api/bots",
      createBotsRoutes({
        db,
        botPlatform,
        secrets,
        settings: { get: () => settingsObj },
        ssrfOptions,
        transport,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
      }),
    );
    app.route(
      "/api/secrets",
      secretRoutes(
        {
          secrets,
          botDb: db,
          images: { invalidate: () => undefined },
        } as unknown as AppServices,
        {
          listProviderSecretKeys: () =>
            botStore
              .listProviderVaultRefs()
              .map((ref) => parseProviderVaultRef(ref))
              .filter((key): key is NonNullable<typeof key> => key !== null),
        },
      ),
    );

    const putTextBindingRes = await app.request(
      "/api/bots/provider-bindings/bind-openai-draft",
      {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          harness: "openai-compat",
          model: "draft-model-v1",
          authMode: "vault_ref",
          vaultRef: "vault:provider.openai-text.apiKey",
          endpoint: MOCK_OPENAI_ENDPOINT,
        }),
      },
      LOOPBACK_ENV,
    );
    expect(putTextBindingRes.status).toBe(200);

    const putMediaBindingRes = await app.request(
      "/api/bots/provider-bindings/bind-venice-video",
      {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          harness: "http-media",
          model: "wan-2.1-i2v",
          authMode: "vault_ref",
          vaultRef: "vault:provider.venice.apiKey",
          endpoint: MOCK_VENICE_ENDPOINT,
          adapter: "venice",
        }),
      },
      LOOPBACK_ENV,
    );
    expect(putMediaBindingRes.status).toBe(200);

    const listBindingsRes = await app.request(
      "/api/bots/provider-bindings",
      undefined,
      LOOPBACK_ENV,
    );
    expect(listBindingsRes.status).toBe(200);
    const listedBindings = (await listBindingsRes.json()) as {
      bindings: Array<{ bindingId: string }>;
    };
    expect(listedBindings.bindings.map((b) => b.bindingId)).toEqual([
      "bind-openai-draft",
      "bind-venice-video",
    ]);

    const secretsRes = await app.request("/api/secrets", undefined, LOOPBACK_ENV);
    expect(secretsRes.status).toBe(200);
    const secretsBody = (await secretsRes.json()) as {
      providerKeys: Array<{ key: string; set: boolean }>;
    };
    expect(secretsBody.providerKeys).toEqual([
      { key: "provider.openai-text.apiKey", set: true },
      { key: "provider.venice.apiKey", set: true },
    ]);

    const putStepsRes = await app.request(
      `/api/bots/${bot.botId}/route-steps`,
      {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          steps: [
            {
              seq: 1,
              stepKey: "draft_prompt",
              slot: "bot_draft",
              bindingId: "bind-openai-draft",
            },
            {
              seq: 2,
              stepKey: "render_video",
              slot: "bot_media",
              bindingId: "bind-venice-video",
              paramsJson: JSON.stringify({
                kind: "video",
                duration: "5s",
                resolution: "720p",
                aspectRatio: "16:9",
                audio: true,
                referenceImageSha256: refStored.sha256,
              }),
            },
          ],
        }),
      },
      LOOPBACK_ENV,
    );
    expect(putStepsRes.status).toBe(200);
    expect(botStore.getBot(bot.botId)?.policyEpoch).toBe(2);

    const getStepsRes = await app.request(
      `/api/bots/${bot.botId}/route-steps`,
      undefined,
      LOOPBACK_ENV,
    );
    expect(getStepsRes.status).toBe(200);
    const getStepsBody = (await getStepsRes.json()) as { steps: Array<{ stepKey: string }> };
    expect(getStepsBody.steps.map((s) => s.stepKey)).toEqual(["draft_prompt", "render_video"]);

    const runRes = await app.request(
      `/api/bots/${bot.botId}/runs`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Create a 5s promo clip of our harbor scene" }),
      },
      LOOPBACK_ENV,
    );
    expect(runRes.status).toBe(201);
    const runBody = (await runRes.json()) as {
      run: { runId: string; state: string };
    };
    const runId = runBody.run.runId;
    expect(runBody.run.state).toBe("WAITING_DELEGATION");
    expect(queueSubmitCount).toBe(1);

    const queueCall = veniceCalls.find((c) => c.path === "/api/v1/video/queue");
    expect(queueCall?.body.prompt).toContain("Cinematic aerial shot of lantern-lit harbor at dusk");
    expect(queueCall?.body.image_url).toBe(`data:image/png;base64,${refPng.toString("base64")}`);

    const ledger = botPlatform.mediaSlotLedger;
    const activeEffects = ledger.listActiveSubmittedEffects({ runId });
    expect(activeEffects).toHaveLength(1);
    expect(activeEffects[0]?.remoteJobId).toBe("venice-q-e2e-1");

    const reenterBlocked = await executeBotRunLive({
      db,
      botId: bot.botId,
      runId,
      prompt: "Attempt duplicate re-entry",
      actorId: "local-human",
      vault: botPlatform.ports.vault,
      modelExecutor: createCompositeBotModelExecutor({
        httpTextExecutor: createHttpTextBotModelExecutor({
          secrets,
          settings: () => settingsObj,
          getBinding: (id) => botStore.getProviderBinding(id),
          ssrfOptions,
          transport,
        }),
      }),
    });
    expect(reenterBlocked).toMatchObject({
      ok: false,
      status: 409,
      code: "active_media_effect_in_run",
    });

    const bootRecovery = recoverBotPlatformOnBoot({
      db,
      homeDir,
      mediaSlotLedger: ledger,
      nowMs,
    });
    expect(bootRecovery.recoveredRuns).toBe(0);

    const poller = createMediaJobPoller({
      db,
      secrets,
      vault: botPlatform.ports.vault,
      settings: () => settingsObj,
      registry: createDefaultMediaAdapterRegistry(),
      ssrfOptions,
      transport,
    });
    const recovery = new MediaRecovery(ledger);
    const readbackPort = createPollerBackedEffectReadbackPort(poller, { ledger });
    const recoveryReport = await recovery.reconcileInFlightEffects({
      targetChannelPrefix: "http-media:",
      skipUncertainReadback: true,
      readbackPort,
      nowMs,
    });
    expect(recoveryReport.autoRepostedCount).toBe(0);
    expect(recoveryReport.resumedPendingIds).toEqual([activeEffects[0]?.effectId]);
    expect(retrievePollCount).toBe(0);
    expect(queueSubmitCount).toBe(1);

    const driver = new P45RunDriver({
      db,
      vault: botPlatform.ports.vault,
      clock: { nowMs: () => nowMs },
      mediaSlotLedger: ledger,
      mediaJobPoller: poller,
    });
    expect(driver.reconcileUncertainMediaRuns().transitionedRunIds).toEqual([]);

    const firstPoll = await driver.drainOnce();
    expect(firstPoll.polledMediaJobs).toBe(1);
    const runtime = new BotRunRuntime(db, {
      vault: botPlatform.ports.vault,
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    expect(runtime.getRun(runId)?.state).toBe("WAITING_DELEGATION");

    nowMs += 3_000;
    const secondPoll = await driver.drainOnce();
    expect(secondPoll.polledMediaJobs).toBe(1);
    expect(completeCount).toBe(1);
    expect(queueSubmitCount).toBe(1);
    expect(runtime.getRun(runId)?.state).toBe("AWAITING_SIGNOFF");

    const deliverablesBeforeSignoff = runtime.listDeliverables(runId);
    const mediaBeforeSignoff = deliverablesBeforeSignoff.find((d) => d.type === "media");
    const extReceiptBeforeSignoff = deliverablesBeforeSignoff.find(
      (d) => d.type === "external_effect",
    );
    expect(mediaBeforeSignoff).toMatchObject({
      type: "media",
      required: true,
      signoffRequired: true,
      receiptState: "VALIDATED",
      sealedSha256: null,
    });
    expect(extReceiptBeforeSignoff).toMatchObject({
      type: "external_effect",
      issuer: "desk",
      required: true,
      receiptState: "SEALED",
    });

    const approvalsRes = await app.request(
      `/api/bots/approvals?botId=${bot.botId}`,
      undefined,
      LOOPBACK_ENV,
    );
    expect(approvalsRes.status).toBe(200);
    const approvalsBody = (await approvalsRes.json()) as {
      cards: Array<{
        kind: string;
        approvalId: string;
        payloadSha256: string;
        policyEpoch: number;
        runId: string;
      }>;
    };
    const signoffCard = approvalsBody.cards.find(
      (card) => card.kind === "signoff" && card.runId === runId,
    );
    expect(signoffCard).toBeDefined();

    const issueRes = await app.request(
      "/api/bots/tickets/issue",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          approvalId: signoffCard?.approvalId,
          action: "signoff",
          payloadSha256: signoffCard?.payloadSha256,
          policyEpoch: signoffCard?.policyEpoch,
        }),
      },
      LOOPBACK_ENV,
    );
    expect(issueRes.status).toBe(201);
    const { ticket } = (await issueRes.json()) as { ticket: unknown };

    const dispatchRes = await app.request(
      "/api/bots/tickets/dispatch",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "ticket", ticket }),
      },
      LOOPBACK_ENV,
    );
    expect(dispatchRes.status).toBe(200);

    expect(runtime.getRun(runId)?.state).toBe("DONE");
    const deliverablesAfterSignoff = runtime.listDeliverables(runId);
    const mediaAfterSignoff = deliverablesAfterSignoff.find((d) => d.type === "media");
    expect(mediaAfterSignoff?.receiptState).toBe("SEALED");
    expect(mediaAfterSignoff?.sealedSha256).toMatch(/^[0-9a-f]{64}$/);
    const runEvents = runtime.listRunEvents(runId);
    expect(
      runEvents.filter(
        (e) =>
          e.type === "deliverable.sealed" &&
          (JSON.parse(e.payloadJson) as { deliverableId?: string }).deliverableId ===
            mediaAfterSignoff?.deliverableId,
      ),
    ).toHaveLength(1);
    const transitions = runEvents
      .filter((e) => e.type === "run.state_changed")
      .map((e) => {
        const p = JSON.parse(e.payloadJson) as { from: string; to: string };
        return `${p.from}->${p.to}`;
      });
    expect(transitions).toEqual([
      "QUEUED->RUNNING",
      "RUNNING->WAITING_DELEGATION",
      "WAITING_DELEGATION->RUNNING",
      "RUNNING->VERIFYING",
      "VERIFYING->AWAITING_SIGNOFF",
      "AWAITING_SIGNOFF->DONE",
    ]);
    expect(runtime.verifyRunEventChain(runId).valid).toBe(true);
    expect(readyAfterPolls).toBe(1);
  });

  it("handles E-Stop mid-queued-video with ESTOPPED + uncertain, 0 downloads, 0 seals, and 0 af calls", async () => {
    let nowMs = 1_765_100_000_000;
    const homeDir = createTempDir("af-http-media-e2e-estop-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;
    new SqliteAfDelegationStore(db);

    let downloadCalls = 0;
    const recorded: PinnedTransportRequest[] = [];
    const mockServer = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/video/quote") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.35 }));
        return;
      }
      if (req.url === "/api/v1/video/queue") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ queue_id: "venice-q-estop-1" }));
        return;
      }
      if (req.url === "/api/v1/video/retrieve") {
        downloadCalls += 1;
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ status: "PROCESSING" }));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    const transport = createLoopbackHostRouterTransport(
      { [MOCK_VENICE_HOST]: mockServer.port },
      recorded,
    );
    const ssrfOptions = { resolveAll: PUBLIC_DNS };
    const secrets = new MemorySecretStore();
    await secrets.set("provider.venice.apiKey", "venice-estop-key");
    const settingsObj = makeMinimalSettings([MOCK_VENICE_HOST]);
    const vault = createDiskArtifactVault(homeDir);
    const ledger = new MediaSlotLedger({ db, nowMs: () => nowMs });
    const botStore = new BotStore(db, {
      skipSchemaInit: true,
      allowedEndpointHosts: [MOCK_VENICE_HOST],
      now: () => nowMs,
    });

    botStore.upsertProviderBinding({
      bindingId: "bind-venice-estop",
      harness: "http-media",
      model: "wan-2.1-t2v",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: MOCK_VENICE_ENDPOINT,
      adapter: "venice",
    });
    const bot = botStore.createBot({
      botId: "bot-media-estop",
      slug: "media-estop-bot",
      displayName: "Media Estop Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-estop"),
      autonomyLevel: 3,
      execTier: 1,
    }).bot;
    botStore.setBotRouteSteps(bot.botId, [
      {
        seq: 1,
        stepKey: "render_video",
        slot: "bot_media",
        bindingId: "bind-venice-estop",
        paramsJson: JSON.stringify({ kind: "video", duration: "5s", audio: false }),
      },
    ]);

    const runResult = await executeBotRunLive({
      db,
      botId: bot.botId,
      prompt: "Generate storm timelapse",
      actorId: "local-human",
      vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger,
        ssrfOptions,
        transport,
      },
      now: () => nowMs,
    });
    expect(runResult.ok).toBe(true);
    if (!runResult.ok) return;
    expect(runResult.run.state).toBe("WAITING_DELEGATION");
    const runId = runResult.run.runId;
    const submitted = ledger.listActiveSubmittedEffects({ runId })[0];
    expect(submitted).toBeDefined();
    const submittedEffectId = submitted?.effectId ?? "";

    let afCalls = 0;
    const fakeDelegationManager = {
      verifyCompletion: async () => {
        afCalls += 1;
        return { status: "RUNNING" as const };
      },
    } as unknown as AfDelegationManager;

    const poller = createMediaJobPoller({
      db,
      secrets,
      vault,
      settings: () => settingsObj,
      ssrfOptions,
      transport,
    });
    const driver = new P45RunDriver({
      db,
      vault,
      clock: { nowMs: () => nowMs },
      delegationManager: fakeDelegationManager,
      mediaSlotLedger: ledger,
      mediaJobPoller: poller,
    });

    botStore.triggerEstop();
    await driver.handleEstop();

    const runtime = new BotRunRuntime(db, {
      vault,
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    expect(runtime.getRun(runId)?.state).toBe("ESTOPPED");
    expect(ledger.getEffect(submittedEffectId)?.state).toBe("uncertain");
    expect(downloadCalls).toBe(0);
    expect(runtime.listDeliverables(runId)).toHaveLength(0);
    expect(
      runtime.listRunEvents(runId).filter((e) => e.type === "deliverable.sealed"),
    ).toHaveLength(0);
    expect(afCalls).toBe(0);
    const afRow = db
      .prepare("SELECT COUNT(*) AS cnt FROM af_delegations WHERE run_id = ?")
      .get(runId) as { cnt: number };
    expect(afRow.cnt).toBe(0);

    botStore.clearEstop({ clearedBy: "owner", channel: "desktop" });
    nowMs += 60_000;
    const afterClear = await driver.drainOnce();
    expect(afterClear.polledMediaJobs).toBe(0);
    expect(downloadCalls).toBe(0);
    expect(runtime.getRun(runId)?.state).toBe("ESTOPPED");
  });

  it("swaps ONLY the first bot_draft step on multi-step variants A/B while preserving Step 2 bot_polish under shared chainId", async () => {
    const homeDir = createTempDir("af-http-media-e2e-variants-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;

    const observedModels: string[] = [];
    const mockServer = await startLoopbackServer((req, res, bodyText) => {
      expect(req.url).toBe("/v1/chat/completions");
      const body = JSON.parse(bodyText) as {
        model: string;
        messages: Array<{ role: string; content: string }>;
      };
      observedModels.push(body.model);
      const reply = body.model.startsWith("draft-")
        ? `Draft from ${body.model}`
        : `Polished by ${body.model} using [${body.messages.at(-1)?.content.includes("draft-a") ? "A" : "B"}]`;
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          model: body.model,
          choices: [{ message: { role: "assistant", content: reply } }],
        }),
      );
    });

    const loopbackBase = `http://127.0.0.1:${mockServer.port}/v1`;
    const secrets = new MemorySecretStore();
    const settingsObj = makeMinimalSettings([]);
    const botStore = new BotStore(db, { skipSchemaInit: true });

    botStore.upsertProviderBinding({
      bindingId: "bind-draft-default",
      harness: "openai-compat",
      model: "draft-default",
      authMode: "none",
      vaultRef: null,
      endpoint: loopbackBase,
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-draft-a",
      harness: "openai-compat",
      model: "draft-a",
      authMode: "none",
      vaultRef: null,
      endpoint: loopbackBase,
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-draft-b",
      harness: "openai-compat",
      model: "draft-b",
      authMode: "none",
      vaultRef: null,
      endpoint: loopbackBase,
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-polish-fixed",
      harness: "openai-compat",
      model: "polish-shared",
      authMode: "none",
      vaultRef: null,
      endpoint: loopbackBase,
    });

    const bot = botStore.createBot({
      botId: "bot-ab-multistep",
      slug: "ab-multistep-bot",
      displayName: "AB Multistep Bot",
      kind: "specialist",
      role: "research",
      soulSha256: sha256Hex("soul-ab"),
      autonomyLevel: 2,
      execTier: 1,
    }).bot;

    botStore.setBotRouteSteps(bot.botId, [
      { seq: 1, stepKey: "draft", slot: "bot_draft", bindingId: "bind-draft-default" },
      { seq: 2, stepKey: "polish", slot: "bot_polish", bindingId: "bind-polish-fixed" },
    ]);

    const services = {
      botDb: db,
      runner: undefined,
      secrets,
      settings: { get: () => settingsObj },
      paths: { home: homeDir },
    } as unknown as AppServices;

    const out = (await dispatchBot.handler(
      {
        bot: bot.slug,
        prompt: "Write launch blog intro",
        variants: ["bind-draft-a", "bind-draft-b"],
      },
      {
        role: "orchestrator",
        caller: "mcp",
        signal: new AbortController().signal,
        sessionId: "orch-ab",
        projectId: null,
        services,
      },
    )) as {
      dispatched: boolean;
      chainId: string;
      runs: Array<{ bindingId: string; run: { runId: string; state: string; summary: string } }>;
    };

    expect(out.dispatched).toBe(true);
    expect(out.chainId).toMatch(/^chain_/);
    expect(out.runs).toHaveLength(2);
    expect(observedModels).toEqual(["draft-a", "polish-shared", "draft-b", "polish-shared"]);

    const runtime = new BotRunRuntime(db, {
      vault: createDiskArtifactVault(homeDir),
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    const run1Id = out.runs[0]?.run.runId ?? "";
    const run2Id = out.runs[1]?.run.runId ?? "";
    expect(run1Id).not.toBe(run2Id);
    expect(runtime.getRun(run1Id)?.chainId).toBe(out.chainId);
    expect(runtime.getRun(run2Id)?.chainId).toBe(out.chainId);
    expect(out.runs[0]?.run.summary).toBe("Polished by polish-shared using [A]");
    expect(out.runs[1]?.run.summary).toBe("Polished by polish-shared using [B]");

    const routeEvents1 = runtime
      .listRunEvents(run1Id)
      .filter((e) => e.type === "bot.route_resolved")
      .map((e) => JSON.parse(e.payloadJson) as Record<string, unknown>);
    expect(routeEvents1).toHaveLength(2);
    expect(routeEvents1[0]).toMatchObject({
      slot: "bot_draft",
      bindingId: "bind-draft-a",
      tier: "call_override",
      toolsStripped: true,
    });
    expect(routeEvents1[1]).toMatchObject({
      slot: "bot_polish",
      bindingId: "bind-polish-fixed",
      tier: "unit_preset",
      toolsStripped: true,
    });
  });

  it("chains Step 1 openai-compat (toolsStripped: true) into Step 2 CLI FakeHarness with MCP tools preserved", async () => {
    const homeDir = createTempDir("af-http-media-e2e-mixed-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;

    const httpRequests: Array<{ readonly body: Record<string, unknown> }> = [];
    const mockServer = await startLoopbackServer((req, res, bodyText) => {
      expect(req.url).toBe("/v1/chat/completions");
      const parsed = JSON.parse(bodyText) as Record<string, unknown>;
      httpRequests.push({ body: parsed });
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          model: "http-draft-1",
          choices: [
            { message: { role: "assistant", content: "HTTP draft key points: alpha, beta" } },
          ],
        }),
      );
    });

    const secrets = new MemorySecretStore();
    const settingsObj = makeMinimalSettings([]);
    const botStore = new BotStore(db, { skipSchemaInit: true });
    botStore.upsertProviderBinding({
      bindingId: "bind-http-step1",
      harness: "openai-compat",
      model: "http-draft-1",
      authMode: "none",
      vaultRef: null,
      endpoint: `http://127.0.0.1:${mockServer.port}/v1`,
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-cli-step2",
      harness: "claude-code",
      model: "claude-sonnet-4-5",
      authMode: "host_cli_login",
      vaultRef: null,
      endpoint: null,
    });

    const bot = botStore.createBot({
      botId: "bot-mixed-chain",
      slug: "mixed-chain-bot",
      displayName: "Mixed Chain Bot",
      kind: "specialist",
      role: "research",
      soulSha256: sha256Hex("soul-mixed"),
      autonomyLevel: 2,
      execTier: 1,
      capabilities: [{ capability: "notes.read", scopeJson: "{}" }],
    }).bot;

    botStore.setBotRouteSteps(bot.botId, [
      { seq: 1, stepKey: "http_draft", slot: "bot_draft", bindingId: "bind-http-step1" },
      {
        seq: 2,
        stepKey: "cli_polish",
        slot: "bot_polish",
        bindingId: "bind-cli-step2",
        requiredCaps: ["mcp"],
      },
    ]);

    const cliRequests: BotModelExecutionRequest[] = [];
    const fakeHarnessExecutor = createFakeHarnessModelExecutor({
      harness: new FakeHarness(),
      availableCapabilities: { mcp: true },
      scriptEvents: [
        {
          type: "tool_call",
          toolName: "notes.read",
          args: { topic: "alpha" },
          sideEffect: false,
          tokens: 15,
        },
        {
          type: "assistant_text",
          text: "CLI polished summary incorporating alpha, beta and notes.read",
          tokens: 16,
        },
      ],
      onSessionStarted: ({ request }) => {
        cliRequests.push(request);
      },
      onToolCall: () => ({ ok: true, note: "verified-fact" }),
    });
    const httpTextExecutor = createHttpTextBotModelExecutor({
      secrets,
      settings: () => settingsObj,
      getBinding: (id) => botStore.getProviderBinding(id),
    });
    const compositeExecutor = createCompositeBotModelExecutor({
      runnerExecutor: fakeHarnessExecutor,
      httpTextExecutor,
    });

    const vault = createDiskArtifactVault(homeDir);
    const res = await executeBotRunLive({
      db,
      botId: bot.botId,
      prompt: "Synthesize weekly notes",
      actorId: "local-human",
      vault,
      modelExecutor: compositeExecutor,
    });

    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.run.state).toBe("DONE");
    expect(res.run.summary).toBe("CLI polished summary incorporating alpha, beta and notes.read");
    expect(httpRequests).toHaveLength(1);
    expect(httpRequests[0]?.body.tools).toBeUndefined();

    expect(cliRequests).toHaveLength(1);
    expect(cliRequests[0]?.allowedMcpTools).toEqual(["notes.read"]);
    expect(cliRequests[0]?.prompt).toContain("HTTP draft key points: alpha, beta");

    const runtime = new BotRunRuntime(db, {
      vault,
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    const routeEvents = runtime
      .listRunEvents(res.run.runId)
      .filter((e) => e.type === "bot.route_resolved")
      .map((e) => JSON.parse(e.payloadJson) as Record<string, unknown>);
    expect(routeEvents).toHaveLength(2);
    expect(routeEvents[0]).toMatchObject({
      stepKey: "http_draft",
      harness: "openai-compat",
      toolsStripped: true,
    });
    expect(routeEvents[1]).toMatchObject({
      stepKey: "cli_polish",
      harness: "claude-code",
    });
    expect(routeEvents[1]?.toolsStripped).toBeUndefined();
    expect(runtime.verifyRunEventChain(res.run.runId).valid).toBe(true);
  });

  it("handles sync bot_media image step with image_set deliverable draft -> AWAITING_SIGNOFF -> owner signoff -> DONE", async () => {
    const homeDir = createTempDir("af-http-media-e2e-sync-img-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;

    const png = buildSyntheticPng(64, 48);
    const mockServer = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/models?type=image") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            data: [
              {
                id: "flux-dev",
                model_spec: { pricing: { generation: { usd: 0.05 } } },
              },
            ],
          }),
        );
        return;
      }
      if (req.url === "/api/v1/image/generate") {
        res.writeHead(200, {
          "Content-Type": "application/json",
          "X-Venice-Request-Id": "rcpt-sync-img-1",
        });
        res.end(JSON.stringify({ id: "rcpt-sync-img-1", images: [png.toString("base64")] }));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    const recorded: PinnedTransportRequest[] = [];
    const transport = createLoopbackHostRouterTransport(
      { [MOCK_VENICE_HOST]: mockServer.port },
      recorded,
    );
    const ssrfOptions = { resolveAll: PUBLIC_DNS };
    const secrets = new MemorySecretStore();
    await secrets.set("provider.venice.apiKey", "venice-img-key");
    const settingsObj = makeMinimalSettings([MOCK_VENICE_HOST]);
    const botPlatform = createBotPlatformWiring({
      db,
      homeDir,
      runners: createEmptyRunnerRouter(),
      settings: () => settingsObj,
      secrets,
      mediaSsrfOptions: ssrfOptions,
      mediaTransport: transport,
    });
    const botStore = new BotStore(db, {
      skipSchemaInit: true,
      allowedEndpointHosts: [MOCK_VENICE_HOST],
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-venice-img",
      harness: "http-media",
      model: "flux-dev",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: MOCK_VENICE_ENDPOINT,
      adapter: "venice",
    });
    const bot = botStore.createBot({
      botId: "bot-sync-img",
      slug: "sync-img-bot",
      displayName: "Sync Image Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-sync-img"),
      autonomyLevel: 3,
      execTier: 1,
    }).bot;
    botStore.setBotRouteSteps(bot.botId, [
      {
        seq: 1,
        stepKey: "gen_img",
        slot: "bot_media",
        bindingId: "bind-venice-img",
        paramsJson: JSON.stringify({
          kind: "image",
          aspectRatio: "4:3",
          estimatedCostMicros: 50_000,
        }),
      },
    ]);

    const app = new Hono();
    app.route(
      "/api/bots",
      createBotsRoutes({
        db,
        botPlatform,
        secrets,
        settings: { get: () => settingsObj },
        ssrfOptions,
        transport,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
      }),
    );

    const runRes = await app.request(
      `/api/bots/${bot.botId}/runs`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Minimalist studio icon" }),
      },
      LOOPBACK_ENV,
    );
    expect(runRes.status).toBe(201);
    const { run } = (await runRes.json()) as {
      run: { runId: string; state: string; summary: string };
    };
    expect(run.state).toBe("AWAITING_SIGNOFF");
    expect(run.summary).toMatch(/^media:[0-9a-f]{64} sha256:[0-9a-f]{64}$/);

    const runtime = new BotRunRuntime(db, {
      vault: botPlatform.ports.vault,
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    const delivs = runtime.listDeliverables(run.runId);
    const imgSetBeforeSignoff = delivs.find((d) => d.type === "image_set");
    const imgExtReceipt = delivs.find((d) => d.type === "external_effect");
    expect(imgSetBeforeSignoff).toMatchObject({
      type: "image_set",
      signoffRequired: true,
      receiptState: "VALIDATED",
      sealedSha256: null,
    });
    expect(imgExtReceipt).toMatchObject({
      type: "external_effect",
      issuer: "desk",
      required: true,
      receiptState: "SEALED",
    });

    const approvalsBody = (await (
      await app.request(`/api/bots/approvals?botId=${bot.botId}`, undefined, LOOPBACK_ENV)
    ).json()) as {
      cards: Array<{
        kind: string;
        approvalId: string;
        payloadSha256: string;
        policyEpoch: number;
        runId: string;
      }>;
    };
    const card = approvalsBody.cards.find((c) => c.kind === "signoff" && c.runId === run.runId);
    expect(card).toBeDefined();

    const { ticket } = (await (
      await app.request(
        "/api/bots/tickets/issue",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            approvalId: card?.approvalId,
            action: "signoff",
            payloadSha256: card?.payloadSha256,
            policyEpoch: card?.policyEpoch,
          }),
        },
        LOOPBACK_ENV,
      )
    ).json()) as { ticket: unknown };

    const dispatchRes = await app.request(
      "/api/bots/tickets/dispatch",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "ticket", ticket }),
      },
      LOOPBACK_ENV,
    );
    expect(dispatchRes.status).toBe(200);
    expect(runtime.getRun(run.runId)?.state).toBe("DONE");
    expect(
      runtime.listDeliverables(run.runId).find((d) => d.type === "image_set")?.receiptState,
    ).toBe("SEALED");
    expect(botPlatform.mediaSlotLedger.getBudgetUsage(bot.botId).confirmedCostMicros).toBe(50_000);
  });

  it("refuses read-only dry-run with bot_media steps (0 HTTP requests, 0 ledger effects)", async () => {
    const homeDir = createTempDir("af-http-media-e2e-dryrun-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;

    let httpHits = 0;
    const mockServer = await startLoopbackServer((_req, res) => {
      httpHits += 1;
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ quote: 0.25, queue_id: "should-never-submit" }));
    });

    const recorded: PinnedTransportRequest[] = [];
    const transport = createLoopbackHostRouterTransport(
      { [MOCK_VENICE_HOST]: mockServer.port },
      recorded,
    );
    const ssrfOptions = { resolveAll: PUBLIC_DNS };
    const secrets = new MemorySecretStore();
    await secrets.set("provider.venice.apiKey", "venice-dryrun-key");
    const settingsObj = makeMinimalSettings([MOCK_VENICE_HOST]);
    const botPlatform = createBotPlatformWiring({
      db,
      homeDir,
      runners: createEmptyRunnerRouter(),
      settings: () => settingsObj,
      secrets,
      mediaSsrfOptions: ssrfOptions,
      mediaTransport: transport,
    });
    const botStore = new BotStore(db, {
      skipSchemaInit: true,
      allowedEndpointHosts: [MOCK_VENICE_HOST],
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-venice-dry",
      harness: "http-media",
      model: "wan-2.1-t2v",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: MOCK_VENICE_ENDPOINT,
      adapter: "venice",
    });
    const bot = botStore.createBot({
      botId: "bot-media-dry",
      slug: "media-dry-bot",
      displayName: "Media Dry Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-dry"),
      autonomyLevel: 2,
      execTier: 1,
    }).bot;
    botStore.setBotRouteSteps(bot.botId, [
      {
        seq: 1,
        stepKey: "render_video",
        slot: "bot_media",
        bindingId: "bind-venice-dry",
        paramsJson: JSON.stringify({ kind: "video", duration: "5s" }),
      },
    ]);

    const directRes = await executeBotRunLive({
      db,
      botId: bot.botId,
      prompt: "Dry-run test",
      actorId: "local-human",
      dryRun: true,
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
    });
    expect(directRes).toMatchObject({
      ok: false,
      status: 400,
      code: "dry_run_media_step_forbidden",
    });

    const app = new Hono();
    app.route(
      "/api/bots",
      createBotsRoutes({
        db,
        botPlatform,
        secrets,
        settings: { get: () => settingsObj },
        ssrfOptions,
        transport,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
      }),
    );
    const routeRes = await app.request(
      `/api/bots/${bot.botId}/runs`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Dry-run via API", dryRun: true }),
      },
      LOOPBACK_ENV,
    );
    expect(routeRes.status).toBe(400);
    expect(await routeRes.json()).toMatchObject({
      error: { code: "dry_run_media_step_forbidden" },
    });
    expect(httpHits).toBe(0);
    expect(
      botPlatform.mediaSlotLedger.listByStates(["reserved", "submitted", "committed", "uncertain"]),
    ).toEqual([]);
  });

  it("pins submission binding & requireAudioTrack per routine, rejects mid-flight binding mutation with 0 network calls, marks bot_media steps sideEffect=true, and quarantines effects atomically on POST /estop", async () => {
    let nowMs = 1_766_000_000_000;
    const homeDir = createTempDir("af-http-media-e2e-pinning-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;

    const silentMp4 = buildSyntheticMp4({
      width: 1280,
      height: 720,
      durationSec: 5,
      fps: 24,
      videoCodec: "avc1",
      hasAudioTrack: false,
    });
    let retrieveCalls = 0;
    let queueCounter = 0;

    const mockServer = await startLoopbackServer((req, res) => {
      if (req.url === "/api/v1/video/quote") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.2 }));
        return;
      }
      if (req.url === "/api/v1/video/queue") {
        queueCounter += 1;
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ queue_id: `q-pin-${queueCounter}` }));
        return;
      }
      if (req.url === "/api/v1/video/retrieve") {
        retrieveCalls += 1;
        res.writeHead(200, { "Content-Type": "video/mp4" });
        res.end(silentMp4);
        return;
      }
      if (req.url === "/api/v1/video/complete") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ ok: true }));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    const recorded: PinnedTransportRequest[] = [];
    const transport = createLoopbackHostRouterTransport(
      { [MOCK_VENICE_HOST]: mockServer.port },
      recorded,
    );
    const ssrfOptions = { resolveAll: PUBLIC_DNS };
    const secrets = new MemorySecretStore();
    await secrets.set("provider.venice.apiKey", "venice-pin-key");
    const settingsObj = makeMinimalSettings([MOCK_VENICE_HOST]);
    const botPlatform = createBotPlatformWiring({
      db,
      homeDir,
      runners: createEmptyRunnerRouter(),
      settings: () => settingsObj,
      secrets,
      mediaSsrfOptions: ssrfOptions,
      mediaTransport: transport,
    });
    const botStore = new BotStore(db, {
      skipSchemaInit: true,
      allowedEndpointHosts: [MOCK_VENICE_HOST],
      now: () => nowMs,
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-shared-vid",
      harness: "http-media",
      model: "wan-2.1-t2v",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: MOCK_VENICE_ENDPOINT,
      adapter: "venice",
    });
    const bot = botStore.createBot({
      botId: "bot-pinning",
      slug: "pinning-bot",
      displayName: "Pinning Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-pinning"),
      autonomyLevel: 3,
      execTier: 1,
    }).bot;

    // Two routines sharing the SAME binding: routine-audio requires audio=true, routine-silent has audio=false
    botStore.setBotRouteSteps(
      bot.botId,
      [
        {
          seq: 1,
          stepKey: "render_with_audio",
          slot: "bot_media",
          bindingId: "bind-shared-vid",
          paramsJson: JSON.stringify({ kind: "video", duration: "5s", audio: true }),
        },
      ],
      "routine-audio",
    );
    botStore.setBotRouteSteps(
      bot.botId,
      [
        {
          seq: 1,
          stepKey: "render_silent",
          slot: "bot_media",
          bindingId: "bind-shared-vid",
          paramsJson: JSON.stringify({ kind: "video", duration: "5s", audio: false }),
        },
      ],
      "routine-silent",
    );

    const runAudio = await executeBotRunLive({
      db,
      botId: bot.botId,
      routineKey: "routine-audio",
      prompt: "Audio video",
      actorId: "local-human",
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
      now: () => nowMs,
    });
    expect(runAudio.ok).toBe(true);
    if (!runAudio.ok) return;

    // Verify bot_media step persisted with write_external & side_effect=1
    const stepRow = db
      .prepare("SELECT action_class, side_effect FROM bot_run_steps WHERE run_id = ? LIMIT 1")
      .get(runAudio.run.runId) as { action_class: string; side_effect: number };
    expect(stepRow).toEqual({ action_class: "write_external", side_effect: 1 });

    nowMs += 100;
    const runSilent = await executeBotRunLive({
      db,
      botId: bot.botId,
      routineKey: "routine-silent",
      prompt: "Silent video",
      actorId: "local-human",
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
      now: () => nowMs,
    });
    expect(runSilent.ok).toBe(true);
    if (!runSilent.ok) return;

    const poller = createMediaJobPoller({
      db,
      secrets,
      vault: botPlatform.ports.vault,
      settings: () => settingsObj,
      ssrfOptions,
      transport,
    });
    const driver = new P45RunDriver({
      db,
      vault: botPlatform.ports.vault,
      clock: { nowMs: () => nowMs },
      mediaSlotLedger: botPlatform.mediaSlotLedger,
      mediaJobPoller: poller,
    });

    await driver.drainOnce();

    const runtime = new BotRunRuntime(db, {
      vault: botPlatform.ports.vault,
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    // Silent MP4 fails audio=true routine -> NEEDS_YOU, passes audio=false routine -> AWAITING_SIGNOFF!
    expect(runtime.getRun(runAudio.run.runId)?.state).toBe("NEEDS_YOU");
    expect(runtime.getRun(runSilent.run.runId)?.state).toBe("AWAITING_SIGNOFF");

    // Now test mid-flight binding mutation: submit a 3rd job, mutate model, poll -> 0 network calls & uncertain!
    nowMs += 100;
    const runMutate = await executeBotRunLive({
      db,
      botId: bot.botId,
      routineKey: "routine-silent",
      prompt: "Mutated binding video",
      actorId: "local-human",
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
      now: () => nowMs,
    });
    expect(runMutate.ok).toBe(true);
    if (!runMutate.ok) return;

    const mutateEffect = botPlatform.mediaSlotLedger.listActiveSubmittedEffects({
      runId: runMutate.run.runId,
    })[0];
    expect(mutateEffect).toBeDefined();

    // Mutate binding model mid-flight
    botStore.upsertProviderBinding({
      bindingId: "bind-shared-vid",
      harness: "http-media",
      model: "mutated-model-v2",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: MOCK_VENICE_ENDPOINT,
      adapter: "venice",
    });

    const retrieveCallsBeforeMutation = retrieveCalls;
    await driver.drainOnce();
    expect(retrieveCalls).toBe(retrieveCallsBeforeMutation);
    expect(botPlatform.mediaSlotLedger.getEffect(mutateEffect?.effectId ?? "")?.state).toBe(
      "uncertain",
    );
    expect(runtime.getRun(runMutate.run.runId)?.state).toBe("NEEDS_YOU");

    // Now test atomic E-Stop quarantine via POST /api/bots/estop even without runDriver
    nowMs += 100;
    const runEstop = await executeBotRunLive({
      db,
      botId: bot.botId,
      routineKey: "routine-silent",
      prompt: "Atomic E-Stop video",
      actorId: "local-human",
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
      now: () => nowMs,
    });
    expect(runEstop.ok).toBe(true);
    if (!runEstop.ok) return;
    const estopEffect = botPlatform.mediaSlotLedger.listActiveSubmittedEffects({
      runId: runEstop.run.runId,
    })[0];
    expect(estopEffect?.state).toBe("submitted");

    const app = new Hono();
    app.route(
      "/api/bots",
      createBotsRoutes({
        db,
        botPlatform,
        secrets,
        settings: { get: () => settingsObj },
        ssrfOptions,
        transport,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
      }),
    );
    const estopRes = await app.request(
      "/api/bots/estop",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ active: true, reason: "atomic_quarantine_test" }),
      },
      LOOPBACK_ENV,
    );
    expect(estopRes.status).toBe(200);
    // Effect MUST already be uncertain atomically inside the E-Stop transaction (even with no runDriver!)
    expect(botPlatform.mediaSlotLedger.getEffect(estopEffect?.effectId ?? "")?.state).toBe(
      "uncertain",
    );
  });

  it("enforces policy-engine pre-execution approval guard for bot_media, refuses missing reference images before submission, and blocks routine safe dry-run with bot_media steps", async () => {
    const nowMs = 1_766_500_000_000;
    const homeDir = createTempDir("af-http-media-e2e-policy-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;

    let providerHits = 0;
    const mockServer = await startLoopbackServer((req, res) => {
      providerHits += 1;
      if (req.url === "/api/v1/video/quote") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.3 }));
        return;
      }
      if (req.url === "/api/v1/video/queue") {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ queue_id: "q-approved-1" }));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    const recorded: PinnedTransportRequest[] = [];
    const transport = createLoopbackHostRouterTransport(
      { [MOCK_VENICE_HOST]: mockServer.port },
      recorded,
    );
    const ssrfOptions = { resolveAll: PUBLIC_DNS };
    const secrets = new MemorySecretStore();
    await secrets.set("provider.venice.apiKey", "venice-policy-key");
    const settingsObj = makeMinimalSettings([MOCK_VENICE_HOST]);
    const botPlatform = createBotPlatformWiring({
      db,
      homeDir,
      runners: createEmptyRunnerRouter(),
      settings: () => settingsObj,
      secrets,
      mediaSsrfOptions: ssrfOptions,
      mediaTransport: transport,
    });
    const botStore = new BotStore(db, {
      skipSchemaInit: true,
      allowedEndpointHosts: [MOCK_VENICE_HOST],
      now: () => nowMs,
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-venice-policy",
      harness: "http-media",
      model: "wan-2.1-t2v",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: MOCK_VENICE_ENDPOINT,
      adapter: "venice",
    });

    const lowAutonomyBot = botStore.createBot({
      botId: "bot-media-l1",
      slug: "media-l1-bot",
      displayName: "L1 Media Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-l1"),
      autonomyLevel: 1,
      execTier: 1,
    }).bot;
    botStore.setBotRouteSteps(lowAutonomyBot.botId, [
      {
        seq: 1,
        stepKey: "render_video",
        slot: "bot_media",
        bindingId: "bind-venice-policy",
        paramsJson: JSON.stringify({ kind: "video", duration: "5s", audio: false }),
      },
    ]);

    const pausedRes = await executeBotRunLive({
      db,
      botId: lowAutonomyBot.botId,
      prompt: "Generate L1 video",
      actorId: "local-human",
      authorityCeiling: 1,
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
      now: () => nowMs,
    });
    expect(pausedRes.ok).toBe(true);
    if (!pausedRes.ok) return;
    expect(pausedRes.run.state).toBe("WAITING_APPROVAL");
    expect(providerHits).toBe(0);
    expect(
      botPlatform.mediaSlotLedger.listByStates(["reserved", "submitted", "committed", "uncertain"]),
    ).toEqual([]);

    const pendingApprovals = db
      .prepare(
        `SELECT approval_id, action_class, status
           FROM bot_approvals
          WHERE bot_id = ? AND run_id = ?`,
      )
      .all(lowAutonomyBot.botId, pausedRes.run.runId) as Array<{
      readonly approval_id: string;
      readonly action_class: string;
      readonly status: string;
    }>;
    expect(pendingApprovals).toHaveLength(1);
    expect(pendingApprovals[0]).toMatchObject({
      action_class: "write_external",
      status: "pending",
    });

    const approved = approveRequestRecord(db, pendingApprovals[0]?.approval_id ?? "", {
      approvedBy: "local-human",
      channel: "desktop",
      nowMs: nowMs + 100,
    });
    expect(approved?.status).toBe("approved");

    const resumedRes = await executeBotRunLive({
      db,
      botId: lowAutonomyBot.botId,
      runId: pausedRes.run.runId,
      prompt: "Generate L1 video",
      actorId: "local-human",
      authorityCeiling: 1,
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
      now: () => nowMs + 200,
    });
    expect(resumedRes.ok).toBe(true);
    if (!resumedRes.ok) return;
    expect(resumedRes.run.state).toBe("WAITING_DELEGATION");
    expect(providerHits).toBe(2);
    const consumedApproval = db
      .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
      .get(pendingApprovals[0]?.approval_id ?? "") as { readonly status: string };
    expect(consumedApproval.status).toBe("consumed");

    const missingRefBot = botStore.createBot({
      botId: "bot-media-missing-ref",
      slug: "media-missing-ref-bot",
      displayName: "Missing Ref Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-missing-ref"),
      autonomyLevel: 3,
      execTier: 1,
    }).bot;
    botStore.setBotRouteSteps(missingRefBot.botId, [
      {
        seq: 1,
        stepKey: "render_missing_ref",
        slot: "bot_media",
        bindingId: "bind-venice-policy",
        paramsJson: JSON.stringify({
          kind: "video",
          duration: "5s",
          referenceImageSha256: "f".repeat(64),
        }),
      },
    ]);
    const hitsBeforeMissingRef = providerHits;
    const missingRefRes = await executeBotRunLive({
      db,
      botId: missingRefBot.botId,
      prompt: "Video with missing ref image",
      actorId: "local-human",
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
      now: () => nowMs + 300,
    });
    expect(missingRefRes).toMatchObject({
      ok: false,
      status: 400,
      code: "reference_image_unavailable",
    });
    expect(providerHits).toBe(hitsBeforeMissingRef);

    db.prepare(
      `INSERT INTO bot_watch_cursors (
         watch_id, bot_id, routine_id, baseline_recorded, change_seq,
         last_digest_sha256, watermark_json, consecutive_errors,
         needs_you_card_id, watch_disabled, updated_at
       ) VALUES ('watch-dry-media', ?, 'routine-media-dry', 0, 0, NULL, ?, 0, NULL, 1, ?)`,
    ).run(
      missingRefBot.botId,
      JSON.stringify({ routineMeta: { title: "Media Dry Routine", promptMd: "Run media" } }),
      nowMs,
    );
    let dryRunHarnessCalls = 0;
    const app = new Hono();
    app.route(
      "/api/bots",
      createBotsRoutes({
        db,
        botPlatform,
        secrets,
        settings: { get: () => settingsObj },
        ssrfOptions,
        transport,
        dryRunHarness: async () => {
          dryRunHarnessCalls += 1;
          return { summary: "should never run" };
        },
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
      }),
    );
    const routineDryRes = await app.request(
      `/api/bots/${missingRefBot.botId}/routines/routine-media-dry/run`,
      { method: "POST" },
      LOOPBACK_ENV,
    );
    expect(routineDryRes.status).toBe(400);
    expect(await routineDryRes.json()).toMatchObject({
      error: { code: "dry_run_media_step_forbidden" },
    });
    expect(dryRunHarnessCalls).toBe(0);
    expect(providerHits).toBe(hitsBeforeMissingRef);
  });

  it("resumes WAITING_APPROVAL L1 media run on owner ticket approval via POST /api/bots/tickets/dispatch and bounds live-run keychain lookup by timeout", async () => {
    const homeDir = createTempDir("af-http-media-e2e-approval-resume-");
    const opened = openDatabase(":memory:");
    activeClosers.push(() => opened.close());
    const db = opened.client;

    let draftLlmCalls = 0;
    let videoQuoteCalls = 0;
    let videoQueueCalls = 0;
    let lastQueuedPrompt = "";
    const mockServer = await startLoopbackServer((req, res, bodyText) => {
      const parsed = bodyText ? (JSON.parse(bodyText) as Record<string, unknown>) : {};
      if (req.url === "/v1/chat/completions") {
        draftLlmCalls += 1;
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            model: "draft-model-v1",
            choices: [
              {
                message: {
                  role: "assistant",
                  content: `Drafted storyboard #${draftLlmCalls}: neon rain over rooftop garden`,
                },
              },
            ],
            usage: { prompt_tokens: 10, completion_tokens: 10, total_tokens: 20 },
          }),
        );
        return;
      }
      if (req.url === "/api/v1/video/quote") {
        videoQuoteCalls += 1;
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ quote: 0.25 }));
        return;
      }
      if (req.url === "/api/v1/video/queue") {
        videoQueueCalls += 1;
        lastQueuedPrompt = typeof parsed.prompt === "string" ? parsed.prompt : "";
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ queue_id: "q-ticket-resumed-1" }));
        return;
      }
      res.writeHead(404);
      res.end();
    });

    const recorded: PinnedTransportRequest[] = [];
    const transport = createLoopbackHostRouterTransport(
      {
        [MOCK_OPENAI_HOST]: mockServer.port,
        [MOCK_VENICE_HOST]: mockServer.port,
      },
      recorded,
    );
    const ssrfOptions = { resolveAll: PUBLIC_DNS };
    const secrets = new MemorySecretStore();
    await secrets.set("provider.openai-text.apiKey", "text-secret-resume");
    await secrets.set("provider.venice.apiKey", "venice-secret-resume");
    const settingsObj = makeMinimalSettings([MOCK_OPENAI_HOST, MOCK_VENICE_HOST]);
    const botPlatform = createBotPlatformWiring({
      db,
      homeDir,
      runners: createEmptyRunnerRouter(),
      settings: () => settingsObj,
      secrets,
      mediaSsrfOptions: ssrfOptions,
      mediaTransport: transport,
    });
    const botStore = new BotStore(db, {
      skipSchemaInit: true,
      allowedEndpointHosts: [MOCK_OPENAI_HOST, MOCK_VENICE_HOST],
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-draft-resume",
      harness: "openai-compat",
      model: "draft-model-v1",
      authMode: "vault_ref",
      vaultRef: "vault:provider.openai-text.apiKey",
      endpoint: MOCK_OPENAI_ENDPOINT,
    });
    botStore.upsertProviderBinding({
      bindingId: "bind-venice-resume",
      harness: "http-media",
      model: "wan-2.1-t2v",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: MOCK_VENICE_ENDPOINT,
      adapter: "venice",
    });

    const l1Bot = botStore.createBot({
      botId: "bot-l1-ticket-resume",
      slug: "l1-ticket-resume-bot",
      displayName: "L1 Ticket Resume Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-l1-ticket-resume"),
      autonomyLevel: 1,
      execTier: 1,
    }).bot;
    botStore.setBotRouteSteps(l1Bot.botId, [
      {
        seq: 1,
        stepKey: "draft_prompt",
        slot: "bot_draft",
        bindingId: "bind-draft-resume",
      },
      {
        seq: 2,
        stepKey: "render_video",
        slot: "bot_media",
        bindingId: "bind-venice-resume",
        paramsJson: JSON.stringify({ kind: "video", duration: "5s", audio: false }),
      },
    ]);

    const app = new Hono();
    app.route(
      "/api/bots",
      createBotsRoutes({
        db,
        botPlatform,
        secrets,
        settings: { get: () => settingsObj },
        ssrfOptions,
        transport,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
      }),
    );

    const runRes = await app.request(
      `/api/bots/${l1Bot.botId}/runs`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Make a rooftop rain promo video" }),
      },
      LOOPBACK_ENV,
    );
    expect(runRes.status).toBe(201);
    const runBody = (await runRes.json()) as { run: { runId: string; state: string } };
    const runId = runBody.run.runId;
    expect(runBody.run.state).toBe("WAITING_APPROVAL");
    expect(draftLlmCalls).toBe(1);
    expect(videoQuoteCalls).toBe(0);
    expect(videoQueueCalls).toBe(0);

    const approvalsRes = await app.request(
      `/api/bots/approvals?botId=${l1Bot.botId}`,
      undefined,
      LOOPBACK_ENV,
    );
    expect(approvalsRes.status).toBe(200);
    const approvalsBody = (await approvalsRes.json()) as {
      cards: Array<{
        approvalId: string;
        payloadSha256: string;
        policyEpoch: number;
        runId: string;
      }>;
    };
    const mediaApprovalCard = approvalsBody.cards.find((card) => card.runId === runId);
    expect(mediaApprovalCard).toBeDefined();

    const issueRes = await app.request(
      "/api/bots/tickets/issue",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          approvalId: mediaApprovalCard?.approvalId,
          action: "approve",
          payloadSha256: mediaApprovalCard?.payloadSha256,
          policyEpoch: mediaApprovalCard?.policyEpoch,
        }),
      },
      LOOPBACK_ENV,
    );
    expect(issueRes.status).toBe(201);
    const { ticket } = (await issueRes.json()) as { ticket: unknown };

    const dispatchRes = await app.request(
      "/api/bots/tickets/dispatch",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "ticket", ticket }),
      },
      LOOPBACK_ENV,
    );
    expect(dispatchRes.status).toBe(200);

    const runtime = new BotRunRuntime(db, {
      vault: botPlatform.ports.vault,
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    expect(runtime.getRun(runId)?.state).toBe("WAITING_DELEGATION");
    expect(draftLlmCalls).toBe(1);
    expect(videoQuoteCalls).toBe(1);
    expect(videoQueueCalls).toBe(1);
    expect(lastQueuedPrompt).toContain("Drafted storyboard #1: neon rain over rooftop garden");
    expect(runtime.listSteps(runId).every((step) => step.state === "succeeded")).toBe(true);
    const approvalAfter = db
      .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
      .get(mediaApprovalCard?.approvalId ?? "") as { readonly status: string };
    expect(approvalAfter.status).toBe("consumed");

    // Slow keychain lookup in live-run media step aborts on timeout and clears activeMap
    const l3Bot = botStore.createBot({
      botId: "bot-l3-slow-keychain",
      slug: "l3-slow-keychain-bot",
      displayName: "L3 Slow Keychain Bot",
      kind: "specialist",
      role: "studio",
      soulSha256: sha256Hex("soul-l3-slow-keychain"),
      autonomyLevel: 3,
      execTier: 1,
    }).bot;
    botStore.setBotRouteSteps(l3Bot.botId, [
      {
        seq: 1,
        stepKey: "render_slow_secret",
        slot: "bot_media",
        bindingId: "bind-venice-resume",
        paramsJson: JSON.stringify({ kind: "video", duration: "5s", audio: false }),
      },
    ]);
    const hangingSecrets: SecretStore = {
      backend: "keyring",
      get: () => new Promise<string | null>(() => undefined),
      set: async () => undefined,
      delete: async () => undefined,
    };
    const startedAt = Date.now();
    const timedOutRes = await executeBotRunLive({
      db,
      botId: l3Bot.botId,
      prompt: "Timeout during keychain lookup",
      actorId: "local-human",
      timeoutMs: 120,
      vault: botPlatform.ports.vault,
      media: {
        secrets: hangingSecrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
    });
    expect(timedOutRes.ok).toBe(false);
    if (!timedOutRes.ok) {
      expect(timedOutRes.code).toBe("model_timeout");
    }
    expect(Date.now() - startedAt).toBeLessThan(4_000);

    // Follow-up run on the same bot must NOT fail with bot_busy
    const followUpRes = await executeBotRunLive({
      db,
      botId: l3Bot.botId,
      prompt: "Follow-up run after keychain timeout",
      actorId: "local-human",
      vault: botPlatform.ports.vault,
      media: {
        secrets,
        settings: () => settingsObj,
        ledger: botPlatform.mediaSlotLedger,
        ssrfOptions,
        transport,
      },
    });
    expect(followUpRes.ok).toBe(true);
    if (followUpRes.ok) {
      expect(followUpRes.run.state).toBe("WAITING_DELEGATION");
    }
  });
});
