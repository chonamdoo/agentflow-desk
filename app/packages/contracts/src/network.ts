import { z } from "zod";
import { Id, Timestamp } from "./common";

/**
 * Network access (§15.1): an opt-in way to open CodeDen from a phone or tablet on the same
 * network, or over the user's own VPN. Off by default; turning it on needs a password. The
 * runner, `/mcp` and network management stay loopback-only whatever this says.
 */

/** Shortest accepted network-access password. */
export const PASSWORD_MIN_LENGTH = 15;
/** Longest accepted password (keeps hashing cheap and bounded). */
export const PASSWORD_MAX_LENGTH = 256;
/** How long a remote device stays signed in. */
export const REMOTE_SESSION_DAYS = 90;

/** The password rules in plain words, shown next to the password field. */
export const PASSWORD_RULE_TEXT =
  "Use at least 15 characters. A short sentence or a few random words works well. Very common passwords, repeated characters and simple sequences such as abcdef… or 12345… are refused.";

/** Base words of very common passwords; a password made of one of these plus digits is refused. */
const COMMON_WORDS = new Set([
  "password",
  "passw0rd",
  "letmein",
  "welcome",
  "admin",
  "administrator",
  "iloveyou",
  "qwerty",
  "monkey",
  "dragon",
  "football",
  "baseball",
  "sunshine",
  "princess",
  "superman",
  "batman",
  "trustno",
  "master",
  "shadow",
  "michael",
  "jennifer",
  "computer",
  "secret",
  "changeme",
  "codeden",
  "default",
  "login",
  "hello",
  "abc",
  "test",
  "guest",
  "root",
  "starwars",
  "whatever",
  "freedom",
  "mustang",
  "pokemon",
  "charlie",
  "correcthorsebatterystaple",
]);

/** Character runs a "sequence" password walks along (alphabet, digits, keyboard rows). */
const SEQUENCES = [
  "abcdefghijklmnopqrstuvwxyz",
  "0123456789",
  "qwertyuiopasdfghjklzxcvbnm",
  "qwertzuiopasdfghjklyxcvbnm",
  "azertyuiopqsdfghjklmwxcvbn",
  "1qaz2wsx3edc4rfv5tgb6yhn7ujm8ik9ol0p",
  "qazwsxedcrfvtgbyhnujmikolp",
  "1234567890qwertyuiopasdfghjklzxcvbnm",
];

/** True when `text` is one short unit repeated (`abcabcabc`, `passwordpassword`). */
function isRepeatedUnit(text: string): boolean {
  for (let size = 1; size <= text.length / 2; size++) {
    if (text.length % size !== 0) continue;
    if (text.slice(0, size).repeat(text.length / size) === text) return true;
  }
  return false;
}

/** True when `text` walks along one of the known sequences, forwards or backwards (wrapping). */
function isSequence(text: string): boolean {
  return SEQUENCES.some((seq) => {
    const looped = seq.repeat(Math.ceil(text.length / seq.length) + 2);
    const reversed = [...looped].reverse().join("");
    return looped.includes(text) || reversed.includes(text);
  });
}

/**
 * Why `password` can't be used for network access, in plain words, or null when it is fine.
 * Shared by the server (which enforces it) and the UI (which explains it as you type).
 */
export function passwordProblem(password: string): string | null {
  if (password.length < PASSWORD_MIN_LENGTH) {
    return `Use at least ${PASSWORD_MIN_LENGTH} characters (this one has ${password.length}).`;
  }
  if (password.length > PASSWORD_MAX_LENGTH) {
    return `Use at most ${PASSWORD_MAX_LENGTH} characters.`;
  }
  const lower = password.toLowerCase();
  const compact = lower.replace(/\s+/g, "");
  if (new Set(compact).size < 5 || isRepeatedUnit(compact)) {
    return "That repeats the same few characters. Try a few random words instead.";
  }
  if (isSequence(compact)) {
    return "That is a simple sequence. Try a few random words instead.";
  }
  const letters = lower.replace(/[^a-z]/g, "");
  const words = lower.split(/[^a-z]+/).filter(Boolean);
  const onlyCommon =
    letters.length > 0 &&
    (COMMON_WORDS.has(letters) ||
      isRepeatedUnitOf(letters, COMMON_WORDS) ||
      (words.length > 0 && words.every((w) => COMMON_WORDS.has(w))));
  if (onlyCommon) {
    return "That is too close to a very common password. Try a few random words instead.";
  }
  return null;
}

function isRepeatedUnitOf(text: string, units: ReadonlySet<string>): boolean {
  for (const unit of units) {
    if (text.length % unit.length === 0 && unit.repeat(text.length / unit.length) === text) {
      return true;
    }
  }
  return false;
}

/** Which kind of address the server answers on. `vpn` covers Tailscale's `100.64.0.0/10`. */
export const NetworkAddressKind = z.enum(["local", "lan", "vpn"]);
export type NetworkAddressKind = z.infer<typeof NetworkAddressKind>;

/** One address CodeDen can be opened on, with the URL a phone would scan. */
export const NetworkAddress = z.object({
  kind: NetworkAddressKind,
  /** Human label, e.g. "This computer", "Wi-Fi (192.168.1.20)", "Tailscale". */
  label: z.string(),
  /** The interface the address belongs to (`Wi-Fi`, `eth0`, `tailscale0`), or null for localhost. */
  interfaceName: z.string().nullable(),
  /** The bare host: `localhost` or an IPv4 address. */
  host: z.string(),
  /** `http://<host>:<port>`. */
  url: z.string(),
});
export type NetworkAddress = z.infer<typeof NetworkAddress>;

const WIRE_FIELD_CONFLICT = Symbol("wire-field-conflict");

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function resolveAliasedBoolean(
  record: Record<string, unknown>,
  primaryKey: string,
  aliasKey: string,
): unknown {
  const hasPrimary = record[primaryKey] !== undefined;
  const hasAlias = record[aliasKey] !== undefined;
  if (!hasPrimary && !hasAlias) return undefined;
  if (hasPrimary && hasAlias) {
    if (typeof record[primaryKey] !== "boolean" || typeof record[aliasKey] !== "boolean") {
      return WIRE_FIELD_CONFLICT;
    }
    return record[primaryKey] === record[aliasKey] ? record[primaryKey] : WIRE_FIELD_CONFLICT;
  }
  return hasPrimary ? record[primaryKey] : record[aliasKey];
}

function resolveAliasedNullableTimestamp(
  record: Record<string, unknown>,
  primaryKey: string,
  aliasKey: string,
): unknown {
  const hasPrimary = record[primaryKey] !== undefined;
  const hasAlias = record[aliasKey] !== undefined;
  if (!hasPrimary && !hasAlias) return null;
  if (hasPrimary && hasAlias) {
    return record[primaryKey] === record[aliasKey] ? record[primaryKey] : WIRE_FIELD_CONFLICT;
  }
  return hasPrimary ? record[primaryKey] : record[aliasKey];
}

function normalizeRemoteDeviceWire(value: unknown): unknown {
  if (!isPlainRecord(value)) return value;
  return {
    ...value,
    address: value.address === undefined ? null : value.address,
    boundHost: value.boundHost === null ? undefined : value.boundHost,
    scope: value.scope === null ? undefined : value.scope,
    platform: value.platform === null ? undefined : value.platform,
    lastSeenAt: resolveAliasedNullableTimestamp(value, "lastSeenAt", "last_seen_at"),
    current: resolveAliasedBoolean(value, "current", "is_current"),
  };
}

function normalizeNetworkStatusWire(value: unknown): unknown {
  if (!isPlainRecord(value)) return value;
  return {
    ...value,
    passwordSet: resolveAliasedBoolean(value, "passwordSet", "hasPassword"),
    passwordSetAt: value.passwordSetAt === undefined ? null : value.passwordSetAt,
  };
}

const RemoteDeviceShape = z.object({
  id: z.string(),
  label: z.string(),
  address: z.string().nullable(),
  boundHost: z.string().optional(),
  scope: z.string().min(1).optional(),
  platform: z.string().min(1).optional(),
  createdAt: Timestamp,
  lastSeenAt: Timestamp.nullable(),
  expiresAt: Timestamp,
  current: z.boolean(),
});

export const RemoteDevice = z.preprocess(normalizeRemoteDeviceWire, RemoteDeviceShape);
export type RemoteDevice = z.infer<typeof RemoteDevice>;

export const RevokeDeviceResponse = z.object({
  ok: z.literal(true),
  revoked: z.boolean(),
  id: z.string().min(1),
});
export type RevokeDeviceResponse = z.infer<typeof RevokeDeviceResponse>;

export const RevokeAllDevicesResponse = z.object({
  ok: z.literal(true),
});
export type RevokeAllDevicesResponse = z.infer<typeof RevokeAllDevicesResponse>;

export type RemoteDeviceKind = "mobile" | "ssh-attach" | "lan";

export function classifyRemoteDevice(device: RemoteDevice): RemoteDeviceKind {
  if (device.scope === "desktop:attach") return "ssh-attach";
  if (
    device.address === "tailscale-serve" ||
    device.platform ||
    device.scope?.startsWith("mobile:")
  ) {
    return "mobile";
  }
  return "lan";
}

const NetworkStatusShape = z.object({
  enabled: z.boolean(),
  passwordSet: z.boolean(),
  passwordSetAt: Timestamp.nullable(),
  listening: z.enum(["loopback", "network"]),
  port: z.int().nonnegative(),
  addresses: z.array(NetworkAddress),
  candidates: z.array(NetworkAddress),
  devices: z.array(RemoteDevice),
  remote: z.boolean(),
});

export const NetworkStatus = z.preprocess(normalizeNetworkStatusWire, NetworkStatusShape);
export type NetworkStatus = z.infer<typeof NetworkStatus>;

/**
 * `POST /api/network/password` (loopback only): set a password, or let the server generate a
 * passphrase. Either way every remote device is signed out.
 */
export const SetNetworkPasswordRequest = z.union([
  z.object({ password: z.string().min(1).max(PASSWORD_MAX_LENGTH) }),
  z.object({ generate: z.literal(true) }),
]);
export type SetNetworkPasswordRequest = z.infer<typeof SetNetworkPasswordRequest>;

/** Response to setting the password: the generated passphrase is returned once, never again. */
export const SetNetworkPasswordResponse = z.object({
  status: NetworkStatus,
  generated: z.string().nullable(),
});
export type SetNetworkPasswordResponse = z.infer<typeof SetNetworkPasswordResponse>;

/** `PUT /api/network` (loopback only): turn network access on or off. */
export const SetNetworkAccessRequest = z.object({ enabled: z.boolean() });
export type SetNetworkAccessRequest = z.infer<typeof SetNetworkAccessRequest>;

/** `GET /api/auth/status`: what the sign-in page needs to know (public). */
export const AuthStatus = z.object({
  /** The caller is not on this machine. */
  remote: z.boolean(),
  /** The caller has a valid session (remote) or install-token cookie (local). */
  signedIn: z.boolean(),
  networkEnabled: z.boolean(),
});
export type AuthStatus = z.infer<typeof AuthStatus>;

export const DeskEnvironment = z.object({
  ok: z.literal(true),
  schema: z.literal(1),
  environmentId: z.string().trim().min(1),
  instanceId: z.string().trim().min(1),
});

export const DeskSessionIdentity = z
  .object({
    authenticated: z.boolean().optional(),
    signedIn: z.boolean().optional(),
    mode: z
      .enum(["loopback", "ssh-attach", "tailscale", "encrypted-remote"])
      .optional(),
    remote: z.boolean().optional(),
    userId: z.string().trim().min(1).optional(),
    accountId: z.string().trim().min(1).optional(),
    deviceId: z.string().trim().min(1).optional(),
  })
  .refine((s) => s.authenticated !== undefined || s.signedIn !== undefined)
  .refine(
    (s) =>
      s.authenticated === false ||
      s.signedIn === false ||
      s.remote !== undefined ||
      s.mode !== undefined,
  );

export const MOBILE_SESSION_DAYS = 30;

export const MobileScope = z.enum([
  "mobile:standard",
  "mobile:readonly",
  "qa:node",
  "desktop:attach",
]);
export type MobileScope = z.infer<typeof MobileScope>;

export const IngressKind = z.enum(["local", "tailscale-remote", "ssh-attach"]);
export type IngressKind = z.infer<typeof IngressKind>;

export const TailscaleEnvironmentInfo = z.object({
  schema: z.literal(1),
  environmentId: z.string().min(1),
  serverVersion: z.string().min(1),
  tailscaleIngress: z.literal(true),
  /** Pinned `af` version, when `af tools resolve` has run on the host. */
  afVersion: z.string().min(1).max(64).optional(),
});
export type TailscaleEnvironmentInfo = z.infer<typeof TailscaleEnvironmentInfo>;

export const TailscaleServeState = z.enum([
  "disabled",
  "checking",
  "serve_ready",
  "pairing_open",
  "paired_active",
  "degraded",
]);
export type TailscaleServeState = z.infer<typeof TailscaleServeState>;

export const TailscaleActivePairing = z.object({
  pairId: z.string(),
  scope: MobileScope,
  expiresAt: Timestamp,
});
export type TailscaleActivePairing = z.infer<typeof TailscaleActivePairing>;

export const TailscaleStatus = z.object({
  featureEnabled: z.boolean(),
  state: TailscaleServeState,
  enabled: z.boolean(),
  magicDnsName: z.string().nullable(),
  servePort: z.int().min(1).max(65535),
  baseUrl: z.string().nullable(),
  tsIngressPort: z.int().nonnegative().nullable(),
  activePairing: TailscaleActivePairing.nullable().optional().default(null),
  activePairings: z.array(TailscaleActivePairing).optional(),
  pairedDeviceCount: z.int().nonnegative(),
  lastError: z
    .object({
      code: z.string(),
      message: z.string(),
    })
    .nullable(),
});
export type TailscaleStatus = z.infer<typeof TailscaleStatus>;

export const TailscaleEnableRequest = z.object({
  servePort: z.int().min(1).max(65535).optional(),
});
export type TailscaleEnableRequest = z.infer<typeof TailscaleEnableRequest>;

export const TailscalePairRequest = z.object({
  label: z.string().max(120).optional(),
  scope: MobileScope.default("mobile:standard"),
  projectIds: z.array(Id).optional(),
});
export type TailscalePairRequest = z.infer<typeof TailscalePairRequest>;

export const TailscalePairResponse = z.object({
  pairId: z.string(),
  code: z.string(),
  qrUri: z.string(),
  pairUri: z.string().min(1).optional(),
  verificationCode: z.string().min(1).optional(),
  verificationVersion: z.int().positive().optional(),
  scope: MobileScope,
  host: z.string(),
  expiresAt: Timestamp,
  nodeId: z.string().min(1).optional(),
});
export type TailscalePairResponse = z.infer<typeof TailscalePairResponse>;

export const PairExchangeRequest = z.object({
  code: z.string().min(1).max(256),
  deviceLabel: z.string().min(1).max(200),
  env: z.string().min(1).max(128),
  /** Optional biometric-bound device key (base64 X.509 SPKI, ECDSA P-256). */
  biometricPublicKey: z.string().min(1).max(512).optional(),
});
export type PairExchangeRequest = z.infer<typeof PairExchangeRequest>;

export const PairExchangeResponse = z.object({
  sessionId: z.string(),
  sessionToken: z.string(),
  scope: MobileScope,
  boundHost: z.string(),
  expiresAt: Timestamp,
  hostId: z.string(),
  serverVersion: z.string(),
});
export type PairExchangeResponse = z.infer<typeof PairExchangeResponse>;

/** Request to issue a short-lived single-use desktop attach device code (`POST /api/auth/device/issue`). */
export const DeviceIssueRequest = z
  .object({
    scope: z.literal("desktop:attach"),
  })
  .strict();
export type DeviceIssueRequest = z.infer<typeof DeviceIssueRequest>;

/** Short-lived desktop attach device code issued over local ingress. */
export const DeviceIssueResponse = z.object({
  code: z.string().min(1),
  instanceId: z.string().min(1),
  version: z.string().min(1),
  expiresAt: Timestamp,
});
export type DeviceIssueResponse = z.infer<typeof DeviceIssueResponse>;

/** Request to exchange a desktop attach code on ssh-attach ingress (`POST /api/auth/device/exchange`). */
export const DeviceExchangeRequest = z.object({
  code: z.string().min(1).max(256),
  deviceLabel: z.string().trim().min(1).max(200).optional(),
  instanceId: z.string().min(1).max(128).optional(),
});
export type DeviceExchangeRequest = z.infer<typeof DeviceExchangeRequest>;

/** Ephemeral `desktop:attach` session metadata returned when a device code exchange succeeds. */
export const DeviceExchangeResponse = z.object({
  sessionId: z.string().min(1),
  scope: z.literal("desktop:attach"),
  boundOrigin: z.string().min(1),
  expiresAt: Timestamp,
  instanceId: z.string().min(1),
  serverVersion: z.string().min(1),
});
export type DeviceExchangeResponse = z.infer<typeof DeviceExchangeResponse>;

export const WsTicketResponse = z.object({
  ticket: z.string(),
  expiresAt: Timestamp,
});
export type WsTicketResponse = z.infer<typeof WsTicketResponse>;

/** A stored remote session: only the SHA-256 hash of its token is kept. */
export const RemoteSessionRecord = z.object({
  id: z.string(),
  tokenHash: z.string().regex(/^[0-9a-f]{64}$/),
  label: z.string(),
  address: z.string().nullable(),
  createdAt: Timestamp,
  lastSeenAt: Timestamp,
  expiresAt: Timestamp,
  scope: MobileScope.optional(),
  boundHost: z.string().optional(),
  /** Base64 X.509 SPKI of the device's biometric-bound ECDSA P-256 key (set once). */
  biometricPublicKey: z.string().max(512).optional(),
});
export type RemoteSessionRecord = z.infer<typeof RemoteSessionRecord>;

/**
 * `<home>/remote-access.json` (mode 0600): the network switch, the password hash (scrypt,
 * salted; never the password) and the remote sessions. Kept out of `settings.json` so the
 * settings API can't switch network access on without the checks.
 */
export const RemoteAccessFile = z.object({
  schemaVersion: z.literal(1).default(1),
  enabled: z.boolean().default(false),
  password: z
    .object({
      /** `scrypt$<N>$<r>$<p>$<salt b64>$<hash b64>`. */
      hash: z.string().startsWith("scrypt$"),
      setAt: Timestamp,
    })
    .nullable()
    .default(null),
  sessions: z.array(RemoteSessionRecord).default([]),
});
export type RemoteAccessFile = z.infer<typeof RemoteAccessFile>;
