import { describe, expect, it, vi } from "vitest";
import {
  canStoreRemoteProviderSecrets,
  KeyringSecretStore,
  MemorySecretStore,
  type SecretStore,
} from "../../services/secrets";
import {
  ProviderSecretError,
  parseProviderVaultRef,
  resolveProviderApiKey,
} from "./provider-secret";

describe("provider-secret", () => {
  describe("parseProviderVaultRef", () => {
    it("parses valid vault:provider.<slug>.apiKey references", () => {
      expect(parseProviderVaultRef("vault:provider.venice.apiKey")).toBe("provider.venice.apiKey");
      expect(parseProviderVaultRef("vault:provider.a.apiKey")).toBe("provider.a.apiKey");
      expect(parseProviderVaultRef("vault:provider.openrouter-1.apiKey")).toBe(
        "provider.openrouter-1.apiKey",
      );
      const maxSlug = `a${"b".repeat(62)}`;
      expect(parseProviderVaultRef(`vault:provider.${maxSlug}.apiKey`)).toBe(
        `provider.${maxSlug}.apiKey`,
      );
    });

    it("rejects invalid namespaces, casing, whitespace, and overly long slugs", () => {
      const invalidRefs = [
        "",
        "provider.venice.apiKey",
        "vault:provider.Venice.apiKey",
        "vault:provider.-venice.apiKey",
        "vault:provider..apiKey",
        `vault:provider.a${"b".repeat(63)}.apiKey`,
        "vault:provider.venice.token",
        "vault:bot.my-bot.apiKey",
        "vault:connector.slack.token",
        "vault:elevenlabs.apiKey",
        "sha256:0123456789abcdef",
        " vault:provider.venice.apiKey",
        "vault:provider.venice.apiKey ",
        "vault:provider.a/b.apiKey",
      ];
      for (const ref of invalidRefs) {
        expect(parseProviderVaultRef(ref)).toBeNull();
      }
    });
  });

  describe("resolveProviderApiKey", () => {
    it("returns the stored key for a valid provider vaultRef", async () => {
      const store = new MemorySecretStore();
      const secret = "sk-test-venice-9876543210";
      await store.set("provider.venice.apiKey", secret);

      const resolved = await resolveProviderApiKey(store, "vault:provider.venice.apiKey", {
        required: true,
      });
      expect(resolved).toBe(secret);
    });

    it("returns null when vaultRef is null/undefined and not required (loopback)", async () => {
      const store = new MemorySecretStore();
      await expect(resolveProviderApiKey(store, null, { required: false })).resolves.toBeNull();
      await expect(
        resolveProviderApiKey(store, undefined, { required: false }),
      ).resolves.toBeNull();
    });

    it("throws missing_secret_ref when vaultRef is null/undefined and required", async () => {
      const store = new MemorySecretStore();
      for (const ref of [null, undefined] as const) {
        let caught: unknown;
        try {
          await resolveProviderApiKey(store, ref, { required: true });
        } catch (err) {
          caught = err;
        }
        expect(caught).toBeInstanceOf(ProviderSecretError);
        const err = caught as ProviderSecretError;
        expect(err.code).toBe("missing_secret_ref");
        expect(err.secretKey).toBeNull();
        expect("cause" in err).toBe(false);
      }
    });

    it("rejects non-provider vault namespaces fail-closed without querying the store", async () => {
      const getSpy = vi.fn<SecretStore["get"]>(async () => "plaintext-bot-secret");
      const store: SecretStore = {
        backend: "memory",
        get: getSpy,
        set: async () => undefined,
        delete: async () => undefined,
      };

      for (const badRef of [
        "vault:bot.researcher.secret",
        "vault:connector.github.token",
        "vault:provider.BadCase.apiKey",
        "provider.venice.apiKey",
        "",
      ]) {
        for (const required of [true, false]) {
          let caught: unknown;
          try {
            await resolveProviderApiKey(store, badRef, { required });
          } catch (err) {
            caught = err;
          }
          expect(caught).toBeInstanceOf(ProviderSecretError);
          const err = caught as ProviderSecretError;
          expect(err.code).toBe("invalid_secret_ref");
          expect(err.secretKey).toBeNull();
          expect("cause" in err).toBe(false);
        }
      }
      expect(getSpy).not.toHaveBeenCalled();
    });

    it("throws secret_not_configured with key name only when keychain entry is missing or blank", async () => {
      const store = new MemorySecretStore();

      let missingErr: unknown;
      try {
        await resolveProviderApiKey(store, "vault:provider.venice.apiKey", { required: true });
      } catch (err) {
        missingErr = err;
      }
      expect(missingErr).toBeInstanceOf(ProviderSecretError);
      const err = missingErr as ProviderSecretError;
      expect(err.code).toBe("secret_not_configured");
      expect(err.secretKey).toBe("provider.venice.apiKey");
      expect(err.message).toContain("provider.venice.apiKey");
      expect("cause" in err).toBe(false);

      await store.set("provider.venice.apiKey", "   ");
      await expect(
        resolveProviderApiKey(store, "vault:provider.venice.apiKey", { required: false }),
      ).rejects.toMatchObject({
        code: "secret_not_configured",
        secretKey: "provider.venice.apiKey",
      });
    });

    it("rejects memory fallback without allowRemoteForTests unless explicitly opted in", async () => {
      const restrictedMemory = new MemorySecretStore({ allowRemoteForTests: false });
      await restrictedMemory.set("provider.venice.apiKey", "sk-mem-fallback-blocked");

      expect(canStoreRemoteProviderSecrets(restrictedMemory)).toBe(false);
      expect(canStoreRemoteProviderSecrets(new MemorySecretStore())).toBe(true);
      expect(
        canStoreRemoteProviderSecrets(
          new KeyringSecretStore(
            class {
              async getPassword() {
                return null;
              }
              async setPassword() {
                return undefined;
              }
              async deletePassword() {
                return true;
              }
            },
          ),
        ),
      ).toBe(true);

      await expect(
        resolveProviderApiKey(restrictedMemory, "vault:provider.venice.apiKey", {
          required: true,
        }),
      ).rejects.toMatchObject({
        code: "provider_keychain_unavailable",
        secretKey: "provider.venice.apiKey",
      });

      await expect(
        resolveProviderApiKey(restrictedMemory, "vault:provider.venice.apiKey", {
          required: true,
          allowInMemoryFallback: true,
        }),
      ).resolves.toBe("sk-mem-fallback-blocked");

      await expect(
        resolveProviderApiKey(restrictedMemory, null, { required: false }),
      ).resolves.toBeNull();
    });
  });
});
