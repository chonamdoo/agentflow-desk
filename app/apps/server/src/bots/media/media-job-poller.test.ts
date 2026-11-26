import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it } from "vitest";
import type { SecretStore } from "../../services/secrets";
import { MediaSlotLedger } from "../content/media-slot-ledger";
import { BotStore } from "../core/bot-store";
import { createDiskArtifactVault } from "../p45-wiring/adapters";
import { BotRunRuntime } from "../runtime/run-fsm";
import { MediaAdapterRegistry } from "./media-adapter";
import { createMediaJobPoller } from "./media-job-poller";

const openDbs: DatabaseSync[] = [];
const tempDirs: string[] = [];

afterEach(() => {
  while (openDbs.length > 0) {
    openDbs.pop()?.close();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function setupPollerFixture() {
  const db = new DatabaseSync(":memory:");
  openDbs.push(db);
  const botStore = new BotStore(db, { allowedEndpointHosts: ["api.venice.test"] });
  botStore.upsertProviderBinding({
    bindingId: "bind-venice-poller",
    harness: "http-media",
    model: "wan-2.1-t2v",
    authMode: "vault_ref",
    vaultRef: "vault:provider.venice.apiKey",
    endpoint: "https://api.venice.test/api/v1",
    adapter: "venice",
  });
  botStore.createBot({
    botId: "bot-poller-1",
    slug: "poller-bot",
    displayName: "Poller Bot",
    kind: "specialist",
    role: "studio",
    soulSha256: sha256Hex("soul-poller"),
    autonomyLevel: 3,
  });
  const vault = createDiskArtifactVault(makeTempDir("af-poller-vault-"));
  const runtime = new BotRunRuntime(db, {
    vault,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  });
  const ledger = new MediaSlotLedger({ db });
  runtime.createRun({
    runId: "run-poller-1",
    botId: "bot-poller-1",
    domain: "studio",
    chainId: "chain-poller-1",
    rootPrincipal: "owner",
    taint: false,
    authorityCeiling: 3,
    policyEpoch: 1,
  });
  runtime.transitionRun("run-poller-1", "RUNNING", { reasonCode: "start" });
  runtime.transitionRun("run-poller-1", "WAITING_DELEGATION", { reasonCode: "queued" });

  const reserved = ledger.reserveEffect({
    botId: "bot-poller-1",
    runId: "run-poller-1",
    slotIndex: 0,
    kind: "video",
    accountId: "bind-venice-poller",
    targetChannelOrRecipient: "http-media:venice:wan-2.1-t2v",
    approvedIntentSha256: sha256Hex("intent-poller-1"),
    artifactSha256: sha256Hex("artifact-poller-1"),
    estimatedCostMicros: 250_000,
    budgetCeilingMicros: 10_000_000,
  });
  if (reserved.status !== "reserved") {
    throw new Error(`Unexpected reserve status ${reserved.status}`);
  }
  const effect = ledger.markSubmitted(reserved.record.effectId, {
    remoteJobId: "q-poller-1",
  });
  return { db, botStore, vault, runtime, ledger, effect };
}

describe("createMediaJobPoller fail-closed snapshot & keychain deadline", () => {
  it("fails closed with media_binding_snapshot_missing and 0 network calls when media.job_submitted snapshot is absent or mismatched", async () => {
    const { db, vault, runtime, effect } = setupPollerFixture();
    let pollCalls = 0;
    let cancelCalls = 0;
    const registry = new MediaAdapterRegistry();
    registry.register({
      id: "venice",
      kinds: ["video"],
      async submit() {
        return { kind: "queued", remoteJobId: "unused" };
      },
      async poll() {
        pollCalls += 1;
        return { status: "pending" };
      },
      async cancel() {
        cancelCalls += 1;
      },
    });
    const secrets: SecretStore = {
      backend: "keyring",
      async get() {
        return "sk-venice-secret";
      },
      async set() {
        return undefined;
      },
      async delete() {
        return undefined;
      },
    };
    const poller = createMediaJobPoller({
      db,
      secrets,
      vault,
      registry,
      settings: () => ({ providers: { httpEndpointHosts: ["api.venice.test"] } }),
    });

    const missingResult = await poller.pollEffect(effect, {
      timeoutMs: 1_000,
      signal: new AbortController().signal,
    });
    expect(missingResult).toEqual({ status: "failed", code: "media_binding_snapshot_missing" });
    expect(await poller.cancelEffect?.(effect, { timeoutMs: 1_000 })).toBe(false);
    expect(pollCalls).toBe(0);
    expect(cancelCalls).toBe(0);

    runtime.appendEvent("run-poller-1", "media.job_submitted", {
      effectId: effect.effectId,
      remoteJobId: "q-different-job-id",
      adapter: "venice",
      bindingId: "bind-venice-poller",
      endpoint: "https://api.venice.test/api/v1",
      model: "wan-2.1-t2v",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      requireAudioTrack: false,
    });
    const mismatchedResult = await poller.pollEffect(effect, {
      timeoutMs: 1_000,
      signal: new AbortController().signal,
    });
    expect(mismatchedResult).toEqual({ status: "failed", code: "media_binding_snapshot_missing" });
    expect(pollCalls).toBe(0);

    runtime.appendEvent("run-poller-1", "media.job_submitted", {
      effectId: effect.effectId,
      remoteJobId: "q-poller-1",
      adapter: "venice",
      bindingId: "bind-venice-poller",
      endpoint: "https://api.venice.test/api/v1",
      model: "wan-2.1-t2v",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      requireAudioTrack: false,
    });
    const matchedResult = await poller.pollEffect(effect, {
      timeoutMs: 1_000,
      signal: new AbortController().signal,
    });
    expect(matchedResult).toEqual({ status: "pending" });
    expect(pollCalls).toBe(1);
    expect(await poller.cancelEffect?.(effect, { timeoutMs: 1_000 })).toBe(true);
    expect(cancelCalls).toBe(1);
  });

  it("bounds slow keychain lookups by poll deadline and AbortSignal with 0 network calls", async () => {
    const { db, vault, runtime, effect } = setupPollerFixture();
    runtime.appendEvent("run-poller-1", "media.job_submitted", {
      effectId: effect.effectId,
      remoteJobId: "q-poller-1",
      adapter: "venice",
      bindingId: "bind-venice-poller",
      endpoint: "https://api.venice.test/api/v1",
      model: "wan-2.1-t2v",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      requireAudioTrack: false,
    });

    let pollCalls = 0;
    const registry = new MediaAdapterRegistry();
    registry.register({
      id: "venice",
      kinds: ["video"],
      async submit() {
        return { kind: "queued", remoteJobId: "unused" };
      },
      async poll() {
        pollCalls += 1;
        return { status: "pending" };
      },
    });

    const hangingSecrets: SecretStore = {
      backend: "keyring",
      async get() {
        return await new Promise<string | null>(() => undefined);
      },
      async set() {
        return undefined;
      },
      async delete() {
        return undefined;
      },
    };
    const poller = createMediaJobPoller({
      db,
      secrets: hangingSecrets,
      vault,
      registry,
      settings: () => ({ providers: { httpEndpointHosts: ["api.venice.test"] } }),
    });

    const timeoutStart = Date.now();
    await expect(
      poller.pollEffect(effect, {
        timeoutMs: 40,
        downloadTimeoutMs: 500,
        signal: new AbortController().signal,
      }),
    ).rejects.toMatchObject({ code: "transfer_timeout" });
    expect(Date.now() - timeoutStart).toBeLessThan(300);

    const ac = new AbortController();
    const abortTimer = setTimeout(() => ac.abort(), 25);
    abortTimer.unref();
    const abortStart = Date.now();
    await expect(
      poller.pollEffect(effect, {
        timeoutMs: 5_000,
        downloadTimeoutMs: 5_000,
        signal: ac.signal,
      }),
    ).rejects.toMatchObject({ code: "transfer_aborted" });
    clearTimeout(abortTimer);
    expect(Date.now() - abortStart).toBeLessThan(300);
    expect(pollCalls).toBe(0);
  });
});
