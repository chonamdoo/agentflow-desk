import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SecretsStatus } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { type RunningServer, startServer } from "../src";
import { createAfLegacyRouteGuard } from "../src/af/legacy-guard";
import { setRequestMobileSession } from "../src/network/ingress";
import { createApi } from "../src/routes/api";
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

  it("rejects PUT /api/secrets/provider.<slug>.apiKey with 503 when OS keychain is unavailable", async () => {
    const secrets = new MemorySecretStore({ allowRemoteForTests: false });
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
      .route("/api/secrets", secretRoutes(stubServices));

    const res = await app.request("/api/secrets/provider.venice.apiKey", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ value: "sk-should-not-persist" }),
    });
    expect(res.status).toBe(503);
    expect(await res.json()).toEqual({
      error: {
        code: "keychain_unavailable",
        message: "OS keychain is required for provider API keys",
      },
    });
    expect(await secrets.get("provider.venice.apiKey")).toBeNull();
    expect(invalidated).toBe(0);
  });

  it("lists and deletes provider keys registered before any binding exists without writing secret values to disk", async () => {
    const token = "c".repeat(64);
    const home = mkdtempSync(join(tmpdir(), "codeden-secrets-unreferenced-"));
    tempHomes.push(home);
    const dataDir = join(home, "data");
    mkdirSync(join(home, "user"), { recursive: true });

    const server = await startServer({
      port: 0,
      dataDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      userHome: join(home, "user"),
      afLegacyGuard: createAfLegacyRouteGuard({ registeredWorktrees: () => [] }),
    });
    servers.push(server);

    const call = async (method: string, path: string, body?: unknown) => {
      const res = await fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      const text = await res.text();
      return { status: res.status, text, json: () => JSON.parse(text) as unknown };
    };

    const secretValue = "sk-unreferenced-never-on-disk-123456";
    expect(
      (await call("PUT", "/secrets/provider.unreferenced.apiKey", { value: secretValue })).status,
    ).toBe(200);

    const afterPutRes = await call("GET", "/secrets");
    expect(afterPutRes.status).toBe(200);
    expect(afterPutRes.text).not.toContain(secretValue);
    expect(SecretsStatus.parse(afterPutRes.json()).providerKeys).toContainEqual({
      key: "provider.unreferenced.apiKey",
      set: true,
    });

    const registryPath = join(dataDir, "provider-secret-keys.json");
    expect(existsSync(registryPath)).toBe(true);
    const registryRaw = readFileSync(registryPath, "utf8");
    expect(registryRaw).toContain("provider.unreferenced.apiKey");
    expect(registryRaw).not.toContain(secretValue);

    expect((await call("DELETE", "/secrets/provider.unreferenced.apiKey")).status).toBe(200);

    const afterDelete = SecretsStatus.parse((await call("GET", "/secrets")).json());
    expect(
      (afterDelete.providerKeys ?? []).find(
        (entry) => entry.key === "provider.unreferenced.apiKey",
      ),
    ).toBeUndefined();
  });

  it("blocks mobile sessions from mutating providers.httpEndpointHosts via PATCH /api/settings while desktop owner succeeds", async () => {
    const token = "d".repeat(64);
    const home = mkdtempSync(join(tmpdir(), "codeden-settings-egress-guard-"));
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

    const desktopRes = await fetch(`${server.url}/api/settings`, {
      method: "PATCH",
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: JSON.stringify({ providers: { httpEndpointHosts: ["api.venice.ai"] } }),
    });
    expect(desktopRes.status).toBe(200);
    const desktopSettings = (await desktopRes.json()) as {
      providers: { httpEndpointHosts: string[] };
    };
    expect(desktopSettings.providers.httpEndpointHosts).toEqual(["api.venice.ai"]);

    const api = createApi({
      services: server.services,
      runnerStatus: () => server.runners.status(),
      startedAt: Date.now(),
      shutdown: () => undefined,
      network: {
        token,
        network: server.network,
        tailscale: server.tailscale,
      } as Parameters<typeof createApi>[0]["network"],
      botDb: server.services.botDb,
    });

    const mobileReq = new Request("http://127.0.0.1/settings", {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ providers: { httpEndpointHosts: ["evil.example.com"] } }),
    });
    setRequestMobileSession(mobileReq, { id: "mobile-session-1", scope: "mobile:standard" });

    const mobileRes = await api.request(mobileReq);
    expect(mobileRes.status).toBe(403);
    expect(await mobileRes.json()).toEqual({
      error: {
        code: "desktop_owner_required",
        message: "Changing provider HTTP endpoint allowlist requires a desktop owner session",
      },
    });
    expect(server.services.settings.get().providers.httpEndpointHosts).toEqual(["api.venice.ai"]);

    const mobileNonEgressReq = new Request("http://127.0.0.1/settings", {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ providers: { disabled: ["codex"] } }),
    });
    setRequestMobileSession(mobileNonEgressReq, {
      id: "mobile-session-1",
      scope: "mobile:standard",
    });

    const mobileNonEgressRes = await api.request(mobileNonEgressReq);
    expect(mobileNonEgressRes.status).toBe(200);
  });

  it("does not poison the in-memory provider key registry when disk persistence fails on PUT or DELETE", async () => {
    const home = mkdtempSync(join(tmpdir(), "codeden-secrets-registry-retry-"));
    tempHomes.push(home);
    const dataDir = join(home, "data");
    const registryPath = join(dataDir, "provider-secret-keys.json");
    mkdirSync(registryPath, { recursive: true });

    const secrets = new MemorySecretStore();
    const stubServices = {
      secrets,
      paths: { home: dataDir },
      images: { invalidate: () => undefined },
    } as unknown as AppServices;

    const buildApp = () =>
      new Hono()
        .onError((err, c) => errorResponse(err, c))
        .route("/api/secrets", secretRoutes(stubServices));

    const app = buildApp();
    const secretValue = "sk-retry-persist-secret-77777";

    const firstPutRes = await app.request("/api/secrets/provider.retry.apiKey", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ value: secretValue }),
    });
    expect(firstPutRes.status).toBe(500);

    rmSync(registryPath, { recursive: true, force: true });

    const retryPutRes = await app.request("/api/secrets/provider.retry.apiKey", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ value: secretValue }),
    });
    expect(retryPutRes.status).toBe(200);
    expect(existsSync(registryPath)).toBe(true);

    const reloadedAfterPut = buildApp();
    const getAfterReload = await reloadedAfterPut.request("/api/secrets");
    expect(getAfterReload.status).toBe(200);
    const afterPutBody = await getAfterReload.text();
    expect(afterPutBody).not.toContain(secretValue);
    expect(SecretsStatus.parse(JSON.parse(afterPutBody)).providerKeys).toEqual([
      { key: "provider.retry.apiKey", set: true },
    ]);

    rmSync(registryPath, { force: true });
    mkdirSync(registryPath, { recursive: true });

    const firstDeleteRes = await reloadedAfterPut.request("/api/secrets/provider.retry.apiKey", {
      method: "DELETE",
    });
    expect(firstDeleteRes.status).toBe(500);

    rmSync(registryPath, { recursive: true, force: true });
    writeFileSync(
      registryPath,
      `${JSON.stringify({ keys: ["provider.retry.apiKey"] }, null, 2)}\n`,
    );

    const retryDeleteRes = await reloadedAfterPut.request("/api/secrets/provider.retry.apiKey", {
      method: "DELETE",
    });
    expect(retryDeleteRes.status).toBe(200);

    const reloadedAfterDelete = buildApp();
    const getAfterDeleteReload = await reloadedAfterDelete.request("/api/secrets");
    expect(getAfterDeleteReload.status).toBe(200);
    expect(SecretsStatus.parse(await getAfterDeleteReload.json()).providerKeys).toEqual([]);
  });
});
