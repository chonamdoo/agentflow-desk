import { generateKeyPairSync } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { resolveAfdeskFlags } from "../src/afdesk-flags";
import { openDatabase } from "../src/db/client";
import { NetworkAccess } from "../src/network/access";
import type { BindHost, HttpListener } from "../src/network/listener";
import { RemoteAccessStore } from "../src/network/store";
import { PushDispatcher } from "../src/push/push-dispatcher";
import { PushTokenStore } from "../src/push/push-store";
import { mobileRoutes } from "../src/routes/mobile";
import { networkRoutes } from "../src/routes/network";
import { errorResponse } from "../src/routes/validate";
import { loopbackOrigins, securityMiddleware } from "../src/security";

const PORT = 4317;
const LAN_IP = "192.168.1.42";
const HOST = `${LAN_IP}:${PORT}`;
const PEER = "192.168.1.88";
const INSTALL_TOKEN = "a".repeat(64);
const tempDirs: string[] = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

class FakeListener {
  host: BindHost = "0.0.0.0";
  port = PORT;
  async rebind(host: BindHost) {
    this.host = host;
  }
  dropRemote() {
    return 0;
  }
}

async function setup() {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-mobile-devices-"));
  tempDirs.push(dir);
  const store = new RemoteAccessStore(join(dir, "remote-access.json"));
  const network = new NetworkAccess({
    store,
    listener: new FakeListener() as unknown as HttpListener,
    interfaces: () => ({
      en0: [
        {
          address: LAN_IP,
          family: "IPv4",
          internal: false,
          netmask: "255.255.255.0",
          mac: "00:00:00:00:00:00",
          cidr: `${LAN_IP}/24`,
        },
      ],
    }),
    enabled: true,
  });
  await network.setPassword({ password: "maple-river-quiet-orbit-candle" });
  await network.setEnabled(true);

  const opened = openDatabase(":memory:");
  const pushStore = new PushTokenStore(opened.client);
  const push = new PushDispatcher({
    db: opened.client,
    store: pushStore,
    senders: [],
    liveDeviceIds: () => new Set(),
  });

  const mint = (label: string, scope: "mobile:standard" | "mobile:readonly") => {
    const { token, session } = store.createSession({
      label,
      address: "tailscale-serve",
      scope,
      boundHost: HOST,
      ttlDays: 7,
    });
    return { token, id: session.id };
  };
  const webSession = store.createSession({ label: "Safari on Mac", address: PEER });

  const routeCtx = {
    network,
    sessionCookie: () => `codeden_session_${PORT}`,
    tokenCookie: () => `codeden_token_${PORT}`,
    token: INSTALL_TOKEN,
    flags: resolveAfdeskFlags({ remoteAccess: true }),
  };
  const app = new Hono();
  app.use(
    "*",
    securityMiddleware({
      token: INSTALL_TOKEN,
      cookieName: routeCtx.tokenCookie,
      allowedOrigins: () => new Set([...loopbackOrigins(PORT), `http://${HOST}`]),
      publicPaths: new Set(["/api/health"]),
      remote: {
        enabled: () => network.enabled,
        ownHosts: () => network.ownHosts(),
        port: () => PORT,
        sessionCookieName: routeCtx.sessionCookie,
        verifySession: (t) => {
          const session = network.store.verifySession(t);
          return session && session.scope === undefined ? session : undefined;
        },
        verifyBearerSession: (t, host) => {
          if (!t) return undefined;
          const session = network.store.verifySession(t);
          if (!session?.scope || !session.boundHost) return undefined;
          if (session.boundHost.trim().toLowerCase() !== host.trim().toLowerCase())
            return undefined;
          return { id: session.id, scope: session.scope, boundHost: session.boundHost };
        },
      },
    }),
  );
  app.route(
    "/api",
    new Hono()
      .onError((err, c) => errorResponse(err, c))
      .route("/network", networkRoutes(routeCtx))
      .route("/mobile", mobileRoutes({ network, pushStore, push }))
      .post("/bots/estop", (c) => c.json({ reached: true })),
  );

  const send = (
    token: string | undefined,
    path: string,
    init: { method?: string; body?: unknown } = {},
  ) => {
    const headers = new Headers({ host: HOST });
    if (token) headers.set("authorization", `Bearer ${token}`);
    let body: string | undefined;
    if (init.body !== undefined) {
      body = JSON.stringify(init.body);
      headers.set("content-type", "application/json");
    }
    return Promise.resolve(
      app.request(
        `http://${HOST}${path}`,
        { method: init.method ?? "GET", headers, body },
        { incoming: { socket: { remoteAddress: PEER } } },
      ),
    );
  };
  return { send, mint, store, pushStore, webSession, close: () => opened.close() };
}

describe("GET /api/mobile/devices", () => {
  it("lists only paired phones, with exactly the fields a phone may see, and marks the caller", async () => {
    const ctx = await setup();
    try {
      const phone = ctx.mint("iPhone 16 Pro", "mobile:standard");
      const ipad = ctx.mint("iPad Air", "mobile:readonly");
      const res = await ctx.send(phone.token, "/api/mobile/devices");
      expect(res.status).toBe(200);
      expect(res.headers.get("cache-control")).toBe("no-store");
      const body = (await res.json()) as {
        devices: Array<Record<string, unknown>>;
        push: { apns: boolean; fcm: boolean };
      };
      expect(body.devices.map((d) => d.id).sort()).toEqual([phone.id, ipad.id].sort());
      for (const device of body.devices) {
        expect(Object.keys(device).sort()).toEqual([
          "biometricKeyRegistered",
          "id",
          "is_current",
          "label",
          "last_seen_at",
          "scope",
        ]);
      }
      expect(body.devices.find((d) => d.id === phone.id)).toMatchObject({
        label: "iPhone 16 Pro",
        scope: "mobile:standard",
        is_current: true,
      });
      expect(body.devices.find((d) => d.id === ipad.id)).toMatchObject({
        scope: "mobile:readonly",
        is_current: false,
      });
      expect(body.push).toEqual({ apns: false, fcm: false });
      expect(JSON.stringify(body)).not.toContain("Safari on Mac");
    } finally {
      ctx.close();
    }
  });

  it("needs a paired mobile bearer and does not open any other network setting", async () => {
    const ctx = await setup();
    try {
      const phone = ctx.mint("iPhone", "mobile:standard");
      expect((await ctx.send(undefined, "/api/mobile/devices")).status).toBe(401);
      expect((await ctx.send("cds_not-a-real-token", "/api/mobile/devices")).status).toBe(401);
      for (const path of ["/api/network", "/api/network/devices", "/api/network/tailscale"]) {
        const res = await ctx.send(phone.token, path);
        expect(res.status, path).toBe(403);
      }
    } finally {
      ctx.close();
    }
  });
});

describe("DELETE /api/mobile/devices/:id", () => {
  it("lets a phone disconnect only itself, and drops its push token", async () => {
    const ctx = await setup();
    try {
      const phone = ctx.mint("iPhone", "mobile:standard");
      const ipad = ctx.mint("iPad", "mobile:standard");
      ctx.pushStore.upsert({ deviceId: phone.id, platform: "apns", token: "a".repeat(64) });

      const other = await ctx.send(phone.token, `/api/mobile/devices/${ipad.id}`, {
        method: "DELETE",
      });
      expect(other.status).toBe(403);
      expect(((await other.json()) as { error: { code: string } }).error.code).toBe(
        "device_revoke_own_only",
      );
      expect(ctx.store.liveSessions().some((s) => s.id === ipad.id)).toBe(true);

      const own = await ctx.send(phone.token, "/api/mobile/devices/current", { method: "DELETE" });
      expect(own.status).toBe(200);
      expect(await own.json()).toEqual({ revoked: true, id: phone.id });
      expect(ctx.store.liveSessions().some((s) => s.id === phone.id)).toBe(false);
      expect(ctx.pushStore.get(phone.id)).toBeNull();
      expect((await ctx.send(phone.token, "/api/mobile/devices")).status).toBe(401);
    } finally {
      ctx.close();
    }
  });

  it("lets a read-only phone disconnect itself and register push, but nothing else", async () => {
    const ctx = await setup();
    try {
      const ro = ctx.mint("iPad", "mobile:readonly");
      const registered = await ctx.send(ro.token, "/api/mobile/push-token", {
        method: "POST",
        body: { platform: "fcm", token: "fcm-token-value-0123456789" },
      });
      expect(registered.status).toBe(200);
      expect(ctx.pushStore.get(ro.id)).toMatchObject({ platform: "fcm" });
      const blocked = await ctx.send(ro.token, "/api/bots/estop", { method: "POST", body: {} });
      expect(blocked.status).toBe(403);
      const other = await ctx.send(ro.token, "/api/mobile/devices/some-other-id", {
        method: "DELETE",
      });
      expect(other.status).toBe(403);
      const own = await ctx.send(ro.token, "/api/mobile/devices/current", { method: "DELETE" });
      expect(own.status).toBe(200);
    } finally {
      ctx.close();
    }
  });
});

describe("POST /api/mobile/push-token", () => {
  it("stores one token per device, replaces it on re-register, and rejects malformed tokens", async () => {
    const ctx = await setup();
    try {
      const phone = ctx.mint("iPhone", "mobile:standard");
      const first = await ctx.send(phone.token, "/api/mobile/push-token", {
        method: "POST",
        body: { platform: "apns", token: "1".repeat(64) },
      });
      expect(first.status).toBe(200);
      expect(await first.json()).toMatchObject({
        registered: true,
        platform: "apns",
        serverPushEnabled: false,
      });
      await ctx.send(phone.token, "/api/mobile/push-token", {
        method: "POST",
        body: { platform: "fcm", token: "fcm-token-value-0123456789" },
      });
      expect(ctx.pushStore.list()).toEqual([
        { deviceId: phone.id, platform: "fcm", token: "fcm-token-value-0123456789" },
      ]);

      for (const body of [
        { platform: "sms", token: "x".repeat(20) },
        { platform: "apns", token: "short" },
        { platform: "apns", token: "has space in token!" },
        { platform: "apns", token: "a".repeat(64), extra: 1 },
      ]) {
        const res = await ctx.send(phone.token, "/api/mobile/push-token", { method: "POST", body });
        expect(res.status).toBe(400);
      }

      const removed = await ctx.send(phone.token, "/api/mobile/push-token", { method: "DELETE" });
      expect(await removed.json()).toEqual({ removed: true });
      expect(ctx.pushStore.list()).toEqual([]);
    } finally {
      ctx.close();
    }
  });
});

function spki(type: "ec" | "rsa"): string {
  const { publicKey } =
    type === "ec"
      ? generateKeyPairSync("ec", { namedCurve: "prime256v1" })
      : generateKeyPairSync("rsa", { modulusLength: 2048 });
  return publicKey.export({ format: "der", type: "spki" }).toString("base64");
}

describe("POST /api/mobile/biometric-key", () => {
  it("registers a device's key once, shows it in the device list, and never replaces it", async () => {
    const ctx = await setup();
    try {
      const phone = ctx.mint("iPhone", "mobile:standard");
      const key = spki("ec");
      const first = await ctx.send(phone.token, "/api/mobile/biometric-key", {
        method: "POST",
        body: { publicKey: key },
      });
      expect(first.status).toBe(200);
      expect(await first.json()).toEqual({ registered: true });
      expect(ctx.store.liveSessions().find((s) => s.id === phone.id)?.biometricPublicKey).toBe(key);

      const replace = await ctx.send(phone.token, "/api/mobile/biometric-key", {
        method: "POST",
        body: { publicKey: spki("ec") },
      });
      expect(replace.status).toBe(409);
      expect(((await replace.json()) as { error: { code: string } }).error.code).toBe(
        "biometric_key_exists",
      );
      expect(ctx.store.liveSessions().find((s) => s.id === phone.id)?.biometricPublicKey).toBe(key);

      const list = (await (await ctx.send(phone.token, "/api/mobile/devices")).json()) as {
        devices: Array<{ id: string; biometricKeyRegistered: boolean }>;
      };
      expect(list.devices.find((d) => d.id === phone.id)?.biometricKeyRegistered).toBe(true);
      expect(JSON.stringify(list)).not.toContain(key);
    } finally {
      ctx.close();
    }
  });

  it("rejects keys that are not an ECDSA P-256 SPKI, and read-only phones", async () => {
    const ctx = await setup();
    try {
      const phone = ctx.mint("iPhone", "mobile:standard");
      for (const publicKey of [spki("rsa"), "not base64!", "AAAA", ""]) {
        const res = await ctx.send(phone.token, "/api/mobile/biometric-key", {
          method: "POST",
          body: { publicKey },
        });
        expect(res.status, publicKey.slice(0, 8)).toBe(400);
      }
      const ro = ctx.mint("iPad", "mobile:readonly");
      const res = await ctx.send(ro.token, "/api/mobile/biometric-key", {
        method: "POST",
        body: { publicKey: spki("ec") },
      });
      expect(res.status).toBe(403);
      expect(
        ctx.store.liveSessions().find((s) => s.id === phone.id)?.biometricPublicKey,
      ).toBeUndefined();
    } finally {
      ctx.close();
    }
  });
});
