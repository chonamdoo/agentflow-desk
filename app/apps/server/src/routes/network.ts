import {
  type AuthStatus,
  PairExchangeRequest,
  SetNetworkAccessRequest,
  SetNetworkPasswordRequest,
  type SetNetworkPasswordResponse,
  type SignInError,
  SignInRequest,
  TailscaleEnableRequest,
  TailscalePairRequest,
} from "@codeden/contracts";
import { type Context, Hono, type MiddlewareHandler } from "hono";
import { deleteCookie, getCookie, setCookie } from "hono/cookie";
import { type AfdeskFlags, isAfdeskFeatureEnabled } from "../afdesk-flags";
import type { NetworkAccess } from "../network/access";
import { getRequestMobileSession } from "../network/ingress";
import { PasswordRuleError } from "../network/store";
import { TailscaleCliError } from "../network/tailscale";
import type { TailscaleMobileManager } from "../network/tailscale-mobile";
import { isRemoteRequest, isTailscaleIngress, peerAddress } from "../security";
import { badRequest, forbidden, notFound, ServiceError } from "../services/errors";
import { tokensEqual } from "../token";
import { featureDisabledResponse, featureGateMiddleware } from "./feature-guard";
import { jsonBody } from "./validate";

export interface NetworkRouteContext {
  network: NetworkAccess;
  tailscale?: TailscaleMobileManager;
  /** Remote session cookie name (includes the port). */
  sessionCookie: () => string;
  /** Install-token cookie name, to tell whether a local browser is signed in. */
  tokenCookie: () => string;
  token: string;
  flags?: Readonly<AfdeskFlags>;
}

/** Session id of a remote caller, from its cookie. */
function remoteSessionId(c: Context, ctx: NetworkRouteContext): string | null {
  const mobile = getRequestMobileSession(c.req.raw);
  if (mobile) return mobile.id;
  const session = ctx.network.store.verifySession(getCookie(c, ctx.sessionCookie()));
  return session && session.scope === undefined ? session.id : null;
}

/** Changing network access is for this machine only (and the CLI). */
function requireLocal(c: Context): void {
  if (isRemoteRequest(c)) {
    throw forbidden("Network access can only be changed on the computer running AgentFlow Desk.");
  }
}

function resolvePairExchangePeerKey(c: Context): string {
  const tsUser = c.req.header("tailscale-user-login")?.trim().toLowerCase();
  if (tsUser) return `ts:${tsUser}`;
  const forwarded = c.req.header("x-forwarded-for")?.split(",").at(-1)?.trim().toLowerCase();
  if (forwarded) return `xff:${forwarded}`;
  const addr = peerAddress(c).trim().toLowerCase();
  return addr ? `ip:${addr}` : "unknown";
}

function setNoStore(c: Context): void {
  c.header("Cache-Control", "no-store");
  c.header("Pragma", "no-cache");
}

function anyRemoteFeatureGuard(flags: Readonly<AfdeskFlags> | undefined): MiddlewareHandler {
  return async (c, next) => {
    if (
      !isAfdeskFeatureEnabled(flags, "remoteAccess") &&
      !isAfdeskFeatureEnabled(flags, "tailscaleMobile")
    ) {
      return featureDisabledResponse(c, "remoteAccess");
    }
    await next();
  };
}

function requireTailscale(ctx: NetworkRouteContext): TailscaleMobileManager {
  if (!ctx.tailscale) {
    throw new ServiceError(
      503,
      "tailscale_unavailable",
      "Tailscale mobile manager is unavailable.",
    );
  }
  return ctx.tailscale;
}

function mapTailscaleError(error: unknown, c: Context): Response | never {
  if (error instanceof TailscaleCliError) {
    const status =
      error.code === "tailscale_route_in_use" || error.code === "tailscale_https_disabled"
        ? 409
        : 502;
    return c.json(
      {
        error: {
          code: error.code,
          message: error.message,
          stderrDiagnostic: error.stderrDiagnostic,
        },
      },
      status,
    );
  }
  throw error;
}

/**
 * `/api/network` (§15.1): status for everyone signed in; turning access on or off and the
 * password are loopback-only. Signed-in devices can be signed out from anywhere.
 */
export function networkRoutes(ctx: NetworkRouteContext) {
  const { network } = ctx;
  const remoteGuard = featureGateMiddleware(ctx.flags, "remoteAccess");
  const tailscaleGuard = featureGateMiddleware(ctx.flags, "tailscaleMobile");
  const anyGuard = anyRemoteFeatureGuard(ctx.flags);
  const statusFor = (c: Context) => {
    const sessionId = remoteSessionId(c, ctx);
    const status = network.status({ remote: isRemoteRequest(c), sessionId });
    if (!isTailscaleIngress(c)) return status;
    return {
      ...status,
      addresses: [],
      candidates: [],
      devices: sessionId ? status.devices.filter((device) => device.id === sessionId) : [],
    };
  };
  return new Hono()
    .get("/", anyGuard, (c) => c.json(statusFor(c)))
    .put("/", remoteGuard, jsonBody(SetNetworkAccessRequest), async (c) => {
      requireLocal(c);
      const { enabled } = c.req.valid("json");
      if (enabled && !network.store.passwordSet) {
        throw badRequest("Set a password before turning network access on.", "password_required");
      }
      await network.setEnabled(enabled);
      return c.json(statusFor(c));
    })
    .post("/password", remoteGuard, jsonBody(SetNetworkPasswordRequest), async (c) => {
      requireLocal(c);
      let generated: string | null;
      try {
        generated = await network.setPassword(c.req.valid("json"));
      } catch (error) {
        if (error instanceof PasswordRuleError) throw badRequest(error.message, error.code);
        throw error;
      }
      const body: SetNetworkPasswordResponse = { status: statusFor(c), generated };
      return c.json(body);
    })
    .delete("/devices/:id", anyGuard, (c) => {
      if (isTailscaleIngress(c)) {
        throw forbidden("Device management is restricted to the local machine.");
      }
      const id = c.req.param("id");
      if (!network.revoke(id)) throw notFound("No such device");
      ctx.tailscale?.revokeSession(id);
      return c.json(statusFor(c));
    })
    .delete("/devices", anyGuard, (c) => {
      if (isTailscaleIngress(c)) {
        throw forbidden("Device management is restricted to the local machine.");
      }
      network.revokeAll();
      ctx.tailscale?.revokeAllSessions();
      return c.json(statusFor(c));
    })
    .get("/tailscale", tailscaleGuard, (c) => {
      requireLocal(c);
      return c.json(requireTailscale(ctx).status());
    })
    .post("/tailscale/enable", tailscaleGuard, async (c) => {
      requireLocal(c);
      setNoStore(c);
      const raw = await c.req.json().catch(() => ({}));
      const parsed = TailscaleEnableRequest.safeParse(raw);
      if (!parsed.success) throw badRequest("Invalid Tailscale enable request.");
      try {
        const status = await requireTailscale(ctx).enable(parsed.data.servePort);
        return c.json(status);
      } catch (error) {
        return mapTailscaleError(error, c);
      }
    })
    .post("/tailscale/disable", tailscaleGuard, async (c) => {
      requireLocal(c);
      setNoStore(c);
      try {
        const status = await requireTailscale(ctx).disable();
        return c.json(status);
      } catch (error) {
        return mapTailscaleError(error, c);
      }
    })
    .post("/tailscale/pair", tailscaleGuard, async (c) => {
      requireLocal(c);
      setNoStore(c);
      const raw = await c.req.json().catch(() => ({}));
      const parsed = TailscalePairRequest.safeParse(raw);
      if (!parsed.success) throw badRequest("Invalid Tailscale pair request.");
      const result = await requireTailscale(ctx).openPairing({ scope: parsed.data.scope });
      return c.json(result);
    });
}

/** `/api/auth` (§15.1): sign-in for remote devices. Public; Host/Origin checks still apply. */
export function authRoutes(ctx: NetworkRouteContext) {
  const { network } = ctx;
  const remoteGuard = featureGateMiddleware(ctx.flags, "remoteAccess");
  const tailscaleGuard = featureGateMiddleware(ctx.flags, "tailscaleMobile");
  const anyGuard = anyRemoteFeatureGuard(ctx.flags);
  return new Hono()
    .use("*", async (c, next) => {
      await next();
      setNoStore(c);
    })
    .use("/sign-in", remoteGuard)
    .use("/sign-out", anyGuard)
    .get("/status", (c) => {
      const remote = isRemoteRequest(c);
      const body: AuthStatus = {
        remote,
        signedIn: remote
          ? remoteSessionId(c, ctx) !== null
          : tokensEqual(getCookie(c, ctx.tokenCookie()), ctx.token),
        networkEnabled: network.enabled || (ctx.tailscale?.enabled ?? false),
      };
      return c.json(body);
    })
    .post("/sign-in", jsonBody(SignInRequest), async (c) => {
      const address = peerAddress(c);
      const refuse = (
        status: 401 | 403 | 429,
        code: SignInError["error"]["code"],
        message: string,
        retryAfterMs: number | null = null,
      ) => {
        const retryAfterSec = retryAfterMs === null ? null : Math.ceil(retryAfterMs / 1000);
        if (retryAfterSec !== null) c.header("Retry-After", String(retryAfterSec));
        const body: SignInError = { error: { code, message, retryAfterSec } };
        return c.json(body, status);
      };
      if (!network.enabled) return refuse(403, "network_off", "Network access is off.");
      if (!isRemoteRequest(c)) {
        return refuse(
          403,
          "network_off",
          "Sign-in is for other devices; this computer uses its own link.",
        );
      }
      const gate = network.limiter.check(address);
      if (!gate.allowed) {
        const seconds = Math.ceil(gate.retryAfterMs / 1000);
        return gate.reason === "locked_out"
          ? refuse(
              429,
              "locked_out",
              `Too many wrong passwords. Try again in ${Math.ceil(seconds / 60)} min.`,
              gate.retryAfterMs,
            )
          : refuse(
              429,
              "rate_limited",
              `Wait ${seconds} s before trying again.`,
              gate.retryAfterMs,
            );
      }
      const { password } = c.req.valid("json");
      if (!(await network.store.checkPassword(password))) {
        network.limiter.fail(address);
        network.recordFailedSignIn(address, "wrong password");
        return refuse(401, "invalid_password", "That password is not right.");
      }
      network.limiter.succeed(address);
      const { token, session } = network.store.createSession({
        label: c.req.header("user-agent") ?? "",
        address: address || null,
      });
      setCookie(c, ctx.sessionCookie(), token, {
        httpOnly: true,
        sameSite: "Lax",
        secure: new URL(c.req.url).protocol === "https:",
        path: "/",
        maxAge: Math.floor((Date.parse(session.expiresAt) - Date.now()) / 1000),
      });
      return c.json({ ok: true as const });
    })
    .post("/pair/exchange", tailscaleGuard, jsonBody(PairExchangeRequest), (c) => {
      setNoStore(c);
      if (!isTailscaleIngress(c)) {
        return c.json(
          {
            error: {
              code: "tailscale_ingress_required",
              message: "Pairing exchange is only accepted on the Tailscale ingress.",
            },
          },
          403,
        );
      }
      const ts = requireTailscale(ctx);
      const input = c.req.valid("json");
      const outcome = ts.exchangePairingCode({
        code: input.code,
        deviceLabel: input.deviceLabel,
        env: input.env,
        requestHost: c.req.header("host") ?? "",
        peerKey: resolvePairExchangePeerKey(c),
      });
      if (!outcome.ok) {
        if (outcome.retryAfterSec !== undefined) {
          c.header("Retry-After", String(outcome.retryAfterSec));
        }
        return c.json({ error: { code: outcome.code, message: outcome.message } }, outcome.status);
      }
      return c.json(outcome.response, 200);
    })
    .post("/ws-ticket", tailscaleGuard, (c) => {
      setNoStore(c);
      const session = getRequestMobileSession(c.req.raw);
      if (!session) {
        return c.json(
          { error: { code: "sign_in_required", message: "Sign in to AgentFlow Desk" } },
          401,
        );
      }
      return c.json(requireTailscale(ctx).mintWsTicket(session), 200);
    })
    .post("/sign-out", (c) => {
      setNoStore(c);
      const id = remoteSessionId(c, ctx);
      if (id) {
        network.store.revoke(id);
        ctx.tailscale?.revokeSession(id);
      }
      deleteCookie(c, ctx.sessionCookie(), { path: "/" });
      return c.json({ ok: true as const });
    });
}
