import {
  type AuthStatus,
  DeviceExchangeRequest,
  DeviceIssueRequest,
  MOBILE_SESSION_DAYS,
  MobileScope,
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
import { z } from "zod";
import { type AfdeskFlags, isAfdeskFeatureEnabled } from "../afdesk-flags";
import { normalizeBiometricPublicKey } from "../bots/core/biometric-signing";
import type { NetworkAccess } from "../network/access";
import { getRequestMobileSession } from "../network/ingress";
import {
  SSH_ATTACH_COOKIE_NAME,
  SSH_ATTACH_SESSION_TTL_SEC,
  type SshAttachManager,
} from "../network/ssh-attach";
import { PasswordRuleError } from "../network/store";
import { TailscaleCliError } from "../network/tailscale";
import type { TailscaleMobileManager } from "../network/tailscale-mobile";
import {
  formatHostPort,
  isLocalIngress,
  isRemoteRequest,
  isSshAttachIngress,
  isTailscaleIngress,
  peerAddress,
} from "../security";
import { badRequest, conflict, forbidden, notFound, ServiceError } from "../services/errors";
import {
  buildMobilePairPayload,
  isAllowedTailscaleOrigin,
  type MobilePairCredential,
  probeTailscaleStatus,
  type TailscaleProbeResult,
} from "../services/network/tailscale";
import { tokensEqual } from "../token";
import { featureDisabledResponse, featureGateMiddleware } from "./feature-guard";
import { jsonBody } from "./validate";

const MobilePairRequestSchema = z
  .object({
    scope: MobileScope.default("mobile:standard"),
    deviceLabel: z.string().trim().min(1).max(120).optional(),
    mode: z.enum(["auto", "exchange", "token"]).default("auto"),
  })
  .strict();

export interface NetworkRouteContext {
  network: NetworkAccess;
  tailscale?: TailscaleMobileManager;
  sshAttach?: SshAttachManager;
  probeTailscale?: () => Promise<TailscaleProbeResult>;
  /** Remote session cookie name (includes the port). */
  sessionCookie: () => string;
  /** Install-token cookie name, to tell whether a local browser is signed in. */
  tokenCookie: () => string;
  token: string;
  flags?: Readonly<AfdeskFlags>;
  onQaNodePaired?: (input: { readonly sessionId: string; readonly label: string }) => void;
  onSessionRevoked?: (sessionId: string) => void;
  onAllSessionsRevoked?: () => void;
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
    throw forbidden("Network access can only be changed on the computer running AgentFlow.");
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

function requireLocalOwnerAuth(c: Context, ctx: NetworkRouteContext): Response | null {
  if (isSshAttachIngress(c) && getRequestMobileSession(c.req.raw)?.scope === "desktop:attach") {
    return null;
  }
  const authHeader = c.req.header("authorization");
  const bearer = authHeader?.toLowerCase().startsWith("bearer ")
    ? authHeader.slice(7).trim()
    : undefined;
  const cookie = getCookie(c, ctx.tokenCookie());
  if (!tokensEqual(bearer, ctx.token) && !tokensEqual(cookie, ctx.token)) {
    return c.json(
      {
        error: {
          code: "unauthorized",
          message: "Local owner authentication is required.",
        },
      },
      401,
    );
  }
  return null;
}

function validateMobilePairOrigin(
  c: Context,
  ctx: NetworkRouteContext,
  probe: TailscaleProbeResult,
): Response | null {
  c.header("Vary", "Origin");
  const origin = c.req.header("origin");
  if (origin === undefined) return null;
  const lanHosts = ctx.network
    .candidates()
    .filter((entry) => entry.kind === "lan")
    .map((entry) => entry.host);
  const serveStatus = ctx.tailscale?.status() ?? null;
  const attachSession = isSshAttachIngress(c) ? getRequestMobileSession(c.req.raw) : undefined;
  const extraOrigins =
    attachSession?.scope === "desktop:attach" && attachSession.boundOrigin
      ? [attachSession.boundOrigin]
      : undefined;
  const allowed = isAllowedTailscaleOrigin(origin, {
    expectedOrigin: ctx.tailscale?.expectedOrigin() ?? null,
    magicDnsName: serveStatus?.magicDnsName ?? probe.magicDnsName,
    servePort: serveStatus?.servePort,
    tailscaleIps: probe.tailscaleIps,
    serverPort: ctx.network.port,
    lanHosts,
    extraOrigins,
  });
  if (!allowed) {
    return c.json(
      {
        error: {
          code: "forbidden_origin",
          message: "Origin is not allowed for Tailscale mobile pairing.",
        },
      },
      403,
    );
  }
  c.header("Access-Control-Allow-Origin", origin);
  c.header("Access-Control-Allow-Headers", "Authorization, Content-Type");
  c.header("Access-Control-Allow-Methods", "GET, POST, OPTIONS");
  return null;
}

function resolvePairingBoundHost(ctx: NetworkRouteContext, probe: TailscaleProbeResult): string {
  const serveHost = ctx.tailscale?.expectedHost();
  if (serveHost) return serveHost;
  if (!isAfdeskFeatureEnabled(ctx.flags, "remoteAccess")) {
    return `127.0.0.1:${ctx.network.port}`;
  }
  if (probe.connected && probe.magicDnsName) {
    return probe.httpsServeEnabled
      ? probe.magicDnsName
      : `${probe.magicDnsName}:${ctx.network.port}`;
  }
  if (probe.connected && probe.tailscaleIpv4) {
    return `${probe.tailscaleIpv4}:${ctx.network.port}`;
  }
  const lan = ctx.network.candidates().find((entry) => entry.kind === "lan");
  if (lan) return formatHostPort(lan.host, ctx.network.port);
  return `127.0.0.1:${ctx.network.port}`;
}

function extractEnvFromQrUri(qrUri: string): string | undefined {
  try {
    return new URL(qrUri).searchParams.get("env") ?? undefined;
  } catch {
    return undefined;
  }
}

function setNoStore(c: Context): void {
  c.header("Cache-Control", "no-store");
  c.header("Pragma", "no-cache");
}

function anyRemoteFeatureGuard(flags: Readonly<AfdeskFlags> | undefined): MiddlewareHandler {
  return async (c, next) => {
    if (
      !isAfdeskFeatureEnabled(flags, "remoteAccess") &&
      !isAfdeskFeatureEnabled(flags, "tailscaleMobile") &&
      !isAfdeskFeatureEnabled(flags, "headlessHost")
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
      ctx.sshAttach?.revokeSession(id);
      ctx.onSessionRevoked?.(id);
      return c.json(statusFor(c));
    })
    .delete("/devices", anyGuard, (c) => {
      if (isTailscaleIngress(c)) {
        throw forbidden("Device management is restricted to the local machine.");
      }
      network.revokeAll();
      ctx.tailscale?.revokeAllSessions();
      ctx.sshAttach?.revokeAllSessions();
      ctx.onAllSessionsRevoked?.();
      return c.json(statusFor(c));
    })
    .get("/tailscale", tailscaleGuard, async (c) => {
      requireLocal(c);
      const status = requireTailscale(ctx).status();
      const wantProbe = c.req.query("probe");
      if (wantProbe === "1" || wantProbe === "true") {
        setNoStore(c);
        const vpn = await (ctx.probeTailscale ?? probeTailscaleStatus)();
        return c.json({ ...status, vpn });
      }
      return c.json(status);
    })
    .get("/tailscale/probe", async (c) => {
      requireLocal(c);
      const unauthorized = requireLocalOwnerAuth(c, ctx);
      if (unauthorized) return unauthorized;
      setNoStore(c);
      const probe = await (ctx.probeTailscale ?? probeTailscaleStatus)();
      return c.json(probe);
    })
    .get("/mobile-pair", async (c) => {
      requireLocal(c);
      const unauthorized = requireLocalOwnerAuth(c, ctx);
      if (unauthorized) return unauthorized;
      setNoStore(c);
      const probe = await (ctx.probeTailscale ?? probeTailscaleStatus)();
      const originDenied = validateMobilePairOrigin(c, ctx, probe);
      if (originDenied) return originDenied;
      return c.json(
        buildMobilePairPayload({
          probe,
          serveStatus: ctx.tailscale?.status() ?? null,
          networkCandidates: network.candidates(),
          serverPort: network.port,
          token: null,
          pairing: null,
        }),
      );
    })
    .post("/mobile-pair", async (c) => {
      requireLocal(c);
      const unauthorized = requireLocalOwnerAuth(c, ctx);
      if (unauthorized) return unauthorized;
      setNoStore(c);
      const raw = await c.req.json().catch(() => ({}));
      const parsed = MobilePairRequestSchema.safeParse(raw);
      if (!parsed.success) {
        throw badRequest("Invalid mobile pairing request.");
      }
      const probe = await (ctx.probeTailscale ?? probeTailscaleStatus)();
      const originDenied = validateMobilePairOrigin(c, ctx, probe);
      if (originDenied) return originDenied;
      const { scope, deviceLabel, mode } = parsed.data;
      const serveEnabled = ctx.tailscale?.enabled === true;
      const useExchange = mode === "exchange" || (mode === "auto" && serveEnabled);
      if (useExchange) {
        if (!ctx.tailscale || !serveEnabled) {
          throw conflict(
            "Enable Tailscale Serve before requesting exchange pairing.",
            "tailscale_not_enabled",
          );
        }
        const opened = await ctx.tailscale.openPairing({ scope });
        const pairing: MobilePairCredential = {
          mode: "exchange",
          scope: opened.scope,
          host: opened.host,
          expiresAt: opened.expiresAt,
          pairId: opened.pairId,
          code: opened.code,
          env: extractEnvFromQrUri(opened.qrUri),
          qrUri: opened.qrUri,
        };
        return c.json(
          buildMobilePairPayload({
            probe,
            serveStatus: ctx.tailscale.status(),
            networkCandidates: network.candidates(),
            serverPort: network.port,
            token: null,
            pairing,
          }),
        );
      }
      const boundHost = resolvePairingBoundHost(ctx, probe);
      const { token, session } = network.store.createSession({
        label: deviceLabel ?? "AgentFlow Mobile",
        address: "mobile-pair",
        scope,
        boundHost,
        ttlDays: MOBILE_SESSION_DAYS,
      });
      const pairing: MobilePairCredential = {
        mode: "token",
        scope,
        host: boundHost,
        expiresAt: session.expiresAt,
        sessionId: session.id,
      };
      return c.json(
        buildMobilePairPayload({
          probe,
          serveStatus: ctx.tailscale?.status() ?? null,
          networkCandidates: network.candidates(),
          serverPort: network.port,
          token,
          pairing,
        }),
      );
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
      const sshAttach = isSshAttachIngress(c);
      const body: AuthStatus = {
        remote,
        signedIn: sshAttach
          ? getRequestMobileSession(c.req.raw)?.scope === "desktop:attach"
          : remote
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
      const biometricPublicKey =
        input.biometricPublicKey === undefined
          ? undefined
          : normalizeBiometricPublicKey(input.biometricPublicKey);
      if (biometricPublicKey === null) {
        return c.json(
          {
            error: {
              code: "invalid_biometric_key",
              message: "biometricPublicKey must be a base64 X.509 ECDSA P-256 public key",
            },
          },
          400,
        );
      }
      const outcome = ts.exchangePairingCode({
        ...(biometricPublicKey !== undefined ? { biometricPublicKey } : {}),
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
      if (outcome.response.scope === "qa:node") {
        ctx.onQaNodePaired?.({
          sessionId: outcome.response.sessionId,
          label: input.deviceLabel,
        });
      }
      return c.json(outcome.response, 200);
    })
    .post("/device/issue", jsonBody(DeviceIssueRequest), (c) => {
      setNoStore(c);
      if (!isLocalIngress(c)) {
        return c.json(
          {
            error: {
              code: "local_ingress_required",
              message: "Device code issuance is restricted to the local ingress.",
            },
          },
          403,
        );
      }
      if (!isAfdeskFeatureEnabled(ctx.flags, "headlessHost") || !ctx.sshAttach) {
        return featureDisabledResponse(c, "headlessHost");
      }
      return c.json(ctx.sshAttach.issueCode(), 200);
    })
    .post("/device/exchange", jsonBody(DeviceExchangeRequest), (c) => {
      setNoStore(c);
      if (!isSshAttachIngress(c)) {
        return c.json(
          {
            error: {
              code: "ssh_attach_ingress_required",
              message: "Device code exchange is only accepted on the ssh-attach ingress.",
            },
          },
          403,
        );
      }
      if (!ctx.sshAttach?.enabled) {
        return featureDisabledResponse(c, "headlessHost");
      }
      const input = c.req.valid("json");
      const outcome = ctx.sshAttach.exchangeCode({
        code: input.code,
        deviceLabel: input.deviceLabel,
        instanceId: input.instanceId,
        origin: c.req.header("origin"),
        peerKey: resolvePairExchangePeerKey(c),
      });
      if (!outcome.ok) {
        if (outcome.retryAfterSec !== undefined) {
          c.header("Retry-After", String(outcome.retryAfterSec));
        }
        return c.json({ error: { code: outcome.code, message: outcome.message } }, outcome.status);
      }
      setCookie(c, SSH_ATTACH_COOKIE_NAME, outcome.token, {
        httpOnly: true,
        sameSite: "Strict",
        path: "/",
        maxAge: SSH_ATTACH_SESSION_TTL_SEC,
      });
      return c.json(outcome.response, 200);
    })
    .post("/ws-ticket", (c) => {
      setNoStore(c);
      const session = getRequestMobileSession(c.req.raw);
      if (!session) {
        return c.json(
          { error: { code: "sign_in_required", message: "Sign in to AgentFlow" } },
          401,
        );
      }
      if (session.scope !== "mobile:standard" && session.scope !== "mobile:readonly") {
        return c.json(
          {
            error: {
              code: "mobile_scope_denied",
              message: "This session scope cannot mint a WebSocket ticket.",
            },
          },
          403,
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
        ctx.sshAttach?.revokeSession(id);
        ctx.onSessionRevoked?.(id);
      }
      deleteCookie(c, ctx.sessionCookie(), { path: "/" });
      if (isSshAttachIngress(c)) {
        deleteCookie(c, SSH_ATTACH_COOKIE_NAME, { path: "/" });
      }
      return c.json({ ok: true as const });
    });
}
