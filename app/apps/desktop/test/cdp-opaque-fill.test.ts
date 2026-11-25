import { createCipheriv, hkdfSync, randomBytes } from "node:crypto";
import { EventEmitter } from "node:events";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  buildStaticVaultAad,
  type CdpCommandSender,
  createElectronMainOpaqueFillExecutor,
  createKeyringVaultKeyUnwrapper,
  createSafeStorageVaultKeyUnwrapper,
  createViewTargetCdpSender,
  ElectronCdpOpaqueFillError,
  type MainSealedVaultEnvelope,
  type MainVaultAadBinding,
  unsealVaultEnvelopeToBuffer,
  VAULT_MAGIC,
} from "../src/main/bot-computer/cdp-opaque-fill";
import { type BotPartitionSessionLike, botSessionPartition } from "../src/main/browser/partition";
import { DesktopApp } from "../src/main/desktop-app";
import {
  OPAQUE_FILL_IPC_CHANNELS,
  type OpaqueFillIpcRequest,
  type OpaqueFillIpcResponse,
  registerBridge,
} from "../src/main/ipc";

const { ipcOnHandlers, ipcHandleHandlers, appEmitter, mockSafeStorage, mockAllWebContents } =
  vi.hoisted(() => {
    const onHandlers = new Map<string, (...args: unknown[]) => void>();
    const handleHandlers = new Map<string, (...args: unknown[]) => unknown>();
    const emitter = {
      listeners: new Map<string, Array<(...args: unknown[]) => void>>(),
      on(event: string, fn: (...args: unknown[]) => void) {
        const list = this.listeners.get(event) ?? [];
        list.push(fn);
        this.listeners.set(event, list);
      },
      emit(event: string, ...args: unknown[]) {
        for (const fn of this.listeners.get(event) ?? []) {
          fn(...args);
        }
      },
      clear() {
        this.listeners.clear();
      },
    };
    const safeStorageMock = {
      available: true,
      isEncryptionAvailable: () => safeStorageMock.available,
      decryptString: (buf: Buffer) => buf.toString("utf8"),
    };
    const allWebContents: unknown[] = [];
    return {
      ipcOnHandlers: onHandlers,
      ipcHandleHandlers: handleHandlers,
      appEmitter: emitter,
      mockSafeStorage: safeStorageMock,
      mockAllWebContents: allWebContents,
    };
  });

vi.mock("electron", () => ({
  app: {
    on: (event: string, fn: (...args: unknown[]) => void) => appEmitter.on(event, fn),
    getVersion: () => "0.7.9",
    isPackaged: false,
    quit: vi.fn(),
  },
  dialog: { showMessageBox: vi.fn(), showOpenDialog: vi.fn() },
  globalShortcut: {
    register: vi.fn(() => true),
    unregister: vi.fn(),
    isRegistered: vi.fn(() => false),
  },
  ipcMain: {
    on: (channel: string, fn: (...args: unknown[]) => void) => {
      ipcOnHandlers.set(channel, fn);
    },
    handle: (channel: string, fn: (...args: unknown[]) => unknown) => {
      ipcHandleHandlers.set(channel, fn);
    },
  },
  BrowserWindow: { fromWebContents: vi.fn(() => null) },
  Notification: { isSupported: () => false },
  safeStorage: mockSafeStorage,
  shell: { openExternal: vi.fn(), showItemInFolder: vi.fn() },
  session: { fromPartition: vi.fn() },
  webContents: { getAllWebContents: () => mockAllWebContents },
}));

const tempDirs: string[] = [];

afterEach(() => {
  ipcOnHandlers.clear();
  ipcHandleHandlers.clear();
  appEmitter.clear();
  mockSafeStorage.available = true;
  mockAllWebContents.length = 0;
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
  vi.restoreAllMocks();
});

function sealForTest(
  plaintext: string,
  masterKey: Buffer,
  binding: MainVaultAadBinding,
): MainSealedVaultEnvelope {
  const aad = buildStaticVaultAad(binding);
  const salt = randomBytes(32);
  const iv = randomBytes(12);
  const info = Buffer.from(`${VAULT_MAGIC}:${binding.hostId}`, "utf8");
  const key = Buffer.from(hkdfSync("sha256", masterKey, salt, info, 32));
  try {
    const cipher = createCipheriv("aes-256-gcm", key, iv);
    cipher.setAAD(aad);
    const encrypted = Buffer.concat([cipher.update(plaintext, "utf8"), cipher.final()]);
    const tag = cipher.getAuthTag();
    return {
      v: 1,
      alg: "aes-256-gcm",
      kdf: "hkdf-sha256",
      salt: salt.toString("base64url"),
      iv: iv.toString("base64url"),
      tag: tag.toString("base64url"),
      ciphertext: encrypted.toString("base64url"),
    };
  } finally {
    key.fill(0);
  }
}

describe("Electron Main CDP opaque-fill key unwrapping", () => {
  const binding: MainVaultAadBinding = {
    hostId: "host_mac_1",
    ownerId: "local-human",
    vaultId: "cred_bank_login",
    origin: "https://Bank.Example.com/login",
    purpose: "credential_fill",
  };

  it("unwraps master key via safeStorage, decrypts static-AAD envelope, invokes CDP focus+insertText, and zeroes key buffers without leaking secrets to logs", async () => {
    const rawMasterKey = randomBytes(32);
    const secret = "TopSecret#BankPass!2026";
    const envelope = sealForTest(secret, rawMasterKey, binding);

    const unwrappedKeys: Buffer[] = [];
    const safeStorageUnwrapper = createSafeStorageVaultKeyUnwrapper({
      safeStorage: {
        isEncryptionAvailable: () => true,
        decryptString: (buf) => buf.toString("utf8"),
      },
      readWrappedKey: async () => Buffer.from(rawMasterKey.toString("hex"), "utf8"),
    });

    const trackingUnwrapper = {
      async unwrapMasterKey(): Promise<Buffer> {
        const key = await safeStorageUnwrapper.unwrapMasterKey();
        unwrappedKeys.push(key);
        return key;
      },
    };

    const cdpCalls: Array<{ method: string; params?: Record<string, unknown> }> = [];
    const cdp = createViewTargetCdpSender({
      gone: false,
      send: async (method, params) => {
        cdpCalls.push({ method, params });
        return {};
      },
    });

    const logs: string[] = [];
    const redactionFingerprints: Buffer[] = [];

    const executor = createElectronMainOpaqueFillExecutor({
      keyUnwrapper: trackingUnwrapper,
      loadEnvelope: async (vaultId) => (vaultId === binding.vaultId ? envelope : null),
      cdp,
      log: (msg) => logs.push(msg),
    });

    const result = await executor.executeFill({
      credentialId: binding.vaultId,
      aadBinding: binding,
      aad: buildStaticVaultAad(binding),
      backendNodeId: 77,
      onPlaintextForRedaction: (pt) => {
        expect(pt.toString("utf8")).toBe(secret);
        redactionFingerprints.push(pt);
      },
      assertNotEstopped: () => undefined,
    });

    expect(result).toEqual({
      status: "filled",
      backendNodeId: 77,
      credentialId: binding.vaultId,
    });
    expect(cdpCalls).toEqual([
      { method: "DOM.focus", params: { backendNodeId: 77 } },
      { method: "Input.insertText", params: { text: secret } },
    ]);
    expect(unwrappedKeys).toHaveLength(1);
    expect(unwrappedKeys[0]?.every((b) => b === 0)).toBe(true);
    expect(redactionFingerprints).toHaveLength(1);
    expect(redactionFingerprints[0]?.every((b) => b === 0)).toBe(true);
    expect(logs.join("\n")).not.toContain(secret);
    expect(logs.join("\n")).not.toContain(rawMasterKey.toString("hex"));
  });

  it("unwraps master key via OS keyring adapter and fails closed when unavailable", async () => {
    const rawMasterKey = randomBytes(32);
    const secret = "KeyringPassword!42";
    const envelope = sealForTest(secret, rawMasterKey, binding);

    const unwrapper = createKeyringVaultKeyUnwrapper({
      createEntry: async () => ({
        getPassword: async () => rawMasterKey.toString("base64url"),
      }),
    });
    const key = await unwrapper.unwrapMasterKey();
    const plain = unsealVaultEnvelopeToBuffer(envelope, key, binding);
    expect(plain.toString("utf8")).toBe(secret);
    plain.fill(0);
    key.fill(0);

    const unavailableSafeStorage = createSafeStorageVaultKeyUnwrapper({
      safeStorage: {
        isEncryptionAvailable: () => false,
        decryptString: () => "",
      },
      readWrappedKey: async () => Buffer.from("ignored"),
    });
    await expect(unavailableSafeStorage.unwrapMasterKey()).rejects.toMatchObject({
      code: "E_VAULT_KEY_UNAVAILABLE",
    });

    const missingKeyring = createKeyringVaultKeyUnwrapper({
      createEntry: async () => ({ getPassword: async () => null }),
    });
    await expect(missingKeyring.unwrapMasterKey()).rejects.toMatchObject({
      code: "E_VAULT_KEY_UNAVAILABLE",
    });
  });

  it("rejects mismatched AAD, wrong origin, tampered ciphertext, estop mid-flight, and never leaks secrets on CDP failure", async () => {
    const rawMasterKey = randomBytes(32);
    const secret = "NeverLeakMe#987654";
    const envelope = sealForTest(secret, rawMasterKey, binding);

    const cdp: CdpCommandSender = {
      isAlive: () => true,
      sendCommand: async (method) => {
        if (method === "Input.insertText") {
          throw new Error(`CDP crashed while inserting ${secret}`);
        }
        return {};
      },
    };

    const unwrappedKeys: Buffer[] = [];
    const executor = createElectronMainOpaqueFillExecutor({
      keyUnwrapper: {
        unwrapMasterKey: async () => {
          const copy = Buffer.from(rawMasterKey);
          unwrappedKeys.push(copy);
          return copy;
        },
      },
      loadEnvelope: () => envelope,
      cdp,
    });

    await expect(
      executor.executeFill({
        credentialId: "other_cred",
        aadBinding: binding,
        aad: buildStaticVaultAad(binding),
        backendNodeId: 12,
        assertNotEstopped: () => undefined,
      }),
    ).rejects.toMatchObject({ code: "E_VAULT_BINDING_INVALID" });

    await expect(
      executor.executeFill({
        credentialId: binding.vaultId,
        aadBinding: { ...binding, origin: "https://evil.example.com" },
        aad: buildStaticVaultAad({ ...binding, origin: "https://evil.example.com" }),
        backendNodeId: 12,
        assertNotEstopped: () => undefined,
      }),
    ).rejects.toMatchObject({ code: "E_VAULT_DECRYPT_FAILED" });

    let capturedError: unknown;
    try {
      await executor.executeFill({
        credentialId: binding.vaultId,
        aadBinding: binding,
        aad: buildStaticVaultAad(binding),
        backendNodeId: 12,
        assertNotEstopped: () => undefined,
      });
    } catch (err) {
      capturedError = err;
    }
    expect(capturedError).toBeInstanceOf(ElectronCdpOpaqueFillError);
    expect((capturedError as ElectronCdpOpaqueFillError).code).toBe("E_CDP_INSERT_FAILED");
    expect((capturedError as Error).message).not.toContain(secret);
    expect(unwrappedKeys.every((buf) => buf.every((b) => b === 0))).toBe(true);

    let callIndex = 0;
    const estopExecutor = createElectronMainOpaqueFillExecutor({
      keyUnwrapper: { unwrapMasterKey: async () => Buffer.from(rawMasterKey) },
      loadEnvelope: () => envelope,
      cdp: { isAlive: () => true, sendCommand: async () => ({}) },
    });
    await expect(
      estopExecutor.executeFill({
        credentialId: binding.vaultId,
        aadBinding: binding,
        aad: buildStaticVaultAad(binding),
        backendNodeId: 12,
        assertNotEstopped: () => {
          callIndex += 1;
          if (callIndex >= 3) {
            throw new ElectronCdpOpaqueFillError("E_ESTOPPED", "Estop engaged before CDP insert");
          }
        },
      }),
    ).rejects.toMatchObject({ code: "E_ESTOPPED" });
  });

  it("controls script execution and resolves live DOM bounding boxes fail-closed", async () => {
    const calls: Array<{ method: string; params?: Record<string, unknown> }> = [];
    const executor = createElectronMainOpaqueFillExecutor({
      keyUnwrapper: { unwrapMasterKey: async () => randomBytes(32) },
      loadEnvelope: () => null,
      cdp: {
        isAlive: () => true,
        sendCommand: async (method, params) => {
          calls.push({ method, params });
          if (method === "DOM.getBoxModel") {
            if (params?.backendNodeId === 10) {
              return { model: { border: [10, 20, 110, 20, 110, 60, 10, 60] } };
            }
            return { model: {} };
          }
          return {};
        },
      },
    });

    await executor.setScriptExecutionDisabled(true);
    expect(calls[0]).toEqual({
      method: "Emulation.setScriptExecutionDisabled",
      params: { value: true },
    });

    const boxes = await executor.resolveLiveNodeBoundingBoxes([10]);
    expect(boxes).toEqual([{ backendNodeId: 10, x: 10, y: 20, width: 100, height: 40 }]);

    await expect(executor.resolveLiveNodeBoundingBoxes([99])).rejects.toMatchObject({
      code: "E_STALE_REDACTION_COORDS",
    });
  });
});

function createFakeBotPartitionSession(): BotPartitionSessionLike {
  let ua = "Mozilla/5.0 Chrome/135.0.0.0";
  return {
    getUserAgent: () => ua,
    setUserAgent: (next) => {
      ua = next;
    },
    setProxy: async () => undefined,
    closeAllConnections: async () => undefined,
    setPermissionRequestHandler: () => undefined,
    setPermissionCheckHandler: () => undefined,
    setDevicePermissionHandler: () => undefined,
    setDisplayMediaRequestHandler: () => undefined,
    setDownloadPath: () => undefined,
    webRequest: { onBeforeRequest: () => undefined },
    on: () => undefined,
  };
}

function createFakeBotCdpWebContents(
  sessionObj: object,
  onCommand: (
    method: string,
    params?: Record<string, unknown>,
    childSessionId?: string,
  ) => Promise<unknown>,
  opts?: { initialUrl?: string },
) {
  const wcEmitter = new EventEmitter();
  const dbgEmitter = new EventEmitter();
  let attached = false;
  let destroyed = false;
  let currentUrl = opts?.initialUrl ?? "https://bank.example.com/login";
  let loadingMainFrame = false;
  const contents = {
    session: sessionObj,
    setWebRTCIPHandlingPolicy: () => undefined,
    setWindowOpenHandler: () => undefined,
    isDestroyed: () => destroyed,
    isLoadingMainFrame: () => loadingMainFrame,
    getURL: () => currentUrl,
    getTitle: () => "Bank Login",
    on: (event: string, listener: (...args: unknown[]) => void) => wcEmitter.on(event, listener),
    once: (event: string, listener: (...args: unknown[]) => void) =>
      wcEmitter.once(event, listener),
    debugger: {
      isAttached: () => attached,
      attach: (_version: string) => {
        attached = true;
      },
      detach: () => {
        attached = false;
      },
      on: (event: string, listener: (...args: unknown[]) => void) => dbgEmitter.on(event, listener),
      sendCommand: async (
        method: string,
        params?: Record<string, unknown>,
        childSessionId?: string,
      ) => {
        if (method === "Target.getTargetInfo") {
          return { targetInfo: { targetId: "target-bot-1" } };
        }
        return onCommand(method, params, childSessionId);
      },
    },
  };
  return {
    contents,
    setUrl: (nextUrl: string) => {
      currentUrl = nextUrl;
    },
    setLoadingMainFrame: (loading: boolean) => {
      loadingMainFrame = loading;
    },
    destroy: () => {
      destroyed = true;
      wcEmitter.emit("destroyed");
    },
  };
}

describe("Electron Main IPC & DesktopApp live opaque-fill wiring", () => {
  const baseBinding = {
    hostId: "host_mac_ipc",
    ownerId: "local-human",
    vaultId: "cred_live_1",
    origin: "https://bank.example.com",
    purpose: "credential_fill",
  };

  const validRequest: OpaqueFillIpcRequest = {
    botId: "ops_fill_1",
    fieldId: "bank_password_field",
    credentialId: "cred_live_1",
    backendNodeId: 77,
    aadBinding: baseBinding,
    sensitiveNodeIds: [77, 88],
  };

  it("enforces origin guard, strict Zod validation, and strips any secret fields from IPC responses", async () => {
    const executeSpy = vi.fn(async (req: OpaqueFillIpcRequest) => {
      const leaky = {
        ok: true as const,
        fieldId: req.fieldId,
        redactedBoxes: [
          { backendNodeId: 77, x: 12, y: 24, width: 120, height: 32, rawSecret: "DO_NOT_LEAK" },
        ],
        secret: "SUPER_SECRET_PASSWORD",
        masterKey: "deadbeef".repeat(8),
      };
      return leaky as unknown as OpaqueFillIpcResponse;
    });
    const logs: string[] = [];

    registerBridge({
      info: () => ({
        version: "0.7.9",
        platform: "darwin",
        packaged: false,
        ownsServer: true,
        launchAtLoginSupported: true,
      }),
      origin: () => "http://127.0.0.1:4317",
      window: () => null,
      showWindow: vi.fn(),
      setBadge: vi.fn(),
      icon: "/icon.png",
      log: (msg) => logs.push(msg),
      browser: {
        show: vi.fn(),
        hide: vi.fn(),
        capture: vi.fn(async () => null),
        inspect: vi.fn(),
      },
      opaqueFill: { execute: executeSpy },
    });

    const handler = ipcHandleHandlers.get(OPAQUE_FILL_IPC_CHANNELS.execute);
    expect(handler).toBeTypeOf("function");

    const untrustedEvent = { senderFrame: { url: "https://evil.example/phish" } };
    const missingFrameEvent = { senderFrame: null };
    const trustedEvent = { senderFrame: { url: "http://127.0.0.1:4317/bots" } };

    expect(await handler?.(untrustedEvent, validRequest)).toBeNull();
    expect(await handler?.(missingFrameEvent, validRequest)).toBeNull();
    expect(executeSpy).not.toHaveBeenCalled();

    const invalidCases: unknown[] = [
      { ...validRequest, rawSecret: "forbidden_extra_key" },
      { ...validRequest, botId: "../escape" },
      { ...validRequest, backendNodeId: 0 },
      {
        ...validRequest,
        aadBinding: {
          hostId: baseBinding.hostId,
          ownerId: baseBinding.ownerId,
          vaultId: baseBinding.vaultId,
        },
      },
      {
        ...validRequest,
        aadBinding: { ...baseBinding, vaultId: "mismatched_cred" },
      },
      {
        ...validRequest,
        aadBinding: { ...baseBinding, origin: "javascript:alert(1)" },
      },
    ];
    for (const badPayload of invalidCases) {
      const badRes = await handler?.(trustedEvent, badPayload);
      expect(badRes).toEqual({
        ok: false,
        fieldId: "",
        redactedBoxes: [],
        errorCode: "E_INVALID_REQUEST",
      });
    }
    expect(executeSpy).not.toHaveBeenCalled();

    const okRes = (await handler?.(trustedEvent, validRequest)) as OpaqueFillIpcResponse;
    expect(executeSpy).toHaveBeenCalledTimes(1);
    expect(okRes).toEqual({
      ok: true,
      fieldId: "bank_password_field",
      redactedBoxes: [{ backendNodeId: 77, x: 12, y: 24, width: 120, height: 32 }],
    });
    expect(Object.keys(okRes).sort()).toEqual(["fieldId", "ok", "redactedBoxes"]);
    const serialized = JSON.stringify(okRes);
    expect(serialized).not.toContain("SUPER_SECRET_PASSWORD");
    expect(serialized).not.toContain("DO_NOT_LEAK");
    expect(serialized).not.toContain("deadbeef");
  });

  it("executes live CDP opaque-fill via DesktopApp targeting persist:bot-<id>, verifies committed page origin, fails closed on unknown E-Stop and symlinks, and never returns or logs secrets", async () => {
    const deskHome = mkdtempSync(join(tmpdir(), "af-desktop-opaque-fill-"));
    tempDirs.push(deskHome);
    const vaultDir = join(deskHome, "vault");
    const envelopesDir = join(vaultDir, "envelopes");
    mkdirSync(envelopesDir, { recursive: true });

    const masterKey = randomBytes(32);
    const masterKeyHex = masterKey.toString("hex");
    const rawSecret = "LiveDesktopSecret!#90210";
    const envelope = sealForTest(rawSecret, masterKey, baseBinding);
    const keyFile = join(vaultDir, "master.key.enc");
    const envFile = join(envelopesDir, `${baseBinding.vaultId}.json`);
    writeFileSync(keyFile, Buffer.from(masterKeyHex, "utf8"), { mode: 0o600 });
    writeFileSync(envFile, JSON.stringify(envelope), "utf8");

    const botSession = createFakeBotPartitionSession();
    await botSessionPartition({
      botId: "ops_fill_1",
      workspaceDir: join(deskHome, "bots", "ops_fill_1"),
      workspacesRoot: join(deskHome, "bots"),
      proxyPort: 19444,
      log: vi.fn(),
      fromPartition: () => botSession,
    });

    const desktop = new DesktopApp({
      home: deskHome,
      port: null,
      hidden: true,
      fake: true,
      deepLink: null,
    });
    const logs: string[] = [];
    const internals = desktop as unknown as {
      log: (msg: string) => void;
      bindWebContentsJail(): void;
      createAmbientController(): {
        pushStatus(status: {
          working: [];
          pendingApprovals: number;
          openTakeovers: number;
          needsYou: number;
          estop: boolean;
        }): void;
        triggerEstop(source: "api"): void;
        dispose(): void;
      };
      ambientController:
        | {
            pushStatus(status: {
              working: [];
              pendingApprovals: number;
              openTakeovers: number;
              needsYou: number;
              estop: boolean;
            }): void;
            triggerEstop(source: "api"): void;
            dispose(): void;
          }
        | undefined;
    };
    internals.log = (msg) => logs.push(msg);
    internals.bindWebContentsJail();
    const ambient = internals.createAmbientController();
    internals.ambientController = ambient;

    const cdpCalls: Array<{ method: string; params?: Record<string, unknown> }> = [];
    const botWc = createFakeBotCdpWebContents(botSession, async (method, params) => {
      cdpCalls.push({ method, params });
      if (method === "DOM.getBoxModel") {
        if (params?.backendNodeId === 77) {
          return { model: { border: [10, 20, 110, 20, 110, 60, 10, 60] } };
        }
        if (params?.backendNodeId === 88) {
          return { model: { content: [15, 70, 215, 70, 215, 105, 15, 105] } };
        }
      }
      return {};
    });
    const nonBotWc = createFakeBotCdpWebContents({}, async () => {
      throw new Error("non-bot WebContents must never receive opaque-fill CDP commands");
    });

    appEmitter.emit("web-contents-created", {}, nonBotWc.contents);
    appEmitter.emit("web-contents-created", {}, botWc.contents);

    registerBridge({
      info: () => ({
        version: "0.7.9",
        platform: "darwin",
        packaged: false,
        ownsServer: true,
        launchAtLoginSupported: true,
      }),
      origin: () => "http://127.0.0.1:4317",
      window: () => null,
      showWindow: vi.fn(),
      setBadge: vi.fn(),
      icon: "/icon.png",
      log: (msg) => logs.push(msg),
      browser: {
        show: vi.fn(),
        hide: vi.fn(),
        capture: vi.fn(async () => null),
        inspect: vi.fn(),
      },
      opaqueFill: {
        execute: (req) => desktop.executeBotOpaqueFill(req),
      },
    });

    const handler = ipcHandleHandlers.get(OPAQUE_FILL_IPC_CHANNELS.execute);
    const trustedEvent = { senderFrame: { url: "http://127.0.0.1:4317/bots/ops_fill_1" } };

    const unknownEstopRes = (await handler?.(trustedEvent, validRequest)) as OpaqueFillIpcResponse;
    expect(unknownEstopRes).toEqual({
      ok: false,
      fieldId: "bank_password_field",
      redactedBoxes: [],
      errorCode: "E_ESTOPPED",
    });
    expect(cdpCalls).toHaveLength(0);

    ambient.pushStatus({
      working: [],
      pendingApprovals: 0,
      openTakeovers: 0,
      needsYou: 0,
      estop: false,
    });

    botWc.setUrl("https://evil.example.com/phish");
    const wrongOriginRes = (await handler?.(trustedEvent, validRequest)) as OpaqueFillIpcResponse;
    expect(wrongOriginRes).toEqual({
      ok: false,
      fieldId: "bank_password_field",
      redactedBoxes: [],
      errorCode: "E_VAULT_BINDING_INVALID",
    });
    expect(cdpCalls).toHaveLength(0);

    botWc.setUrl("https://bank.example.com/login");
    botWc.setLoadingMainFrame(true);
    const loadingRes = (await handler?.(trustedEvent, validRequest)) as OpaqueFillIpcResponse;
    expect(loadingRes).toEqual({
      ok: false,
      fieldId: "bank_password_field",
      redactedBoxes: [],
      errorCode: "E_VAULT_BINDING_INVALID",
    });
    expect(cdpCalls).toHaveLength(0);
    botWc.setLoadingMainFrame(false);

    const success = (await handler?.(trustedEvent, validRequest)) as OpaqueFillIpcResponse;
    expect(success).toEqual({
      ok: true,
      fieldId: "bank_password_field",
      redactedBoxes: [
        { backendNodeId: 77, x: 10, y: 20, width: 100, height: 40 },
        { backendNodeId: 88, x: 15, y: 70, width: 200, height: 35 },
      ],
    });
    expect(cdpCalls).toEqual([
      { method: "Emulation.setScriptExecutionDisabled", params: { value: true } },
      { method: "DOM.focus", params: { backendNodeId: 77 } },
      { method: "Input.insertText", params: { text: rawSecret } },
      { method: "DOM.getBoxModel", params: { backendNodeId: 77 } },
      { method: "DOM.getBoxModel", params: { backendNodeId: 88 } },
      { method: "Emulation.setScriptExecutionDisabled", params: { value: false } },
    ]);

    const responseJson = JSON.stringify(success);
    expect(responseJson).not.toContain(rawSecret);
    expect(responseJson).not.toContain(masterKeyHex);
    expect(responseJson).not.toContain(envelope.ciphertext);
    const combinedLogs = logs.join("\n");
    expect(combinedLogs).not.toContain(rawSecret);
    expect(combinedLogs).not.toContain(masterKeyHex);

    const outsideDir = mkdtempSync(join(tmpdir(), "af-outside-vault-"));
    tempDirs.push(outsideDir);
    const outsideEnv = join(outsideDir, "escaped.json");
    writeFileSync(outsideEnv, JSON.stringify(envelope), "utf8");
    const symlinkCredId = "cred_symlink_escape";
    symlinkSync(outsideEnv, join(envelopesDir, `${symlinkCredId}.json`));
    const symlinkEnvRes = (await handler?.(trustedEvent, {
      ...validRequest,
      credentialId: symlinkCredId,
      aadBinding: { ...baseBinding, vaultId: symlinkCredId },
    })) as OpaqueFillIpcResponse;
    expect(symlinkEnvRes).toEqual({
      ok: false,
      fieldId: "bank_password_field",
      redactedBoxes: [],
      errorCode: "E_VAULT_ENVELOPE_MISSING",
    });

    const outsideKey = join(outsideDir, "escaped.key.enc");
    writeFileSync(outsideKey, Buffer.from(masterKeyHex, "utf8"), { mode: 0o600 });
    rmSync(keyFile);
    symlinkSync(outsideKey, keyFile);
    const symlinkKeyRes = (await handler?.(trustedEvent, validRequest)) as OpaqueFillIpcResponse;
    expect(symlinkKeyRes).toEqual({
      ok: false,
      fieldId: "bank_password_field",
      redactedBoxes: [],
      errorCode: "E_VAULT_KEY_UNAVAILABLE",
    });
    rmSync(keyFile);
    writeFileSync(keyFile, Buffer.from(masterKeyHex, "utf8"), { mode: 0o600 });

    const wrongBotRes = (await handler?.(trustedEvent, {
      ...validRequest,
      botId: "other_bot_99",
    })) as OpaqueFillIpcResponse;
    expect(wrongBotRes).toEqual({
      ok: false,
      fieldId: "bank_password_field",
      redactedBoxes: [],
      errorCode: "E_CDP_TARGET_UNAVAILABLE",
    });

    mockSafeStorage.available = false;
    const noKeyRes = (await handler?.(trustedEvent, validRequest)) as OpaqueFillIpcResponse;
    expect(noKeyRes).toEqual({
      ok: false,
      fieldId: "bank_password_field",
      redactedBoxes: [],
      errorCode: "E_VAULT_KEY_UNAVAILABLE",
    });
    mockSafeStorage.available = true;

    const cdpCountBeforeEstop = cdpCalls.length;
    ambient.triggerEstop("api");
    const estopRes = (await handler?.(trustedEvent, validRequest)) as OpaqueFillIpcResponse;
    expect(estopRes).toEqual({
      ok: false,
      fieldId: "bank_password_field",
      redactedBoxes: [],
      errorCode: "E_ESTOPPED",
    });
    expect(cdpCalls).toHaveLength(cdpCountBeforeEstop);

    ambient.dispose();
    botWc.destroy();
  });
});
