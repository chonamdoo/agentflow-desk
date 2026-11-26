import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SecretsStatus } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { type RunningServer, startServer } from "../src";
import { createAfLegacyRouteGuard } from "../src/af/legacy-guard";
import { secretRoutes } from "../src/routes/system";
import { errorResponse } from "../src/routes/validate";
import type { AppServices } from "../src/services/container";
import { KeyringSecretStore, MemorySecretStore } from "../src/services/secrets";
import { removeTree } from "./support/remove-tree";

describe("dynamic provider secrets", () => {
  const tempHomes: string[] = [];
  const servers: RunningServer[] = [];

  afterEach(async () => {
    while (servers.length > 0) {
      const srv = servers.pop();
      if (srv) await srv.close();
    }
    while (tempHomes.length > 0) {
      const dir = tempHomes.pop();
      if (dir) await removeTree(dir);
    }
  });

  it("widens MemorySecretStore and KeyringSecretStore to accept ProviderSecretKey", async () => {
    const memory = new MemorySecretStore();
    await memory.set("provider.venice.apiKey", "sk-venice-mem-123");
    expect(await memory.get("provider.venice.apiKey")).toBe("sk-venice-mem-123");
    await memory.delete("provider.venice.apiKey");
    expect(await memory.get("provider.venice.apiKey")).toBeNull();

    const backing = new Map<string, string>();
    class FakeKeyringEntry {
      constructor(
        private readonly service: string,
        private readonly account: string,
      ) {}
      private get slot(): string {
        return `${this.service}:${this.account}`;
      }
      async getPassword(): Promise<string | null> {
        return backing.get(this.slot) ?? null;
      }
      async setPassword(password: string): Promise<void> {
        backing.set(this.slot, password);
      }
      async deletePassword(): Promise<boolean> {
        return backing.delete(this.slot);
      }
    }

    const keyring = new KeyringSecretStore(FakeKeyringEntry, "codeden-test");
    await keyring.set("provider.venice.apiKey", "sk-venice-keyring-456");
    expect(await keyring.get("provider.venice.apiKey")).toBe("sk-venice-keyring-456");
    expect(backing.get("codeden-test:provider.venice.apiKey")).toBe("sk-venice-keyring-456");
    await keyring.delete("provider.venice.apiKey");
    expect(await keyring.get("provider.venice.apiKey")).toBeNull();
  });

  it("supports PUT/DELETE/GET /api/secrets for provider.<slug>.apiKey with injected listProviderSecretKeys", async () => {
    const secrets = new MemorySecretStore();
    let invalidated = 0;
    const stubServices = {
      secrets,
      images: {
        invalidate: () => {
          invalidated += 1;
        },
      },
    } as unknown as AppServices;

    const app = new Hono()
      .onError((err, c) => errorResponse(err, c))
      .route(
        "/api/secrets",
        secretRoutes(stubServices, {
          listProviderSecretKeys: () => ["provider.venice.apiKey", "provider.openrouter.apiKey"],
        }),
      );

    const secretValue = "sk-venice-never-return-this-value";

    const putRes = await app.request("/api/secrets/provider.venice.apiKey", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ value: secretValue }),
    });
    expect(putRes.status).toBe(200);
    expect(invalidated).toBe(1);

    const getRes = await app.request("/api/secrets");
    expect(getRes.status).toBe(200);
    const getBodyText = await getRes.text();
    expect(getBodyText).not.toContain(secretValue);
    const status = SecretsStatus.parse(JSON.parse(getBodyText));
    expect(status.providerKeys).toEqual([
      { key: "provider.openrouter.apiKey", set: false },
      { key: "provider.venice.apiKey", set: true },
    ]);

    const badKeyRes = await app.request("/api/secrets/provider.Venice.apiKey", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ value: "x" }),
    });
    expect(badKeyRes.status).toBe(400);

    const delRes = await app.request("/api/secrets/provider.venice.apiKey", {
      method: "DELETE",
    });
    expect(delRes.status).toBe(200);
    expect(invalidated).toBe(2);

    const afterDelete = SecretsStatus.parse(await (await app.request("/api/secrets")).json());
    expect(afterDelete.providerKeys).toEqual([
      { key: "provider.openrouter.apiKey", set: false },
      { key: "provider.venice.apiKey", set: false },
    ]);
  });

  it("populates providerKeys in GET /api/secrets from provider_bindings.vault_ref without leaking values", async () => {
    const token = "b".repeat(64);
    const home = mkdtempSync(join(tmpdir(), "codeden-secrets-route-"));
    tempHomes.push(home);
    mkdirSync(join(home, "user"), { recursive: true });

    const server = await startServer({
      port: 0,
      dataDir: join(home, "data"),
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      userHome: join(home, "user"),
      afLegacyGuard: createAfLegacyRouteGuard({ registeredWorktrees: () => [] }),
    });
    servers.push(server);

    const botDb = server.services.botDb;
    if (!botDb) throw new Error("expected botDb on running server");

    botDb
      .prepare(
        `INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint)
         VALUES (?, ?, ?, ?, ?, ?)`,
      )
      .run(
        "bind-venice-test",
        "ollama",
        "llama3.3",
        "vault_ref",
        "vault:provider.venice.apiKey",
        "http://127.0.0.1:11434/v1",
      );
    botDb
      .prepare(
        `INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint)
         VALUES (?, ?, ?, ?, ?, ?)`,
      )
      .run(
        "bind-ignored-namespace",
        "ollama",
        "llama3.3",
        "vault_ref",
        "vault:bot.other.secret",
        "http://127.0.0.1:11434/v1",
      );

    const call = async (method: string, path: string, body?: unknown) => {
      const res = await fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      const text = await res.text();
      return { status: res.status, text, json: () => JSON.parse(text) as unknown };
    };

    const initial = SecretsStatus.parse((await call("GET", "/secrets")).json());
    expect(initial.providerKeys).toEqual([{ key: "provider.venice.apiKey", set: false }]);

    const secretValue = "sk-venice-integration-secret-99999";
    expect(
      (await call("PUT", "/secrets/provider.venice.apiKey", { value: secretValue })).status,
    ).toBe(200);

    const afterPutRes = await call("GET", "/secrets");
    expect(afterPutRes.status).toBe(200);
    expect(afterPutRes.text).not.toContain(secretValue);
    const afterPut = SecretsStatus.parse(afterPutRes.json());
    expect(afterPut.providerKeys).toEqual([{ key: "provider.venice.apiKey", set: true }]);

    expect((await call("DELETE", "/secrets/provider.venice.apiKey")).status).toBe(200);

    const afterDelete = SecretsStatus.parse((await call("GET", "/secrets")).json());
    expect(afterDelete.providerKeys).toEqual([{ key: "provider.venice.apiKey", set: false }]);
  });
});
