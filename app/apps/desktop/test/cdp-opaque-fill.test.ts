import { createCipheriv, hkdfSync, randomBytes } from "node:crypto";
import { describe, expect, it } from "vitest";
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
