import { describe, expect, it } from "vitest";
import {
  assertDedicatedWorkerKind,
  assertNonExtractableP256CryptoKey,
  canAutoRetry,
  createInProcessWorkerBridge,
  DEFAULT_REMOTE_ADAPTER_CONFIG,
  DEFAULT_WEB_PERMISSION_SCOPE,
  encodeHostKeyRotationTranscript,
  exportCanonicalP256PublicKey,
  generateNonExtractableDeviceIdentityKeyPair,
  HostKeyPinStore,
  type HostKeyRotationCertificate,
  isZeroRttForbiddenOperation,
  MakeBeforeBreakRouteController,
  parseSseLastEventId,
  REMOTE_LAN_DWELL_MS,
  REMOTE_MAX_ACTIVE_TICKETS,
  REMOTE_MAX_CONSUMED_TICKETS,
  REMOTE_P256_PUBKEY_LEN,
  REMOTE_PROTOCOL_VERSION,
  REMOTE_REKEY_AFTER_BYTES,
  REMOTE_REKEY_AFTER_MS,
  REMOTE_RESUME_TICKET_TTL_MS,
  REMOTE_WORKER_KIND,
  REMOTE_X25519_KEY_LEN,
  RemoteContinuityAdapter,
  RemoteContinuityError,
  RemoteCursorStore,
  type RemoteWorkerBridgeRequest,
  ResumeTicketStore,
  signWithDeviceIdentityKey,
  validateWorkerBridgeRequest,
} from "@/lib/remote/remote-continuity-adapter";

function makeNoiseKey(fillByte: number): Uint8Array<ArrayBuffer> {
  const key = new Uint8Array(new ArrayBuffer(REMOTE_X25519_KEY_LEN));
  key.fill(fillByte);
  return key;
}

function concatBytes(parts: Uint8Array[]): Uint8Array<ArrayBuffer> {
  const total = parts.reduce((sum, part) => sum + part.byteLength, 0);
  const out = new Uint8Array(new ArrayBuffer(total));
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.byteLength;
  }
  return out;
}

function encodeU16Be(value: number): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(new ArrayBuffer(2));
  new DataView(out.buffer).setUint16(0, value, false);
  return out;
}

function encodeU64Be(value: number): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(new ArrayBuffer(8));
  new DataView(out.buffer).setBigUint64(0, BigInt(value), false);
  return out;
}

async function pinDefaultHost(
  adapter: RemoteContinuityAdapter,
  hostId = "host-1",
  hostKeyEpoch = 1,
): Promise<HostKeyPairResult> {
  const host = await generateHostKeyPair();
  adapter.pinHost({
    hostId,
    hostKeyEpoch,
    identityPubkey: host.rawPubkey,
    noisePubkey: makeNoiseKey(0x11),
  });
  return host;
}

type HostKeyPairResult = {
  pair: CryptoKeyPair;
  rawPubkey: Uint8Array<ArrayBuffer>;
};

async function generateHostKeyPair(): Promise<HostKeyPairResult> {
  const pair = await generateNonExtractableDeviceIdentityKeyPair();
  const rawPubkey = await exportCanonicalP256PublicKey(pair.publicKey);
  return { pair, rawPubkey };
}

async function makeSignedRotationCert(params: {
  hostId: string;
  prevHostKeyEpoch: number;
  newHostKeyEpoch: number;
  oldPair: CryptoKeyPair;
  oldRawPubkey: Uint8Array;
  newPair: CryptoKeyPair;
  newRawPubkey: Uint8Array;
  newNoisePubkey: Uint8Array;
  issuedAtMs: number;
}): Promise<HostKeyRotationCertificate> {
  const draft: HostKeyRotationCertificate = {
    protocolVersion: REMOTE_PROTOCOL_VERSION,
    hostId: params.hostId,
    prevHostKeyEpoch: params.prevHostKeyEpoch,
    newHostKeyEpoch: params.newHostKeyEpoch,
    newHostIdentityPubkey: params.newRawPubkey,
    newHostNoisePubkey: params.newNoisePubkey,
    issuedAtMs: params.issuedAtMs,
    oldKeySignature: new Uint8Array(64),
    newKeySignature: new Uint8Array(64),
  };
  const oldTranscript = encodeHostKeyRotationTranscript(draft, params.oldRawPubkey, "old");
  const newTranscript = encodeHostKeyRotationTranscript(draft, params.oldRawPubkey, "new");
  const oldKeySignature = await signWithDeviceIdentityKey(params.oldPair.privateKey, oldTranscript);
  const newKeySignature = await signWithDeviceIdentityKey(params.newPair.privateKey, newTranscript);
  return {
    ...draft,
    oldKeySignature,
    newKeySignature,
  };
}

function expectErrorCode(fn: () => unknown, expectedCode: string): void {
  try {
    fn();
  } catch (error) {
    expect(error).toBeInstanceOf(RemoteContinuityError);
    expect((error as RemoteContinuityError).code).toBe(expectedCode);
    return;
  }
  throw new Error(`Expected RemoteContinuityError(${expectedCode})`);
}

async function expectAsyncErrorCode(
  fn: () => Promise<unknown>,
  expectedCode: string,
): Promise<void> {
  try {
    await fn();
  } catch (error) {
    expect(error).toBeInstanceOf(RemoteContinuityError);
    expect((error as RemoteContinuityError).code).toBe(expectedCode);
    return;
  }
  throw new Error(`Expected RemoteContinuityError(${expectedCode})`);
}

describe("remote-continuity-adapter defaults and Web security floor", () => {
  it("defaults to opt-in disabled, mobile:readonly, and dedicated_worker", () => {
    const adapter = new RemoteContinuityAdapter();
    expect(DEFAULT_REMOTE_ADAPTER_CONFIG.enabled).toBe(false);
    expect(DEFAULT_WEB_PERMISSION_SCOPE).toBe("mobile:readonly");
    expect(DEFAULT_REMOTE_ADAPTER_CONFIG.workerKind).toBe(REMOTE_WORKER_KIND);
    expect(adapter.isEnabled()).toBe(false);
    expect(adapter.isRevoked()).toBe(false);
    expect(adapter.getPermissionScope()).toBe("mobile:readonly");
    expect(adapter.getWorkerKind()).toBe("dedicated_worker");
    expectErrorCode(() => adapter.activateRoute("r1", "relay", 1, 1000, true), "adapter_disabled");
  });

  it("rejects service_worker and elevated Web scopes at construction and bridge boundary", () => {
    expectErrorCode(() => assertDedicatedWorkerKind("service_worker"), "unsupported_worker_kind");
    expectErrorCode(
      () =>
        new RemoteContinuityAdapter({
          enabled: true,
          workerKind: "service_worker" as "dedicated_worker",
        }),
      "unsupported_worker_kind",
    );
    expectErrorCode(
      () =>
        new RemoteContinuityAdapter({
          enabled: true,
          permissionScope: "owner" as "mobile:readonly",
        }),
      "web_scope_floor_violation",
    );
    expectErrorCode(
      () =>
        new RemoteContinuityAdapter({
          enabled: true,
          canApproveEnrollments: true,
        }),
      "web_scope_floor_violation",
    );
    expectErrorCode(
      () =>
        validateWorkerBridgeRequest({
          requestId: "req-1",
          workerKind: "service_worker",
          kind: "snapshot",
        }),
      "unsupported_worker_kind",
    );
  });
});

describe("non-extractable Web Crypto P-256 enforcement", () => {
  it("generates and registers a real non-extractable P-256 keypair", async () => {
    const pair = await generateNonExtractableDeviceIdentityKeyPair();
    expect(pair.privateKey.extractable).toBe(false);
    assertNonExtractableP256CryptoKey(pair.privateKey, "private");
    const rawPub = await exportCanonicalP256PublicKey(pair.publicKey);
    expect(rawPub.byteLength).toBe(REMOTE_P256_PUBKEY_LEN);
    expect(rawPub[0]).toBe(0x04);

    const adapter = new RemoteContinuityAdapter({ enabled: true });
    adapter.registerDeviceIdentityKey(pair.privateKey);
    expect(adapter.hasDeviceIdentityKey()).toBe(true);
  });

  it("rejects extractable private keys and missing SubtleCrypto fail-closed", async () => {
    const extractablePair = await crypto.subtle.generateKey(
      { name: "ECDSA", namedCurve: "P-256" },
      true,
      ["sign", "verify"],
    );
    expect(extractablePair.privateKey.extractable).toBe(true);
    expectErrorCode(
      () => assertNonExtractableP256CryptoKey(extractablePair.privateKey, "private"),
      "extractable_key_rejected",
    );

    const adapter = new RemoteContinuityAdapter({ enabled: true });
    expectErrorCode(
      () => adapter.registerDeviceIdentityKey(extractablePair.privateKey),
      "extractable_key_rejected",
    );
    expect(adapter.hasDeviceIdentityKey()).toBe(false);

    await expectAsyncErrorCode(
      () => generateNonExtractableDeviceIdentityKeyPair(null),
      "subtle_crypto_unavailable",
    );
    const noCryptoAdapter = new RemoteContinuityAdapter({ enabled: true }, { subtle: null });
    const safePair = await generateNonExtractableDeviceIdentityKeyPair();
    expectErrorCode(
      () => noCryptoAdapter.registerDeviceIdentityKey(safePair.privateKey),
      "subtle_crypto_unavailable",
    );
  });
});

describe("HostKeyPinStore and af-remote-secure rotation transcript", () => {
  it("encodes host key rotation transcripts byte-for-byte with af-remote-secure", async () => {
    const oldHost = await generateHostKeyPair();
    const newHost = await generateHostKeyPair();
    const newNoise = makeNoiseKey(0x5a);
    const hostId = "host-seoul-01";
    const issuedAtMs = 1_767_000_123_456;
    const cert: HostKeyRotationCertificate = {
      protocolVersion: REMOTE_PROTOCOL_VERSION,
      hostId,
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      newHostIdentityPubkey: newHost.rawPubkey,
      newHostNoisePubkey: newNoise,
      issuedAtMs,
      oldKeySignature: new Uint8Array(64),
      newKeySignature: new Uint8Array(64),
    };

    const encoder = new TextEncoder();
    const expectedOld = concatBytes([
      encoder.encode("nara-remote-host-rotate-v1\0"),
      encoder.encode("old\0"),
      new Uint8Array([REMOTE_PROTOCOL_VERSION]),
      encodeU16Be(hostId.length),
      encoder.encode(hostId),
      encodeU64Be(1),
      encodeU64Be(2),
      oldHost.rawPubkey,
      newHost.rawPubkey,
      newNoise,
      encodeU64Be(issuedAtMs),
    ]);
    const expectedNew = concatBytes([
      encoder.encode("nara-remote-host-rotate-v1\0"),
      encoder.encode("new\0"),
      new Uint8Array([REMOTE_PROTOCOL_VERSION]),
      encodeU16Be(hostId.length),
      encoder.encode(hostId),
      encodeU64Be(1),
      encodeU64Be(2),
      oldHost.rawPubkey,
      newHost.rawPubkey,
      newNoise,
      encodeU64Be(issuedAtMs),
    ]);

    expect(encodeHostKeyRotationTranscript(cert, oldHost.rawPubkey, "old")).toEqual(expectedOld);
    expect(encodeHostKeyRotationTranscript(cert, oldHost.rawPubkey, "new")).toEqual(expectedNew);
  });

  it("applies dual-signed ECDSA P-256 rotation and rejects invalid pins or rotations", async () => {
    const store = new HostKeyPinStore();
    const host1 = await generateHostKeyPair();
    const host2 = await generateHostKeyPair();
    const host3 = await generateHostKeyPair();
    const noise1 = makeNoiseKey(0x11);
    const noise2 = makeNoiseKey(0x22);

    const badPrefix = new Uint8Array(host1.rawPubkey);
    badPrefix[0] = 0x02;
    expectErrorCode(
      () =>
        store.pinInitial({
          hostId: "host-a",
          hostKeyEpoch: 1,
          identityPubkey: badPrefix,
          noisePubkey: noise1,
        }),
      "invalid_key_format",
    );
    expectErrorCode(
      () =>
        store.pinInitial({
          hostId: "host-a",
          hostKeyEpoch: 1,
          identityPubkey: host1.rawPubkey,
          noisePubkey: makeNoiseKey(0x00),
        }),
      "invalid_key_format",
    );

    store.pinInitial({
      hostId: "host-a",
      hostKeyEpoch: 1,
      identityPubkey: host1.rawPubkey,
      noisePubkey: noise1,
    });
    store.pinInitial({
      hostId: "host-a",
      hostKeyEpoch: 1,
      identityPubkey: host1.rawPubkey,
      noisePubkey: noise1,
    });
    expectErrorCode(
      () =>
        store.pinInitial({
          hostId: "host-a",
          hostKeyEpoch: 1,
          identityPubkey: host2.rawPubkey,
          noisePubkey: noise1,
        }),
      "host_key_mismatch",
    );
    expectErrorCode(
      () => store.verifyHostKey("host-a", 0, host1.rawPubkey, noise1),
      "host_epoch_downgrade",
    );
    expectErrorCode(
      () => store.verifyHostKey("host-a", 1, host2.rawPubkey, noise1),
      "host_key_mismatch",
    );

    const unchangedCert = await makeSignedRotationCert({
      hostId: "host-a",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host1.pair,
      newRawPubkey: host1.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 5000,
    });
    await expectAsyncErrorCode(
      () => store.applyRotation(unchangedCert),
      "host_key_rotation_invalid",
    );

    const validCert = await makeSignedRotationCert({
      hostId: "host-a",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host2.pair,
      newRawPubkey: host2.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 5000,
    });

    const wrongOldSig = await signWithDeviceIdentityKey(
      host3.pair.privateKey,
      encodeHostKeyRotationTranscript(validCert, host1.rawPubkey, "old"),
    );
    await expectAsyncErrorCode(
      () => store.applyRotation({ ...validCert, oldKeySignature: wrongOldSig }),
      "host_key_rotation_invalid",
    );

    const wrongNewSig = await signWithDeviceIdentityKey(
      host3.pair.privateKey,
      encodeHostKeyRotationTranscript(validCert, host1.rawPubkey, "new"),
    );
    await expectAsyncErrorCode(
      () => store.applyRotation({ ...validCert, newKeySignature: wrongNewSig }),
      "host_key_rotation_invalid",
    );

    const skippedEpoch = await makeSignedRotationCert({
      hostId: "host-a",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 3,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host2.pair,
      newRawPubkey: host2.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 5000,
    });
    await expectAsyncErrorCode(
      () => store.applyRotation(skippedEpoch),
      "host_key_rotation_invalid",
    );

    const rotated = await store.applyRotation(validCert);
    expect(rotated.hostKeyEpoch).toBe(2);
    expect(rotated.identityPubkey).toEqual(host2.rawPubkey);
    expect(rotated.noisePubkey).toEqual(noise2);
    store.verifyHostKey("host-a", 2, host2.rawPubkey, noise2);
    expectErrorCode(
      () => store.verifyHostKey("host-a", 1, host1.rawPubkey, noise1),
      "host_epoch_downgrade",
    );
  });
});

describe("four-lifetime separation and adapter-wide revocation", () => {
  it("keeps transport_lost separate from device_revoked and user_abort", async () => {
    const adapter = new RemoteContinuityAdapter({ enabled: true });
    await pinDefaultHost(adapter, "host-1", 1);
    adapter.markTaskRunning();
    adapter.activateRoute("relay-1", "relay", 1, 1000, true);
    adapter.issueResumeTicket({
      ticketId: "t-1",
      hostId: "host-1",
      hostKeyEpoch: 1,
      deviceId: "dev-1",
      deviceKeyEpoch: 1,
      permissionEpoch: 0,
      nowMs: 1000,
    });
    adapter.applyCursor({
      eventPermissionEpoch: 0,
      uiApplied: true,
      lastEventId: "r:3,g:9",
    });

    const lost = adapter.disconnect("transport_lost", 1100);
    expect(lost.callAbort).toBe(false);
    expect(lost.callHoldDisconnect).toBe(false);
    expect(lost.wipedState).toBe(false);
    expect(lost.lifetimes).toEqual({
      deviceTrust: "active",
      userTask: "running",
      logicalSession: "suspended",
      physicalSocket: "disconnected",
    });
    expect(adapter.ticketStore.getActiveCount()).toBe(1);
    expect(adapter.cursorStore.formatAgUiLastEventId()).toBe("r:3,g:9");

    const aborted = adapter.disconnect("user_abort", 1200);
    expect(aborted.callAbort).toBe(true);
    expect(aborted.callHoldDisconnect).toBe(false);
    expect(aborted.lifetimes.userTask).toBe("abort_requested");
    expect(aborted.lifetimes.deviceTrust).toBe("active");
  });

  it("wipes cursors, tickets, and routes on revocation and denies subsequent operations", async () => {
    const adapter = new RemoteContinuityAdapter({ enabled: true });
    await pinDefaultHost(adapter, "host-1", 1);
    adapter.activateRoute("relay-1", "relay", 1, 1000, true);
    adapter.openCandidate({
      routeId: "lan-2",
      kind: "lan_direct",
      generation: 2,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      nowMs: 1100,
    });
    adapter.issueResumeTicket({
      ticketId: "t-1",
      hostId: "host-1",
      hostKeyEpoch: 1,
      deviceId: "dev-1",
      deviceKeyEpoch: 1,
      permissionEpoch: 0,
      nowMs: 1200,
    });
    adapter.applyCursor({
      eventPermissionEpoch: 0,
      uiApplied: true,
      lastEventId: "r:5,g:20",
    });

    const revoked = adapter.disconnect("device_revoked", 1300);
    expect(revoked.callAbort).toBe(false);
    expect(revoked.callHoldDisconnect).toBe(true);
    expect(revoked.wipedState).toBe(true);
    expect(revoked.lifetimes.deviceTrust).toBe("revoked");
    expect(revoked.lifetimes.logicalSession).toBe("terminated");
    expect(revoked.lifetimes.physicalSocket).toBe("disconnected");
    expect(adapter.ticketStore.getActiveCount()).toBe(0);
    expect(adapter.cursorStore.formatAgUiLastEventId()).toBeNull();
    expect(adapter.routeController.getActiveRoute()).toBeNull();
    expect(adapter.routeController.getCandidateRoute()).toBeNull();

    expectErrorCode(() => adapter.disconnect("user_abort", 1400), "device_revoked");
    expectErrorCode(() => adapter.writeFrame(1, "read", 10, 1400), "device_revoked");
    expectErrorCode(() => adapter.promoteCandidate("lan-2", 4000), "device_revoked");
    expectErrorCode(
      () =>
        adapter.issueResumeTicket({
          ticketId: "t-2",
          hostId: "host-1",
          hostKeyEpoch: 1,
          deviceId: "dev-1",
          deviceKeyEpoch: 1,
          permissionEpoch: 0,
          nowMs: 1400,
        }),
      "device_revoked",
    );
    expectErrorCode(
      () =>
        adapter.applyCursor({
          eventPermissionEpoch: 0,
          uiApplied: true,
          lastEventId: "g:21",
        }),
      "device_revoked",
    );
    expectErrorCode(() => adapter.enable(), "device_revoked");
  });
});

describe("MakeBeforeBreakRouteController", () => {
  it("enforces pin match, auth, LAN 2s dwell reset, exact generation fencing, rekey, and clock rollback", () => {
    const controller = new MakeBeforeBreakRouteController();
    controller.activateInitialRoute("relay-1", "relay", 1, 1_000, true);
    controller.assertWriteGeneration(1);
    expectErrorCode(() => controller.assertWriteGeneration(0), "stale_generation");
    expectErrorCode(() => controller.assertWriteGeneration(2), "stale_generation");

    controller.openCandidate({
      routeId: "lan-bad-pin",
      kind: "lan_direct",
      generation: 2,
      verifiedHostKeyMatchesPin: false,
      candidateAuthenticated: true,
      nowMs: 1_500,
    });
    expectErrorCode(() => controller.promoteCandidate("lan-bad-pin", 4_000), "host_key_mismatch");

    controller.openCandidate({
      routeId: "lan-unauth",
      kind: "lan_direct",
      generation: 2,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: false,
      nowMs: 4_100,
    });
    expectErrorCode(
      () => controller.promoteCandidate("lan-unauth", 7_000),
      "candidate_unauthenticated",
    );

    controller.openCandidate({
      routeId: "lan-2",
      kind: "lan_direct",
      generation: 2,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      nowMs: 7_100,
    });
    expectErrorCode(
      () => controller.promoteCandidate("lan-2", 7_100 + REMOTE_LAN_DWELL_MS - 1),
      "lan_dwell_incomplete",
    );
    controller.resetLanDwell();
    expect(controller.getLanStableSinceMs()).toBeNull();
    expectErrorCode(() => controller.promoteCandidate("lan-2", 12_000), "lan_dwell_incomplete");
    expect(controller.observeLanStable(12_100)).toBe(0);
    expectErrorCode(
      () => controller.promoteCandidate("lan-2", 12_100 + REMOTE_LAN_DWELL_MS - 1),
      "lan_dwell_incomplete",
    );

    const promoted = controller.promoteCandidate("lan-2", 12_100 + REMOTE_LAN_DWELL_MS);
    expect(promoted.generation).toBe(2);
    expect(promoted.kind).toBe("lan_direct");
    expectErrorCode(() => controller.assertWriteGeneration(1), "stale_generation");
    controller.assertWriteGeneration(2);

    expectErrorCode(() => controller.isRekeyRequired(12_000), "clock_rollback_detected");
    expect(controller.isRekeyRequired(14_100 + REMOTE_REKEY_AFTER_MS)).toBe(true);
    expectErrorCode(
      () => controller.assertWriteAllowed(2, 14_100 + REMOTE_REKEY_AFTER_MS),
      "rekey_required",
    );

    const rekeyed = controller.completeRekey(3, 14_100 + REMOTE_REKEY_AFTER_MS);
    expect(rekeyed.generation).toBe(3);
    expect(controller.isRekeyRequired(14_100 + REMOTE_REKEY_AFTER_MS)).toBe(false);
    controller.recordTraffic("tx", REMOTE_REKEY_AFTER_BYTES, 14_100 + REMOTE_REKEY_AFTER_MS);
    expect(controller.isRekeyRequired(14_100 + REMOTE_REKEY_AFTER_MS)).toBe(true);
  });
});

describe("ResumeTicketStore", () => {
  it("enforces single-use 60s expiry, Noise completion, 0-RTT write block, clock rollback, and bounded history", () => {
    const store = new ResumeTicketStore({ maxConsumedHistory: 2, initialHighWaterNowMs: 5_000 });
    expectErrorCode(
      () =>
        store.issue({
          ticketId: "t-rollback",
          hostId: "h1",
          hostKeyEpoch: 1,
          deviceId: "d1",
          deviceKeyEpoch: 1,
          permissionEpoch: 2,
          nowMs: 4_999,
        }),
      "clock_rollback_detected",
    );

    const issued = store.issue({
      ticketId: "t-1",
      hostId: "h1",
      hostKeyEpoch: 1,
      deviceId: "d1",
      deviceKeyEpoch: 1,
      permissionEpoch: 2,
      nowMs: 10_000,
    });
    expect(issued.expiresAtMs).toBe(10_000 + REMOTE_RESUME_TICKET_TTL_MS);

    expectErrorCode(
      () =>
        store.consume({
          ticketId: "t-1",
          hostId: "h1",
          hostKeyEpoch: 1,
          deviceId: "d1",
          deviceKeyEpoch: 1,
          permissionEpoch: 2,
          newNoiseHandshakeCompleted: true,
          carriesZeroRttWrite: true,
          nowMs: 10_100,
        }),
      "ticket_zero_rtt_forbidden",
    );
    expectErrorCode(
      () =>
        store.consume({
          ticketId: "t-1",
          hostId: "h1",
          hostKeyEpoch: 1,
          deviceId: "d1",
          deviceKeyEpoch: 1,
          permissionEpoch: 2,
          newNoiseHandshakeCompleted: false,
          carriesZeroRttWrite: false,
          nowMs: 10_100,
        }),
      "ticket_handshake_incomplete",
    );
    expectErrorCode(
      () =>
        store.consume({
          ticketId: "t-1",
          hostId: "h1",
          hostKeyEpoch: 1,
          deviceId: "d1",
          deviceKeyEpoch: 1,
          permissionEpoch: 3,
          newNoiseHandshakeCompleted: true,
          carriesZeroRttWrite: false,
          nowMs: 10_100,
        }),
      "ticket_permission_mismatch",
    );

    const consumed = store.consume({
      ticketId: "t-1",
      hostId: "h1",
      hostKeyEpoch: 1,
      deviceId: "d1",
      deviceKeyEpoch: 1,
      permissionEpoch: 2,
      newNoiseHandshakeCompleted: true,
      carriesZeroRttWrite: false,
      nowMs: 10_200,
    });
    expect(consumed.ticketId).toBe("t-1");
    expectErrorCode(
      () =>
        store.consume({
          ticketId: "t-1",
          hostId: "h1",
          hostKeyEpoch: 1,
          deviceId: "d1",
          deviceKeyEpoch: 1,
          permissionEpoch: 2,
          newNoiseHandshakeCompleted: true,
          carriesZeroRttWrite: false,
          nowMs: 10_300,
        }),
      "ticket_replayed",
    );

    store.issue({
      ticketId: "t-exp",
      hostId: "h1",
      hostKeyEpoch: 1,
      deviceId: "d1",
      deviceKeyEpoch: 1,
      permissionEpoch: 2,
      nowMs: 20_000,
    });
    expectErrorCode(
      () =>
        store.consume({
          ticketId: "t-exp",
          hostId: "h1",
          hostKeyEpoch: 1,
          deviceId: "d1",
          deviceKeyEpoch: 1,
          permissionEpoch: 2,
          newNoiseHandshakeCompleted: true,
          carriesZeroRttWrite: false,
          nowMs: 20_000 + REMOTE_RESUME_TICKET_TTL_MS,
        }),
      "ticket_expired",
    );

    let ts = 90_000;
    for (const id of ["t-2", "t-3"]) {
      store.issue({
        ticketId: id,
        hostId: "h1",
        hostKeyEpoch: 1,
        deviceId: "d1",
        deviceKeyEpoch: 1,
        permissionEpoch: 2,
        nowMs: ts,
      });
      ts += 100;
      store.consume({
        ticketId: id,
        hostId: "h1",
        hostKeyEpoch: 1,
        deviceId: "d1",
        deviceKeyEpoch: 1,
        permissionEpoch: 2,
        newNoiseHandshakeCompleted: true,
        carriesZeroRttWrite: false,
        nowMs: ts,
      });
      ts += 100;
    }
    expect(store.getConsumedHistoryCount()).toBe(2);
    expect(REMOTE_MAX_CONSUMED_TICKETS).toBe(1_024);
    expect(store.exportHighWaterNowMs()).toBe(90_300);
    store.restoreHighWaterNowMs(1_000);
    expect(store.exportHighWaterNowMs()).toBe(90_300);
    store.restoreHighWaterNowMs(95_000);
    expect(store.exportHighWaterNowMs()).toBe(95_000);
  });
});

describe("RemoteCursorStore and strict SSE Last-Event-ID parser", () => {
  it("accepts canonical ASCII-digit formats and rejects malformed or unsafe values", () => {
    expect(parseSseLastEventId("r:12,g:34")).toEqual({
      format: "ag_ui",
      runSeq: 12,
      globalSeq: 34,
    });
    expect(parseSseLastEventId("g:0")).toEqual({
      format: "global",
      runSeq: null,
      globalSeq: 0,
    });

    for (const bad of [
      "",
      "r:1,g:2\n",
      "g:1\r\n",
      "g:1\0",
      "r:+1,g:2",
      "g:+5",
      "r:-1,g:2",
      "g: 5",
      "g:5 ",
      "r:1, g:2",
      "g:9007199254740992",
      "r:9007199254740992,g:1",
      "g:١",
      "123",
      "g:1,r:2",
      "run:1,global:2",
    ]) {
      expectErrorCode(() => parseSseLastEventId(bad), "cursor_invalid");
    }
  });

  it("enforces permission epoch recheck, monotonicity, UI-applied gate, and clearAll", () => {
    const store = new RemoteCursorStore(1);
    expectErrorCode(
      () =>
        store.applyEvent({
          eventPermissionEpoch: 1,
          uiApplied: false,
          lastEventId: "r:1,g:2",
        }),
      "invalid_state_transition",
    );
    expectErrorCode(
      () =>
        store.applyEvent({
          eventPermissionEpoch: 2,
          uiApplied: true,
          lastEventId: "r:1,g:2",
        }),
      "cursor_permission_epoch_mismatch",
    );

    store.applyEvent({
      eventPermissionEpoch: 1,
      uiApplied: true,
      lastEventId: "r:5,g:10",
    });
    expect(store.formatAgUiLastEventId()).toBe("r:5,g:10");
    expect(store.formatComputerLastEventId()).toBe("g:10");

    expectErrorCode(
      () =>
        store.applyEvent({
          eventPermissionEpoch: 1,
          uiApplied: true,
          lastEventId: "r:4,g:11",
        }),
      "cursor_regression",
    );
    expectErrorCode(
      () =>
        store.applyEvent({
          eventPermissionEpoch: 1,
          uiApplied: true,
          lastEventId: "r:6,g:9",
        }),
      "cursor_regression",
    );
    expect(store.formatAgUiLastEventId()).toBe("r:5,g:10");

    store.setPermissionEpoch(2);
    expect(store.formatAgUiLastEventId()).toBeNull();
    expectErrorCode(
      () =>
        store.applyEvent({
          eventPermissionEpoch: 2,
          uiApplied: true,
          lastEventId: "r:6,g:11",
        }),
      "cursor_permission_recheck_required",
    );
    store.completePermissionRecheck(2);
    store.applyEvent({
      eventPermissionEpoch: 2,
      uiApplied: true,
      lastEventId: "r:6,g:11",
    });
    expect(store.formatAgUiLastEventId()).toBe("r:6,g:11");

    store.clearAll();
    expect(store.formatAgUiLastEventId()).toBeNull();
    expect(store.formatComputerLastEventId()).toBeNull();
  });
});

describe("retry policy and worker bridge contract", () => {
  it("allows auto-retry only for reads and send_message with non-empty clientMessageId", () => {
    expect(canAutoRetry({ operation: "read" })).toBe(true);
    expect(canAutoRetry({ operation: "send_message", clientMessageId: "msg-123" })).toBe(true);
    expect(canAutoRetry({ operation: "send_message", clientMessageId: "" })).toBe(false);
    expect(canAutoRetry({ operation: "send_message", clientMessageId: "   " })).toBe(false);
    expect(canAutoRetry({ operation: "send_message", clientMessageId: "msg\n1" })).toBe(false);
    expect(canAutoRetry({ operation: "send_message" })).toBe(false);
    for (const op of [
      "start_agent",
      "approve",
      "git_commit",
      "git_push",
      "abort",
      "update_settings",
      "enroll_device",
      "revoke_device",
      "unknown",
    ] as const) {
      expect(canAutoRetry({ operation: op, clientMessageId: "msg-123" })).toBe(false);
      expect(isZeroRttForbiddenOperation(op)).toBe(true);
    }
    expect(isZeroRttForbiddenOperation("read")).toBe(false);
  });

  it("routes requests over the dedicated worker bridge contract and returns typed errors", async () => {
    const adapter = new RemoteContinuityAdapter({
      enabled: true,
      permissionScope: "mobile:standard",
    });
    await pinDefaultHost(adapter, "host-1", 1);
    const bridge = createInProcessWorkerBridge(adapter);

    const badKind = await bridge.postRequest({
      requestId: "req-bad",
      workerKind: "service_worker" as "dedicated_worker",
      kind: "snapshot",
    } as RemoteWorkerBridgeRequest);
    expect(badKind.ok).toBe(false);
    if (!badKind.ok) {
      expect(badKind.code).toBe("unsupported_worker_kind");
    }

    const activated = await bridge.postRequest({
      requestId: "req-act",
      workerKind: "dedicated_worker",
      kind: "activate_route",
      routeId: "relay-1",
      routeKind: "relay",
      generation: 1,
      nowMs: 1_000,
      authenticated: true,
    });
    expect(activated.ok).toBe(true);

    const write = await bridge.postRequest({
      requestId: "req-write",
      workerKind: "dedicated_worker",
      kind: "write_frame",
      generation: 1,
      operation: "send_message",
      payloadBytes: 64,
      nowMs: 1_050,
      clientMessageId: "cid-1",
    });
    expect(write.ok).toBe(true);
    if (write.ok) {
      expect(write.payload).toEqual({ accepted: true, canRetry: true });
    }

    const staleWrite = await bridge.postRequest({
      requestId: "req-stale",
      workerKind: "dedicated_worker",
      kind: "write_frame",
      generation: 0,
      operation: "read",
      payloadBytes: 16,
      nowMs: 1_060,
    });
    expect(staleWrite.ok).toBe(false);
    if (!staleWrite.ok) {
      expect(staleWrite.code).toBe("stale_generation");
    }
  });
});

describe("ADR-0044 R2 review regressions", () => {
  it("rejects off-curve P-256 points synchronously at pinInitial and rotation", async () => {
    const store = new HostKeyPinStore();
    const valid = await generateHostKeyPair();
    const noise = makeNoiseKey(0x33);

    const offCurve = new Uint8Array(valid.rawPubkey);
    offCurve[64] = (offCurve[64] ?? 0) ^ 0x01;
    expectErrorCode(
      () =>
        store.pinInitial({
          hostId: "host-offcurve",
          hostKeyEpoch: 1,
          identityPubkey: offCurve,
          noisePubkey: noise,
        }),
      "invalid_key_format",
    );

    const infinity = new Uint8Array(REMOTE_P256_PUBKEY_LEN);
    infinity[0] = 0x04;
    expectErrorCode(
      () =>
        store.pinInitial({
          hostId: "host-inf",
          hostKeyEpoch: 1,
          identityPubkey: infinity,
          noisePubkey: noise,
        }),
      "invalid_key_format",
    );

    store.pinInitial({
      hostId: "host-rot",
      hostKeyEpoch: 1,
      identityPubkey: valid.rawPubkey,
      noisePubkey: noise,
    });
    await expectAsyncErrorCode(
      () =>
        store.applyRotation({
          protocolVersion: REMOTE_PROTOCOL_VERSION,
          hostId: "host-rot",
          prevHostKeyEpoch: 1,
          newHostKeyEpoch: 2,
          newHostIdentityPubkey: offCurve,
          newHostNoisePubkey: makeNoiseKey(0x44),
          issuedAtMs: 1000,
          oldKeySignature: new Uint8Array(64),
          newKeySignature: new Uint8Array(64),
        }),
      "invalid_key_format",
    );
  });

  it("validates hostId before lookup, wraps SubtleCrypto errors, snapshots cert, and guards async rotation TOCTOU", async () => {
    const host1 = await generateHostKeyPair();
    const host2 = await generateHostKeyPair();
    const host3 = await generateHostKeyPair();
    const noise1 = makeNoiseKey(0x11);
    const noise2 = makeNoiseKey(0x22);

    const badIdStore = new HostKeyPinStore();
    await expectAsyncErrorCode(
      () =>
        badIdStore.applyRotation({
          protocolVersion: REMOTE_PROTOCOL_VERSION,
          hostId: "bad host!\n",
          prevHostKeyEpoch: 1,
          newHostKeyEpoch: 2,
          newHostIdentityPubkey: host2.rawPubkey,
          newHostNoisePubkey: noise2,
          issuedAtMs: 1000,
          oldKeySignature: new Uint8Array(64),
          newKeySignature: new Uint8Array(64),
        }),
      "invalid_identifier",
    );

    const throwingSubtle = {
      generateKey: crypto.subtle.generateKey.bind(crypto.subtle),
      exportKey: crypto.subtle.exportKey.bind(crypto.subtle),
      sign: crypto.subtle.sign.bind(crypto.subtle),
      importKey: async () => {
        throw new Error("raw DOMException detail");
      },
      verify: crypto.subtle.verify.bind(crypto.subtle),
    } as unknown as SubtleCrypto;
    const errStore = new HostKeyPinStore(throwingSubtle);
    errStore.pinInitial({
      hostId: "host-err",
      hostKeyEpoch: 1,
      identityPubkey: host1.rawPubkey,
      noisePubkey: noise1,
    });
    const errCert = await makeSignedRotationCert({
      hostId: "host-err",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host2.pair,
      newRawPubkey: host2.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 1000,
    });
    await expectAsyncErrorCode(() => errStore.applyRotation(errCert), "host_key_rotation_invalid");

    let releaseVerify!: () => void;
    let verifyStarted!: () => void;
    const verifyGate = new Promise<void>((resolve) => {
      releaseVerify = resolve;
    });
    const verifyEntered = new Promise<void>((resolve) => {
      verifyStarted = resolve;
    });
    const gatedSubtle = {
      generateKey: crypto.subtle.generateKey.bind(crypto.subtle),
      exportKey: crypto.subtle.exportKey.bind(crypto.subtle),
      sign: crypto.subtle.sign.bind(crypto.subtle),
      importKey: crypto.subtle.importKey.bind(crypto.subtle),
      verify: async (
        algorithm: AlgorithmIdentifier | RsaPssParams | EcdsaParams,
        key: CryptoKey,
        signature: BufferSource,
        data: BufferSource,
      ) => {
        verifyStarted();
        await verifyGate;
        return crypto.subtle.verify(algorithm, key, signature, data);
      },
    } as unknown as SubtleCrypto;

    const adapter = new RemoteContinuityAdapter(
      { enabled: true },
      { subtle: gatedSubtle, hostId: "host-toctou", deviceId: "dev-1", deviceKeyEpoch: 1 },
    );
    adapter.pinHost({
      hostId: "host-toctou",
      hostKeyEpoch: 1,
      identityPubkey: host1.rawPubkey,
      noisePubkey: noise1,
    });
    const cert = await makeSignedRotationCert({
      hostId: "host-toctou",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host2.pair,
      newRawPubkey: host2.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 2000,
    });
    const mutableCert: HostKeyRotationCertificate = {
      ...cert,
      newHostIdentityPubkey: new Uint8Array(cert.newHostIdentityPubkey),
    };
    const pending = adapter.rotateHostKey(mutableCert);
    await verifyEntered;
    mutableCert.newHostIdentityPubkey.set(host3.rawPubkey);
    adapter.disable();
    releaseVerify();
    await expectAsyncErrorCode(() => pending, "adapter_disabled");
    adapter.enable();
    expect(adapter.hostKeyPinStore.get("host-toctou")?.hostKeyEpoch).toBe(1);

    const revAdapter = new RemoteContinuityAdapter(
      { enabled: true },
      { hostId: "host-rot-ticket", deviceId: "dev-1", deviceKeyEpoch: 1 },
    );
    revAdapter.pinHost({
      hostId: "host-rot-ticket",
      hostKeyEpoch: 1,
      identityPubkey: host1.rawPubkey,
      noisePubkey: noise1,
    });
    revAdapter.issueResumeTicket({
      ticketId: "t-before-rot",
      hostId: "host-rot-ticket",
      hostKeyEpoch: 1,
      deviceId: "dev-1",
      deviceKeyEpoch: 1,
      permissionEpoch: 0,
      nowMs: 1000,
    });
    expect(revAdapter.ticketStore.getActiveCount()).toBe(1);
    const rotCert = await makeSignedRotationCert({
      hostId: "host-rot-ticket",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host2.pair,
      newRawPubkey: host2.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 2000,
    });
    await revAdapter.rotateHostKey(rotCert);
    expect(revAdapter.ticketStore.getActiveCount()).toBe(0);
  });

  it("prevents repeated activateRoute bypass and requires pin and authentication", async () => {
    const adapter = new RemoteContinuityAdapter({ enabled: true });
    expectErrorCode(
      () => adapter.activateRoute("relay-1", "relay", 1, 1000, true),
      "host_key_mismatch",
    );
    await pinDefaultHost(adapter, "host-1", 1);
    expectErrorCode(
      () => adapter.activateRoute("relay-1", "relay", 1, 1000, false),
      "candidate_unauthenticated",
    );
    adapter.activateRoute("relay-1", "relay", 1, 1000, true);
    expectErrorCode(
      () => adapter.activateRoute("lan-2", "lan_direct", 2, 1100, true),
      "invalid_state_transition",
    );
    adapter.disconnect("transport_lost", 1200);
    expectErrorCode(
      () => adapter.activateRoute("lan-3", "lan_direct", 3, 1300, true),
      "invalid_state_transition",
    );
  });

  it("enforces mobile:readonly write denials, web enrollment ban, and disabled disconnect fail-closed", async () => {
    const roAdapter = new RemoteContinuityAdapter({ enabled: true });
    await pinDefaultHost(roAdapter, "host-1", 1);
    roAdapter.activateRoute("relay-1", "relay", 1, 1000, true);
    expect(roAdapter.writeFrame(1, "read", 16, 1010)).toEqual({ accepted: true, canRetry: true });
    for (const op of [
      "send_message",
      "approve",
      "enroll_device",
      "git_push",
      "start_agent",
      "git_commit",
      "abort",
      "update_settings",
      "revoke_device",
      "unknown",
    ] as const) {
      expectErrorCode(() => roAdapter.writeFrame(1, op, 16, 1020, "cid-1"), "permission_denied");
    }

    const stdAdapter = new RemoteContinuityAdapter({
      enabled: true,
      permissionScope: "mobile:standard",
    });
    await pinDefaultHost(stdAdapter, "host-1", 1);
    stdAdapter.activateRoute("relay-1", "relay", 1, 1000, true);
    expect(stdAdapter.writeFrame(1, "send_message", 32, 1010, "cid-2")).toEqual({
      accepted: true,
      canRetry: true,
    });
    expectErrorCode(
      () => stdAdapter.writeFrame(1, "enroll_device", 32, 1020),
      "permission_denied",
    );

    const attachAdapter = new RemoteContinuityAdapter({
      enabled: true,
      permissionScope: "desktop:attach",
    });
    await pinDefaultHost(attachAdapter, "host-1", 1);
    attachAdapter.activateRoute("relay-1", "relay", 1, 1000, true);
    expect(attachAdapter.writeFrame(1, "send_message", 32, 1010, "cid-3")).toEqual({
      accepted: true,
      canRetry: true,
    });
    expectErrorCode(
      () => attachAdapter.writeFrame(1, "enroll_device", 32, 1020),
      "permission_denied",
    );

    const disabledAdapter = new RemoteContinuityAdapter({ enabled: false });
    expectErrorCode(
      () => disabledAdapter.disconnect("user_abort", 500),
      "adapter_disabled",
    );
    expectErrorCode(
      () => disabledAdapter.disconnect("transport_lost", 500),
      "adapter_disabled",
    );
    expect(disabledAdapter.snapshot().lifetimes.userTask).toBe("idle");
    const revoked = disabledAdapter.disconnect("device_revoked", 500);
    expect(revoked.wipedState).toBe(true);
    expect(disabledAdapter.isRevoked()).toBe(true);
  });

  it("binds consumeResumeTicket to authoritative adapter state, shares one clock, exposes permission epoch bridge ops, and guards hostKeyPinStore", async () => {
    const adapter = new RemoteContinuityAdapter(
      { enabled: true },
      { hostId: "host-1", deviceId: "dev-1", deviceKeyEpoch: 1, initialPermissionEpoch: 1 },
    );
    await pinDefaultHost(adapter, "host-1", 1);
    adapter.activateRoute("relay-1", "relay", 1, 1000, true);
    const bridge = createInProcessWorkerBridge(adapter);

    adapter.disconnect("transport_lost", 2000);
    expect(adapter.snapshot().highWaterNowMs).toBe(2000);
    expectErrorCode(() => adapter.routeController.isRekeyRequired(1999), "clock_rollback_detected");
    expectErrorCode(
      () =>
        adapter.issueResumeTicket({
          ticketId: "t-old-clock",
          hostId: "host-1",
          hostKeyEpoch: 1,
          deviceId: "dev-1",
          deviceKeyEpoch: 1,
          permissionEpoch: 1,
          nowMs: 1999,
        }),
      "clock_rollback_detected",
    );

    adapter.issueResumeTicket({
      ticketId: "t-auth",
      hostId: "host-1",
      hostKeyEpoch: 1,
      deviceId: "dev-1",
      deviceKeyEpoch: 1,
      permissionEpoch: 1,
      nowMs: 2500,
    });
    const epochRes = await bridge.postRequest({
      requestId: "req-epoch",
      workerKind: "dedicated_worker",
      kind: "set_permission_epoch",
      permissionEpoch: 2,
    });
    expect(epochRes.ok).toBe(true);
    expect(adapter.ticketStore.getActiveCount()).toBe(0);
    expectErrorCode(
      () =>
        adapter.consumeResumeTicket({
          ticketId: "t-auth",
          hostId: "host-1",
          hostKeyEpoch: 1,
          deviceId: "dev-1",
          deviceKeyEpoch: 1,
          permissionEpoch: 1,
          newNoiseHandshakeCompleted: true,
          carriesZeroRttWrite: false,
          nowMs: 2600,
        }),
      "cursor_permission_recheck_required",
    );

    const recheckRes = await bridge.postRequest({
      requestId: "req-recheck",
      workerKind: "dedicated_worker",
      kind: "complete_permission_recheck",
      verifiedEpoch: 2,
    });
    expect(recheckRes.ok).toBe(true);

    adapter.issueResumeTicket({
      ticketId: "t-ok",
      hostId: "host-1",
      hostKeyEpoch: 1,
      deviceId: "dev-1",
      deviceKeyEpoch: 1,
      permissionEpoch: 2,
      nowMs: 2700,
    });
    adapter.bindDevice("dev-1", 2);
    expect(adapter.ticketStore.getActiveCount()).toBe(0);

    adapter.issueResumeTicket({
      ticketId: "t-ok-2",
      hostId: "host-1",
      hostKeyEpoch: 1,
      deviceId: "dev-1",
      deviceKeyEpoch: 2,
      permissionEpoch: 2,
      nowMs: 2800,
    });
    const consumed = adapter.consumeResumeTicket({
      ticketId: "t-ok-2",
      hostId: "host-1",
      hostKeyEpoch: 1,
      deviceId: "dev-1",
      deviceKeyEpoch: 2,
      permissionEpoch: 2,
      newNoiseHandshakeCompleted: true,
      carriesZeroRttWrite: false,
      nowMs: 2900,
    });
    expect(consumed.ticketId).toBe("t-ok-2");

    adapter.disconnect("device_revoked", 3000);
    expectErrorCode(() => adapter.hostKeyPinStore.get("host-1"), "device_revoked");
    const extraHost = await generateHostKeyPair();
    expectErrorCode(
      () =>
        adapter.hostKeyPinStore.pinInitial({
          hostId: "host-2",
          hostKeyEpoch: 1,
          identityPubkey: extraHost.rawPubkey,
          noisePubkey: makeNoiseKey(0x55),
        }),
      "device_revoked",
    );
  });

  it("enforces lanDwellMs minimum 2000ms and resets dwell per candidate", () => {
    expectErrorCode(
      () => new MakeBeforeBreakRouteController({ lanDwellMs: REMOTE_LAN_DWELL_MS - 1 }),
      "invalid_state_transition",
    );
    expectErrorCode(
      () => new RemoteContinuityAdapter({ enabled: true, lanDwellMs: 500 }),
      "invalid_state_transition",
    );

    const controller = new MakeBeforeBreakRouteController();
    controller.activateInitialRoute("relay-1", "relay", 1, 1000, true);
    controller.openCandidate({
      routeId: "lan-a",
      kind: "lan_direct",
      generation: 2,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      nowMs: 1000,
    });
    expect(controller.getLanStableSinceMs()).toBe(1000);
    controller.openCandidate({
      routeId: "lan-b",
      kind: "lan_direct",
      generation: 3,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      nowMs: 2500,
    });
    expect(controller.getLanStableSinceMs()).toBe(2500);
    expectErrorCode(
      () => controller.promoteCandidate("lan-b", 2500 + REMOTE_LAN_DWELL_MS - 1),
      "lan_dwell_incomplete",
    );
    controller.openCandidate({
      routeId: "p2p-c",
      kind: "p2p",
      generation: 4,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      nowMs: 4500,
    });
    expect(controller.getLanStableSinceMs()).toBeNull();
  });

  it("preserves rekey window across candidate promotion unless resetsRekeyWindow is true", () => {
    const controller = new MakeBeforeBreakRouteController({ rekeyAfterBytes: 100, rekeyAfterMs: 5000 });
    controller.activateInitialRoute("relay-1", "relay", 1, 1000, true);
    controller.recordTraffic("tx", 60, 1100);
    controller.openCandidate({
      routeId: "p2p-2",
      kind: "p2p",
      generation: 2,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      nowMs: 1200,
    });
    const promoted = controller.promoteCandidate("p2p-2", 1300);
    expect(promoted.lastRekeyAtMs).toBe(1000);
    expect(promoted.bytesSent).toBe(60);
    expect(promoted.messagesSent).toBe(1);

    controller.recordTraffic("tx", 40, 1400);
    controller.openCandidate({
      routeId: "p2p-3",
      kind: "p2p",
      generation: 3,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      nowMs: 1500,
    });
    expectErrorCode(() => controller.promoteCandidate("p2p-3", 1600), "rekey_required");

    controller.openCandidate({
      routeId: "p2p-4",
      kind: "p2p",
      generation: 4,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      resetsRekeyWindow: true,
      nowMs: 1700,
    });
    const resetPromoted = controller.promoteCandidate("p2p-4", 1800);
    expect(resetPromoted.lastRekeyAtMs).toBe(1800);
    expect(resetPromoted.bytesSent).toBe(0);
    expect(resetPromoted.messagesSent).toBe(0);
  });

  it("enforces safe-integer sums and prospective 1 GiB / 2^20 limits before accepting writes", async () => {
    const controller = new MakeBeforeBreakRouteController();
    controller.activateInitialRoute("relay-1", "relay", 1, 1000, true);
    controller.recordTraffic("tx", 10, 1010);
    expectErrorCode(
      () => controller.recordTraffic("tx", Number.MAX_SAFE_INTEGER, 1020),
      "rekey_required",
    );
    expect(controller.getActiveRoute()?.bytesSent).toBe(10);

    const byteAdapter = new RemoteContinuityAdapter({ enabled: true });
    await pinDefaultHost(byteAdapter, "host-1", 1);
    byteAdapter.activateRoute("relay-1", "relay", 1, 1000, true);
    byteAdapter.routeController.recordTraffic("tx", REMOTE_REKEY_AFTER_BYTES - 10, 1010);
    expectErrorCode(() => byteAdapter.writeFrame(1, "read", 11, 1020), "rekey_required");
    expect(byteAdapter.routeController.getActiveRoute()?.bytesSent).toBe(
      REMOTE_REKEY_AFTER_BYTES - 10,
    );

    const msgAdapter = new RemoteContinuityAdapter({ enabled: true, rekeyAfterMessages: 2 });
    await pinDefaultHost(msgAdapter, "host-1", 1);
    msgAdapter.activateRoute("relay-1", "relay", 1, 1000, true);
    expect(msgAdapter.writeFrame(1, "read", 1, 1010).accepted).toBe(true);
    expect(msgAdapter.writeFrame(1, "read", 1, 1020).accepted).toBe(true);
    expectErrorCode(() => msgAdapter.writeFrame(1, "read", 1, 1030), "rekey_required");
  });

  it("enforces strict runtime boolean validation and preserves requiresPermissionRecheck on clearAll", () => {
    expectErrorCode(
      () =>
        new RemoteContinuityAdapter({
          enabled: "true" as unknown as boolean,
        }),
      "invalid_state_transition",
    );
    expectErrorCode(
      () =>
        new RemoteContinuityAdapter({
          enabled: true,
          canApproveEnrollments: "false" as unknown as boolean,
        }),
      "web_scope_floor_violation",
    );
    expectErrorCode(
      () =>
        validateWorkerBridgeRequest({
          requestId: "r-bool",
          workerKind: "dedicated_worker",
          kind: "consume_resume_ticket",
          ticket: {
            ticketId: "t1",
            hostId: "h1",
            hostKeyEpoch: 1,
            deviceId: "d1",
            deviceKeyEpoch: 1,
            permissionEpoch: 0,
            newNoiseHandshakeCompleted: "true",
            carriesZeroRttWrite: "false",
            nowMs: 1000,
          },
        }),
      "ticket_zero_rtt_forbidden",
    );
    const controller = new MakeBeforeBreakRouteController();
    controller.activateInitialRoute("relay-1", "relay", 1, 1000, true);
    expectErrorCode(
      () =>
        controller.openCandidate({
          routeId: "p2p-2",
          kind: "p2p",
          generation: 2,
          verifiedHostKeyMatchesPin: "true" as unknown as boolean,
          candidateAuthenticated: true,
          nowMs: 1100,
        }),
      "host_key_mismatch",
    );
    expectErrorCode(
      () =>
        controller.openCandidate({
          routeId: "p2p-2",
          kind: "p2p",
          generation: 2,
          verifiedHostKeyMatchesPin: true,
          candidateAuthenticated: true,
          resetsRekeyWindow: "false" as unknown as boolean,
          nowMs: 1100,
        }),
      "invalid_state_transition",
    );

    const cursorStore = new RemoteCursorStore(1);
    cursorStore.setPermissionEpoch(2);
    expect(cursorStore.snapshot().requiresPermissionRecheck).toBe(true);
    cursorStore.clearAll();
    expect(cursorStore.snapshot().requiresPermissionRecheck).toBe(true);
    expectErrorCode(
      () =>
        cursorStore.applyEvent({
          eventPermissionEpoch: 2,
          uiApplied: true,
          lastEventId: "g:1",
        }),
      "cursor_permission_recheck_required",
    );
  });

  it("caps activeTickets after pruning and checks raw clientMessageId length", () => {
    expect(REMOTE_MAX_ACTIVE_TICKETS).toBe(256);
    const store = new ResumeTicketStore({ maxActiveTickets: 2 });
    store.issue({
      ticketId: "a1",
      hostId: "h1",
      hostKeyEpoch: 1,
      deviceId: "d1",
      deviceKeyEpoch: 1,
      permissionEpoch: 0,
      nowMs: 1000,
    });
    store.issue({
      ticketId: "a2",
      hostId: "h1",
      hostKeyEpoch: 1,
      deviceId: "d1",
      deviceKeyEpoch: 1,
      permissionEpoch: 0,
      nowMs: 1001,
    });
    expectErrorCode(
      () =>
        store.issue({
          ticketId: "a3",
          hostId: "h1",
          hostKeyEpoch: 1,
          deviceId: "d1",
          deviceKeyEpoch: 1,
          permissionEpoch: 0,
          nowMs: 1002,
        }),
      "ticket_invalid",
    );
    store.issue({
      ticketId: "a4",
      hostId: "h1",
      hostKeyEpoch: 1,
      deviceId: "d1",
      deviceKeyEpoch: 1,
      permissionEpoch: 0,
      nowMs: 1000 + REMOTE_RESUME_TICKET_TTL_MS,
    });
    expect(store.getActiveCount()).toBe(2);

    const paddedId = ` ${"x".repeat(256)}`;
    expect(paddedId.trim().length).toBe(256);
    expect(paddedId.length).toBe(257);
    expect(canAutoRetry({ operation: "send_message", clientMessageId: paddedId })).toBe(false);
  });
});

describe("ADR-0044 R3 review regressions", () => {
  it("enforces pinned host and live hostKeyEpoch across route and ticket operations", async () => {
    const unpinned = new RemoteContinuityAdapter({ enabled: true });
    expectErrorCode(
      () =>
        unpinned.openCandidate({
          routeId: "cand-1",
          kind: "p2p",
          generation: 1,
          verifiedHostKeyMatchesPin: true,
          candidateAuthenticated: true,
          nowMs: 1000,
        }),
      "host_key_mismatch",
    );
    expectErrorCode(() => unpinned.promoteCandidate("cand-1", 1100), "host_key_mismatch");
    expectErrorCode(
      () =>
        unpinned.issueResumeTicket({
          ticketId: "t-unpinned",
          hostId: "host-1",
          hostKeyEpoch: 1,
          deviceId: "dev-1",
          deviceKeyEpoch: 1,
          permissionEpoch: 0,
          nowMs: 1200,
        }),
      "host_key_mismatch",
    );

    const boundOnly = new RemoteContinuityAdapter(
      { enabled: true },
      { hostId: "host-bound", deviceId: "dev-1", deviceKeyEpoch: 1 },
    );
    expectErrorCode(
      () => boundOnly.activateRoute("relay-1", "relay", 1, 1000, true),
      "host_key_mismatch",
    );
    expectErrorCode(
      () =>
        boundOnly.openCandidate({
          routeId: "cand-bound",
          kind: "p2p",
          generation: 1,
          verifiedHostKeyMatchesPin: true,
          candidateAuthenticated: true,
          nowMs: 1000,
        }),
      "host_key_mismatch",
    );
    expectErrorCode(() => boundOnly.promoteCandidate("cand-bound", 1100), "host_key_mismatch");
    expectErrorCode(
      () =>
        boundOnly.issueResumeTicket({
          ticketId: "t-bound",
          hostId: "host-bound",
          hostKeyEpoch: 1,
          deviceId: "dev-1",
          deviceKeyEpoch: 1,
          permissionEpoch: 0,
          nowMs: 1200,
        }),
      "host_key_mismatch",
    );

    const host1 = await generateHostKeyPair();
    const host2 = await generateHostKeyPair();
    const noise1 = makeNoiseKey(0x11);
    const noise2 = makeNoiseKey(0x22);
    const adapter = new RemoteContinuityAdapter(
      { enabled: true },
      { hostId: "host-rot", deviceId: "dev-1", deviceKeyEpoch: 1 },
    );
    adapter.pinHost({
      hostId: "host-rot",
      hostKeyEpoch: 1,
      identityPubkey: host1.rawPubkey,
      noisePubkey: noise1,
    });
    adapter.activateRoute("relay-1", "relay", 1, 1000, true);
    adapter.openCandidate({
      routeId: "cand-pre-rot",
      kind: "p2p",
      generation: 2,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      nowMs: 1100,
    });
    const rotCert = await makeSignedRotationCert({
      hostId: "host-rot",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host2.pair,
      newRawPubkey: host2.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 1200,
    });
    await adapter.rotateHostKey(rotCert);
    expect(adapter.routeController.getActiveRoute()).toBeNull();
    expect(adapter.routeController.getCandidateRoute()).toBeNull();
    expect(adapter.snapshot().lifetimes.physicalSocket).toBe("disconnected");
    expect(adapter.snapshot().lifetimes.logicalSession).toBe("suspended");
    expectErrorCode(() => adapter.promoteCandidate("cand-pre-rot", 1300), "host_key_mismatch");

    adapter.openCandidate({
      routeId: "cand-post-rot",
      kind: "p2p",
      generation: 3,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      resetsRekeyWindow: true,
      nowMs: 1400,
    });
    const promoted = adapter.promoteCandidate("cand-post-rot", 1500);
    expect(promoted.routeId).toBe("cand-post-rot");
    expect(promoted.generation).toBe(3);
  });

  it("preserves rekey window and counters across transport_lost when resetsRekeyWindow is false", async () => {
    const adapter = new RemoteContinuityAdapter({
      enabled: true,
      rekeyAfterBytes: 100,
      rekeyAfterMs: 5000,
      rekeyAfterMessages: 5,
    });
    await pinDefaultHost(adapter, "host-1", 1);
    adapter.activateRoute("relay-1", "relay", 1, 1000, true);
    adapter.routeController.recordTraffic("tx", 60, 1100);
    adapter.disconnect("transport_lost", 1200);

    adapter.openCandidate({
      routeId: "p2p-2",
      kind: "p2p",
      generation: 2,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      resetsRekeyWindow: false,
      nowMs: 1300,
    });
    const resumed = adapter.promoteCandidate("p2p-2", 1400);
    expect(resumed.lastRekeyAtMs).toBe(1000);
    expect(resumed.bytesSent).toBe(60);
    expect(resumed.messagesSent).toBe(1);

    adapter.routeController.recordTraffic("tx", 40, 1500);
    adapter.disconnect("transport_lost", 1600);
    adapter.openCandidate({
      routeId: "p2p-3",
      kind: "p2p",
      generation: 3,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      resetsRekeyWindow: false,
      nowMs: 1700,
    });
    expectErrorCode(() => adapter.promoteCandidate("p2p-3", 1800), "rekey_required");

    adapter.openCandidate({
      routeId: "p2p-4",
      kind: "p2p",
      generation: 4,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      resetsRekeyWindow: true,
      nowMs: 1900,
    });
    const rekeyed = adapter.promoteCandidate("p2p-4", 2000);
    expect(rekeyed.lastRekeyAtMs).toBe(2000);
    expect(rekeyed.bytesSent).toBe(0);
    expect(rekeyed.messagesSent).toBe(0);

    adapter.disconnect("transport_lost", 2100);
    adapter.openCandidate({
      routeId: "p2p-5",
      kind: "p2p",
      generation: 5,
      verifiedHostKeyMatchesPin: true,
      candidateAuthenticated: true,
      resetsRekeyWindow: false,
      nowMs: 7000,
    });
    expectErrorCode(() => adapter.promoteCandidate("p2p-5", 7000), "rekey_required");
  });

  it("rejects non-boolean truthy isEnabled return values fail-closed", async () => {
    const host1 = await generateHostKeyPair();
    const host2 = await generateHostKeyPair();
    const noise1 = makeNoiseKey(0x11);
    const noise2 = makeNoiseKey(0x22);
    const store = new HostKeyPinStore(undefined, {
      isEnabled: () => "false" as unknown as boolean,
    });
    store.pinInitial({
      hostId: "host-bool",
      hostKeyEpoch: 1,
      identityPubkey: host1.rawPubkey,
      noisePubkey: noise1,
    });
    const cert = await makeSignedRotationCert({
      hostId: "host-bool",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host2.pair,
      newRawPubkey: host2.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 2000,
    });
    await expectAsyncErrorCode(() => store.applyRotation(cert), "adapter_disabled");
    expect(store.get("host-bool")?.hostKeyEpoch).toBe(1);
  });

  it("commits original snapshotted hostId and key when rotation cert is mutated during async verification", async () => {
    const host1 = await generateHostKeyPair();
    const host2 = await generateHostKeyPair();
    const host3 = await generateHostKeyPair();
    const noise1 = makeNoiseKey(0x11);
    const noise2 = makeNoiseKey(0x22);

    let releaseVerify!: () => void;
    let verifyStarted!: () => void;
    const verifyGate = new Promise<void>((resolve) => {
      releaseVerify = resolve;
    });
    const verifyEntered = new Promise<void>((resolve) => {
      verifyStarted = resolve;
    });
    const gatedSubtle = {
      generateKey: crypto.subtle.generateKey.bind(crypto.subtle),
      exportKey: crypto.subtle.exportKey.bind(crypto.subtle),
      sign: crypto.subtle.sign.bind(crypto.subtle),
      importKey: crypto.subtle.importKey.bind(crypto.subtle),
      verify: async (
        algorithm: AlgorithmIdentifier | RsaPssParams | EcdsaParams,
        key: CryptoKey,
        signature: BufferSource,
        data: BufferSource,
      ) => {
        verifyStarted();
        await verifyGate;
        return crypto.subtle.verify(algorithm, key, signature, data);
      },
    } as unknown as SubtleCrypto;

    const store = new HostKeyPinStore(gatedSubtle);
    store.pinInitial({
      hostId: "host-snap",
      hostKeyEpoch: 1,
      identityPubkey: host1.rawPubkey,
      noisePubkey: noise1,
    });
    const cert = await makeSignedRotationCert({
      hostId: "host-snap",
      prevHostKeyEpoch: 1,
      newHostKeyEpoch: 2,
      oldPair: host1.pair,
      oldRawPubkey: host1.rawPubkey,
      newPair: host2.pair,
      newRawPubkey: host2.rawPubkey,
      newNoisePubkey: noise2,
      issuedAtMs: 2000,
    });
    const mutableCert: HostKeyRotationCertificate = {
      ...cert,
      newHostIdentityPubkey: new Uint8Array(cert.newHostIdentityPubkey),
    };

    const pending = store.applyRotation(mutableCert);
    await verifyEntered;
    mutableCert.hostId = "host-mutated";
    mutableCert.newHostIdentityPubkey.set(host3.rawPubkey);
    releaseVerify();

    const committed = await pending;
    expect(committed.hostId).toBe("host-snap");
    expect(committed.hostKeyEpoch).toBe(2);
    expect(committed.identityPubkey).toEqual(host2.rawPubkey);
    expect(committed.noisePubkey).toEqual(noise2);
    expect(store.get("host-mutated")).toBeUndefined();
    store.verifyHostKey("host-snap", 2, host2.rawPubkey, noise2);
  });
});
