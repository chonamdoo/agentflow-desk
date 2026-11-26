import { type Context, Hono } from "hono";
import { z } from "zod";
import { normalizeBiometricPublicKey } from "../bots/core/biometric-signing";
import type { NetworkAccess } from "../network/access";
import { getRequestMobileSession } from "../network/ingress";
import type { TailscaleMobileManager } from "../network/tailscale-mobile";
import type { PushDispatcher } from "../push/push-dispatcher";
import type { PushTokenStore } from "../push/push-store";

export interface MobileRoutesDeps {
  readonly network: NetworkAccess;
  readonly tailscale?: TailscaleMobileManager;
  readonly pushStore?: PushTokenStore;
  readonly push?: PushDispatcher;
}

const PushTokenBodySchema = z
  .object({
    platform: z.enum(["apns", "fcm"]),
    token: z
      .string()
      .min(8)
      .max(4096)
      .regex(/^[\x21-\x7e]+$/, "token must be printable ASCII without spaces"),
  })
  .strict();

const BiometricKeyBodySchema = z.object({ publicKey: z.string().min(1).max(512) }).strict();

const CURRENT = "current";

function noStore(c: Context): void {
  c.header("Cache-Control", "no-store");
}

/**
 * `/api/mobile`: what a paired phone may read and do about itself, and nothing about the host's
 * network settings. Every route needs a paired mobile session (not just any signed-in caller).
 */
export function mobileRoutes(deps: MobileRoutesDeps) {
  const requireMobileSession = (c: Context) => {
    const session = getRequestMobileSession(c.req.raw);
    if (!session || (session.scope !== "mobile:standard" && session.scope !== "mobile:readonly")) {
      return c.json(
        {
          error: {
            code: "mobile_session_required",
            message: "A paired mobile session is required",
          },
        },
        401,
      );
    }
    return session;
  };

  return new Hono()
    .use("*", async (c, next) => {
      await next();
      noStore(c);
    })
    .get("/devices", (c) => {
      const session = requireMobileSession(c);
      if (session instanceof Response) return session;
      const devices = deps.network.store
        .liveSessions()
        .filter(
          (record) => record.scope === "mobile:standard" || record.scope === "mobile:readonly",
        )
        .map((record) => ({
          id: record.id,
          label: record.label,
          scope: record.scope,
          last_seen_at: record.lastSeenAt,
          is_current: record.id === session.id,
          biometricKeyRegistered: record.biometricPublicKey !== undefined,
        }));
      return c.json({
        devices,
        push: deps.push?.enabledPlatforms() ?? { apns: false, fcm: false },
      });
    })
    .delete("/devices/:id", (c) => {
      const session = requireMobileSession(c);
      if (session instanceof Response) return session;
      const requested = c.req.param("id");
      if (requested !== CURRENT && requested !== session.id) {
        return c.json(
          {
            error: {
              code: "device_revoke_own_only",
              message: "A paired device can only disconnect itself; use the desktop for others",
            },
          },
          403,
        );
      }
      deps.pushStore?.remove(session.id);
      const revoked = deps.network.store.revoke(session.id);
      deps.tailscale?.revokeSession(session.id);
      return c.json({ revoked, id: session.id });
    })
    .post("/biometric-key", async (c) => {
      const session = requireMobileSession(c);
      if (session instanceof Response) return session;
      const parsed = BiometricKeyBodySchema.safeParse(await c.req.json().catch(() => null));
      const publicKey = parsed.success ? normalizeBiometricPublicKey(parsed.data.publicKey) : null;
      if (publicKey === null) {
        return c.json(
          {
            error: {
              code: "invalid_biometric_key",
              message: "publicKey must be a base64 X.509 ECDSA P-256 public key",
            },
          },
          400,
        );
      }
      const outcome = deps.network.store.setBiometricKey(session.id, publicKey);
      if (outcome === "exists") {
        return c.json(
          {
            error: {
              code: "biometric_key_exists",
              message:
                "This device already has a biometric key; re-pair from the desktop to change it",
            },
          },
          409,
        );
      }
      if (outcome === "unknown") {
        return c.json(
          { error: { code: "mobile_session_required", message: "Pair this device first" } },
          401,
        );
      }
      return c.json({ registered: true as const });
    })
    .post("/push-token", async (c) => {
      const session = requireMobileSession(c);
      if (session instanceof Response) return session;
      const parsed = PushTokenBodySchema.safeParse(await c.req.json().catch(() => null));
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_push_token",
              message: parsed.error.issues[0]?.message ?? "Invalid push token payload",
            },
          },
          400,
        );
      }
      const enabled = deps.push?.enabledPlatforms() ?? { apns: false, fcm: false };
      if (!deps.pushStore) {
        return c.json({ registered: false as const, enabled }, 200);
      }
      deps.pushStore.upsert({
        deviceId: session.id,
        platform: parsed.data.platform,
        token: parsed.data.token,
      });
      return c.json({
        registered: true as const,
        platform: parsed.data.platform,
        enabled,
        serverPushEnabled: enabled[parsed.data.platform],
      });
    })
    .delete("/push-token", (c) => {
      const session = requireMobileSession(c);
      if (session instanceof Response) return session;
      return c.json({ removed: deps.pushStore?.remove(session.id) ?? false });
    });
}
