import type { ExtensionCapability } from "@codeden/contracts";

export type EnvelopeKind = "extension" | "subscription";
export type EnvelopeValidateErrorCode = "invalid_envelope" | "unsupported";

export class EnvelopeValidateError extends Error {
  readonly code: EnvelopeValidateErrorCode;

  constructor(code: EnvelopeValidateErrorCode, message: string) {
    super(message);
    this.name = "EnvelopeValidateError";
    this.code = code;
  }
}

export const SUBSCRIPTION_SOURCES = [
  "webhook",
  "mcp_event",
  "email",
  "channel",
  "watch",
  "schedule",
  "manual",
] as const;

export type SubscriptionEnvelopeSource = (typeof SUBSCRIPTION_SOURCES)[number];
export type SubscriptionEnvelopeTrust = "trusted" | "untrusted";

export interface NormalizedExtensionEnvelope {
  ok: true;
  kind: "extension";
  schema: 1;
  id: "ext-mcp-tasks" | "ext-mcp-skills" | "ext-mcp-files";
  capability: ExtensionCapability;
  entry: string;
  shims: string[];
  metadata: Record<string, unknown>;
}

export interface NormalizedSubscriptionEnvelope {
  ok: true;
  kind: "subscription";
  source: SubscriptionEnvelopeSource;
  trust: SubscriptionEnvelopeTrust;
  taint: 0 | 1;
  authorityCeiling: 0 | 1 | 2 | 3;
}

const EXTENSION_CAPABILITY_BY_ID: Record<NormalizedExtensionEnvelope["id"], ExtensionCapability> = {
  "ext-mcp-tasks": "io.modelcontextprotocol/tasks",
  "ext-mcp-skills": "io.modelcontextprotocol/skills",
  "ext-mcp-files": "io.modelcontextprotocol/files",
};

const VALID_EXTENSION_KEYS = new Set([
  "schema",
  "id",
  "capability",
  "entry",
  "shims",
  "metadata",
  "trust",
]);

const VALID_SOURCES: ReadonlySet<string> = new Set(SUBSCRIPTION_SOURCES);

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

function asPlainObject(input: unknown, context: string): Record<string, unknown> {
  if (!input || typeof input !== "object" || Array.isArray(input)) {
    throw new EnvelopeValidateError("invalid_envelope", `${context} must be a json object`);
  }
  return input as Record<string, unknown>;
}

export function validateExtensionEnvelope(input: unknown): NormalizedExtensionEnvelope {
  const root = asPlainObject(input, "extension envelope");
  for (const key of Object.keys(root)) {
    if (!VALID_EXTENSION_KEYS.has(key)) {
      throw new EnvelopeValidateError(
        "invalid_envelope",
        `unexpected extension envelope key '${key}'`,
      );
    }
  }

  if (root.trust !== undefined) {
    if (typeof root.trust !== "string") {
      throw new EnvelopeValidateError("invalid_envelope", "extension 'trust' must be a string");
    }
    if (root.trust !== "trusted") {
      throw new EnvelopeValidateError(
        "unsupported",
        `extension envelope trust '${root.trust}' is unsupported`,
      );
    }
  }

  if (typeof root.schema !== "number" || !Number.isSafeInteger(root.schema) || root.schema < 0) {
    throw new EnvelopeValidateError("invalid_envelope", "extension 'schema' must be an integer");
  }
  if (root.schema !== 1) {
    throw new EnvelopeValidateError(
      "unsupported",
      `unsupported extension schema '${root.schema}', expected 1`,
    );
  }

  if (typeof root.id !== "string" || root.id.length === 0) {
    throw new EnvelopeValidateError(
      "invalid_envelope",
      "extension envelope missing non-empty string 'id'",
    );
  }
  const expectedCap =
    EXTENSION_CAPABILITY_BY_ID[root.id as keyof typeof EXTENSION_CAPABILITY_BY_ID];
  if (!expectedCap) {
    throw new EnvelopeValidateError("unsupported", `unsupported extension id '${root.id}'`);
  }

  if (typeof root.capability !== "string" || root.capability.length === 0) {
    throw new EnvelopeValidateError(
      "invalid_envelope",
      "extension envelope missing non-empty string 'capability'",
    );
  }
  if (root.capability !== expectedCap) {
    throw new EnvelopeValidateError(
      "unsupported",
      `extension '${root.id}' capability '${root.capability}' does not match '${expectedCap}'`,
    );
  }

  if (typeof root.entry !== "string") {
    throw new EnvelopeValidateError(
      "invalid_envelope",
      "extension envelope missing string 'entry'",
    );
  }
  const entry = root.entry;
  if (
    entry.length === 0 ||
    Buffer.byteLength(entry, "utf8") > 256 ||
    hasControlChars(entry) ||
    entry.startsWith("/") ||
    entry.includes("\\") ||
    entry.includes("://") ||
    entry.split("/").some((seg) => seg === "..")
  ) {
    throw new EnvelopeValidateError("invalid_envelope", `invalid extension entry path '${entry}'`);
  }

  if (!Array.isArray(root.shims) || root.shims.length === 0) {
    throw new EnvelopeValidateError(
      "invalid_envelope",
      "extension 'shims' must be non-empty array",
    );
  }
  const seenShims = new Set<string>();
  const shims: string[] = [];
  for (const item of root.shims) {
    if (typeof item !== "string" || item.length === 0 || hasControlChars(item)) {
      throw new EnvelopeValidateError(
        "invalid_envelope",
        "extension shim id must be a non-empty string",
      );
    }
    if (seenShims.has(item)) {
      throw new EnvelopeValidateError("invalid_envelope", `duplicate shim id '${item}'`);
    }
    seenShims.add(item);
    shims.push(item);
  }

  let metadata: Record<string, unknown> = {};
  if (root.metadata !== undefined) {
    metadata = asPlainObject(root.metadata, "extension 'metadata'");
  }

  return {
    ok: true,
    kind: "extension",
    schema: 1,
    id: root.id as NormalizedExtensionEnvelope["id"],
    capability: expectedCap,
    entry,
    shims,
    metadata,
  };
}

export function validateSubscriptionEnvelope(input: unknown): NormalizedSubscriptionEnvelope {
  const root = asPlainObject(input, "subscription envelope");

  if (typeof root.source !== "string" || root.source.length === 0) {
    throw new EnvelopeValidateError(
      "invalid_envelope",
      "subscription envelope missing string 'source'",
    );
  }
  if (!VALID_SOURCES.has(root.source)) {
    throw new EnvelopeValidateError(
      "unsupported",
      `unsupported subscription source '${root.source}'`,
    );
  }
  const source = root.source as SubscriptionEnvelopeSource;

  if (root.trust !== "trusted" && root.trust !== "untrusted") {
    throw new EnvelopeValidateError(
      "invalid_envelope",
      `invalid subscription trust '${String(root.trust)}'`,
    );
  }
  const trust: SubscriptionEnvelopeTrust = root.trust;
  if (source === "email" && trust === "trusted") {
    throw new EnvelopeValidateError(
      "invalid_envelope",
      "email subscription trust must be 'untrusted'",
    );
  }

  let inputTaint: 0 | 1 = 0;
  if (root.taint !== undefined) {
    if (typeof root.taint !== "number" || (root.taint !== 0 && root.taint !== 1)) {
      throw new EnvelopeValidateError("invalid_envelope", "subscription 'taint' must be 0 or 1");
    }
    inputTaint = root.taint === 1 ? 1 : 0;
  }

  const hasCamelCeiling =
    Object.hasOwn(root, "authorityCeiling") && root.authorityCeiling !== undefined;
  const hasSnakeCeiling =
    Object.hasOwn(root, "authority_ceiling") && root.authority_ceiling !== undefined;
  if (hasCamelCeiling && hasSnakeCeiling) {
    throw new EnvelopeValidateError(
      "invalid_envelope",
      "conflicting duplicate keys 'authorityCeiling' and 'authority_ceiling'",
    );
  }
  const hasCeiling = hasCamelCeiling || hasSnakeCeiling;
  const rawCeiling = hasCamelCeiling ? root.authorityCeiling : root.authority_ceiling;
  let inputCeiling = 1;
  if (hasCeiling) {
    if (
      typeof rawCeiling !== "number" ||
      !Number.isSafeInteger(rawCeiling) ||
      rawCeiling < 0 ||
      rawCeiling > 3
    ) {
      throw new EnvelopeValidateError("invalid_envelope", "authorityCeiling must be integer 0..=3");
    }
    inputCeiling = rawCeiling === 0 ? 0 : rawCeiling;
  }

  const taint: 0 | 1 =
    inputTaint === 1 ||
    trust === "untrusted" ||
    source === "watch" ||
    source === "email" ||
    source === "webhook"
      ? 1
      : 0;
  const authorityCeiling = (taint === 1 ? Math.min(inputCeiling, 1) : inputCeiling) as
    | 0
    | 1
    | 2
    | 3;

  return {
    ok: true,
    kind: "subscription",
    source,
    trust,
    taint,
    authorityCeiling,
  };
}

export function validateEnvelope(
  kind: EnvelopeKind,
  input: unknown,
): NormalizedExtensionEnvelope | NormalizedSubscriptionEnvelope {
  if (kind === "extension") return validateExtensionEnvelope(input);
  if (kind === "subscription") return validateSubscriptionEnvelope(input);
  throw new EnvelopeValidateError("unsupported", `unsupported envelope kind '${String(kind)}'`);
}
