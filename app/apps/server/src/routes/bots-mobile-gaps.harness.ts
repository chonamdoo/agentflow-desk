import { createHash, generateKeyPairSync, type KeyObject, sign } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  BotRealtimeEvent,
  type BotRealtimeEvent as BotRealtimeEventType,
} from "@codeden/contracts";
import { createApprovalRequestRecord } from "../bots/core/bot-approvals-store";
import { BotStore } from "../bots/core/bot-store";
import { createBotPlatformWiring } from "../bots/p45-wiring/adapters";
import type { BotModelExecutor } from "../bots/runtime/bot-live-run";
import { BotRunRuntime } from "../bots/runtime/run-fsm";
import { openDatabase } from "../db/client";
import { EventStore } from "../events/store";
import { setRequestMobileSession } from "../network/ingress";
import { createBotRealtimeBroadcaster } from "../realtime/bot-events";
import { runnerPort, singleRunner } from "../services/runner-port";
import { resolveBotRouteActor } from "./api";
import { createBotsRoutes } from "./bots";
import { createBotsGenUiRoutes } from "./bots-genui";

export interface DeviceSigner {
  /** Base64 DER ECDSA signature over the UTF-8 bytes of a signing payload. */
  readonly sign: (signingPayload: string) => string;
}

export function signerFor(privateKey: KeyObject): DeviceSigner {
  return {
    sign: (payload) =>
      sign("sha256", Buffer.from(payload, "utf8"), {
        key: privateKey,
        dsaEncoding: "der",
      }).toString("base64"),
  };
}

const tempDirs: string[] = [];
export const LOOPBACK_ENV = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };
export const REMOTE_ENV = { incoming: { socket: { remoteAddress: "100.64.0.9" } } };

export function removeHarnessDirs(): void {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
}

export function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

export function createHarness(options: { ownerInputExecutor?: BotModelExecutor } = {}) {
  const homeDir = mkdtempSync(join(tmpdir(), "afdesk-mobile-gaps-"));
  tempDirs.push(homeDir);
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const botPlatform = createBotPlatformWiring({
    db,
    homeDir,
    afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
    resolveRepoPath: () => homeDir,
    runners: singleRunner(runnerPort(() => undefined)),
  });
  const events: BotRealtimeEventType[] = [];
  const broadcaster = createBotRealtimeBroadcaster({
    hub: { broadcastBotEvent: (event) => events.push(BotRealtimeEvent.parse(event)) },
    store: new EventStore(opened.db),
  });
  const deviceKeys = new Map<string, string>();
  const routes = createBotsRoutes({
    db,
    botPlatform,
    broadcaster,
    biometricKeyFor: (deviceId) => deviceKeys.get(deviceId),
    ...(options.ownerInputExecutor ? { ownerInputExecutor: options.ownerInputExecutor } : {}),
    resolveActor: resolveBotRouteActor,
  });
  const genUi = createBotsGenUiRoutes({ db, broadcaster, resolveActor: resolveBotRouteActor });
  const botStore = new BotStore(db, { skipSchemaInit: true });
  botStore.createBot({
    botId: "bot-fin",
    slug: "bot-fin",
    displayName: "Finance Recon",
    kind: "specialist",
    role: "ops",
    soulSha256: sha256Hex("soul-fin"),
    autonomyLevel: 1,
    execTier: 1,
  });
  /** Pairs a device with a fresh hardware-style key; returns the signer a phone would hold. */
  const registerDevice = (deviceId: string): DeviceSigner => {
    const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "prime256v1" });
    deviceKeys.set(deviceId, publicKey.export({ format: "der", type: "spki" }).toString("base64"));
    return signerFor(privateKey);
  };
  return {
    db,
    botPlatform,
    routes,
    genUi,
    events,
    botStore,
    registerDevice,
    close: () => opened.close(),
  };
}

export type Harness = ReturnType<typeof createHarness>;

export async function post(
  app: {
    request: (
      input: Request | string,
      init?: RequestInit,
      env?: unknown,
    ) => Response | Promise<Response>;
  },
  path: string,
  body: unknown,
  session?: { id: string; scope: "mobile:standard" | "mobile:readonly" },
) {
  const request = new Request(`http://127.0.0.1${path}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (session) setRequestMobileSession(request, session);
  return app.request(request, undefined, session ? REMOTE_ENV : LOOPBACK_ENV);
}

export const OWNER = { id: "mob-owner-1", scope: "mobile:standard" as const };

export function pendingApproval(
  h: Harness,
  overrides: Partial<Parameters<typeof createApprovalRequestRecord>[1]> = {},
) {
  return createApprovalRequestRecord(
    h.db,
    {
      approvalId: "apr-pay-1",
      botId: "bot-fin",
      runId: "run-pay-1",
      actionId: "pay.invoice",
      actionClass: "financial",
      reversible: false,
      tainted: false,
      payloadSha256: sha256Hex("pay-invoice-vendor-a"),
      ttlSec: 300,
      ...overrides,
    },
    Date.now(),
  );
}

export function startRun(h: Harness, runId: string): BotRunRuntime {
  const runtime = new BotRunRuntime(h.db, {
    vault: { get: () => null },
    now: () => Date.now(),
    skipSchemaInit: true,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  });
  runtime.createRun({
    runId,
    botId: "bot-fin",
    domain: "custom",
    chainId: `chain-${runId}`,
    rootPrincipal: "owner",
  });
  runtime.transitionRun(runId, "RUNNING");
  runtime.transitionRun(runId, "NEEDS_YOU", { reasonCode: "approval_pending" });
  return runtime;
}
