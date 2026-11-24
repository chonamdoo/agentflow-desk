import { createHash, randomBytes } from "node:crypto";
import {
  closeSync,
  constants,
  existsSync,
  fsyncSync,
  mkdirSync,
  openSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";

export type VcrMode = "replay" | "record";

export interface VcrRequest {
  readonly method: string;
  readonly url: string;
  readonly headers?: Readonly<Record<string, string>>;
  readonly body?: unknown;
}

export interface VcrResponse {
  readonly status: number;
  readonly headers?: Readonly<Record<string, string>>;
  readonly body: unknown;
}

export interface VcrEntry {
  readonly requestHash: string;
  readonly entryHash: string;
  readonly request: VcrRequest;
  readonly response: VcrResponse;
  readonly sequenceIndex: number;
}

export interface VcrCassetteDocument {
  readonly version: 1;
  readonly name: string;
  readonly entries: readonly VcrEntry[];
}

export interface VcrScrubOptions {
  readonly extraPatterns?: readonly RegExp[];
  readonly knownSecrets?: readonly string[];
}

export interface VcrCassetteOptions {
  readonly scrub?: VcrScrubOptions;
  readonly strictOrder?: boolean;
}

export interface VcrStats {
  readonly mode: VcrMode;
  readonly totalEntries: number;
  readonly replayedCount: number;
  readonly remainingCount: number;
  readonly paidNetworkCalls: number;
}

const REDACTED = "[REDACTED]";

const SENSITIVE_HEADER_KEYS = new Set([
  "authorization",
  "proxy-authorization",
  "x-api-key",
  "api-key",
  "x-auth-token",
  "cookie",
  "set-cookie",
]);

const SENSITIVE_FIELD_KEY_RE =
  /^(?:password|passwd|secret|authorization|client_?secret|api_?key|access_?token|refresh_?token|private_?key|auth_?token|token)$|(?:_secret|_token|_password|_api_key|_private_key)$/i;
const SENSITIVE_CAMEL_SUFFIX_RE = /(?:Secret|Token|Password|ApiKey|PrivateKey)$/;

const SENSITIVE_QUERY_PARAM_RE =
  /([?&](?:api_key|apikey|token|access_token|secret|client_secret|password|key|auth)=)([^&#]*)/gi;

const DEFAULT_SECRET_PATTERNS: readonly RegExp[] = [
  /-----BEGIN [A-Z0-9 ]+PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]+PRIVATE KEY-----/g,
  /\bBearer\s+[A-Za-z0-9._~+/=-]{12,}/gi,
  /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9_]{16,}\b/g,
  /\bgithub_pat_[A-Za-z0-9_]{20,}\b/g,
  /\bglpat-[A-Za-z0-9_-]{20,}\b/g,
  /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/g,
  /\bAIza[0-9A-Za-z_-]{35}\b/g,
  /\bsk-(?:proj-|ant-|live-|test-)?[A-Za-z0-9_-]{16,}\b/g,
  /\bxai-[A-Za-z0-9_-]{16,}\b/g,
  /\bAKIA[0-9A-Z]{16}\b/g,
  /\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b/g,
];

export class VcrCassetteMismatchError extends Error {
  readonly requestHash: string;
  readonly method: string;
  readonly url: string;
  readonly reason: string;

  constructor(params: { requestHash: string; method: string; url: string; reason: string }) {
    super(
      `VCR cassette mismatch (${params.reason}) for ${params.method} ${params.url} [${params.requestHash.slice(0, 12)}]`,
    );
    this.name = "VcrCassetteMismatchError";
    this.requestHash = params.requestHash;
    this.method = params.method;
    this.url = params.url;
    this.reason = params.reason;
  }
}

export function canonicalizeJson(value: unknown): string {
  const seen = new WeakSet<object>();
  const serialize = (node: unknown): string => {
    if (node === null) return "null";
    if (typeof node === "boolean" || typeof node === "number") {
      if (typeof node === "number" && !Number.isFinite(node)) {
        throw new Error("Non-finite number cannot be canonically serialized");
      }
      return JSON.stringify(node);
    }
    if (typeof node === "string") return JSON.stringify(node);
    if (typeof node === "undefined") return "null";
    if (typeof node !== "object") {
      throw new Error(`Unsupported value type in canonicalizeJson: ${typeof node}`);
    }
    if (seen.has(node)) {
      throw new Error("Circular reference detected in canonicalizeJson");
    }
    seen.add(node);
    try {
      if (Array.isArray(node)) {
        return `[${node.map((item) => serialize(item)).join(",")}]`;
      }
      const record = node as Record<string, unknown>;
      const keys = Object.keys(record)
        .filter((key) => record[key] !== undefined)
        .sort();
      const parts = keys.map((key) => `${JSON.stringify(key)}:${serialize(record[key])}`);
      return `{${parts.join(",")}}`;
    } finally {
      seen.delete(node);
    }
  };
  return serialize(value);
}

function scrubString(input: string, opts?: VcrScrubOptions): string {
  let out = input;
  const known = [...(opts?.knownSecrets ?? [])]
    .filter((secret) => secret.length > 0)
    .sort((a, b) => b.length - a.length);
  for (const secret of known) {
    out = out.split(secret).join(REDACTED);
  }
  out = out.replace(SENSITIVE_QUERY_PARAM_RE, `$1${REDACTED}`);
  const patterns = [...DEFAULT_SECRET_PATTERNS, ...(opts?.extraPatterns ?? [])];
  for (const pattern of patterns) {
    const flags = pattern.flags.includes("g") ? pattern.flags : `${pattern.flags}g`;
    const re = new RegExp(pattern.source, flags);
    out = out.replace(re, (match) =>
      match.toLowerCase().startsWith("bearer ") ? `Bearer ${REDACTED}` : REDACTED,
    );
  }
  return out;
}

export function scrubSecrets<T>(value: T, opts?: VcrScrubOptions): T {
  const visit = (node: unknown): unknown => {
    if (typeof node === "string") return scrubString(node, opts);
    if (node === null || typeof node !== "object") return node;
    if (Array.isArray(node)) return node.map((item) => visit(item));
    const out: Record<string, unknown> = {};
    for (const [key, entryVal] of Object.entries(node as Record<string, unknown>)) {
      if (entryVal === undefined) continue;
      if (
        (SENSITIVE_FIELD_KEY_RE.test(key) || SENSITIVE_CAMEL_SUFFIX_RE.test(key)) &&
        entryVal !== null
      ) {
        out[key] = REDACTED;
        continue;
      }
      out[key] = visit(entryVal);
    }
    return out;
  };
  return visit(value) as T;
}

function normalizeHeaders(
  headers: Readonly<Record<string, string>> | undefined,
  opts?: VcrScrubOptions,
): Record<string, string> {
  if (!headers) return {};
  const normalized: Record<string, string> = {};
  for (const key of Object.keys(headers).sort((a, b) =>
    a.toLowerCase().localeCompare(b.toLowerCase()),
  )) {
    const lower = key.trim().toLowerCase();
    const raw = headers[key];
    if (!lower || raw === undefined) continue;
    normalized[lower] = SENSITIVE_HEADER_KEYS.has(lower) ? REDACTED : scrubString(raw, opts);
  }
  return normalized;
}

function normalizeRequest(req: VcrRequest, opts?: VcrScrubOptions): VcrRequest {
  const method = req.method.trim().toUpperCase();
  const url = scrubString(req.url.trim(), opts);
  const headers = normalizeHeaders(req.headers, opts);
  return req.body === undefined
    ? { method, url, headers }
    : { method, url, headers, body: scrubSecrets(req.body, opts) };
}

function normalizeResponse(res: VcrResponse, opts?: VcrScrubOptions): VcrResponse {
  return {
    status: res.status,
    headers: normalizeHeaders(res.headers, opts),
    body: scrubSecrets(res.body, opts),
  };
}

export function hashVcrRequest(req: VcrRequest, opts?: VcrScrubOptions): string {
  const normalized = normalizeRequest(req, opts);
  const canonical = canonicalizeJson({
    method: normalized.method,
    url: normalized.url,
    headers: normalized.headers ?? {},
    body: normalized.body ?? null,
  });
  return createHash("sha256").update(canonical).digest("hex");
}

function hashVcrEntry(requestHash: string, response: VcrResponse, sequenceIndex: number): string {
  const canonical = canonicalizeJson({
    sequenceIndex,
    requestHash,
    status: response.status,
    headers: response.headers ?? {},
    body: response.body ?? null,
  });
  return createHash("sha256").update(canonical).digest("hex");
}

function containsAgentFlowSegment(pathStr: string): boolean {
  return pathStr
    .replaceAll("\\", "/")
    .split("/")
    .some((segment) => segment.toLowerCase() === ".agent-flow");
}

function resolveWithExistingRealpath(filePath: string): string {
  const abs = resolve(filePath);
  const pending: string[] = [];
  let probe = abs;
  while (!existsSync(probe)) {
    const parent = dirname(probe);
    if (parent === probe) break;
    pending.unshift(probe.slice(parent.length).replace(/^[/\\]+/, ""));
    probe = parent;
  }
  const realBase = existsSync(probe) ? realpathSync(probe) : probe;
  return pending.length > 0 ? join(realBase, ...pending) : realBase;
}

function assertNotLedgerPath(filePath: string): void {
  const resolved = resolve(filePath);
  const realTarget = resolveWithExistingRealpath(resolved);
  if (containsAgentFlowSegment(resolved) || containsAgentFlowSegment(realTarget)) {
    throw new Error(`Refusing to write VCR cassette inside .agent-flow/: ${filePath}`);
  }
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function parseEntry(raw: unknown, idx: number, scrub?: VcrScrubOptions): VcrEntry {
  if (!isPlainRecord(raw)) {
    throw new Error(`Invalid VCR cassette entry at index ${idx}: expected object`);
  }
  if (typeof raw.requestHash !== "string" || typeof raw.entryHash !== "string") {
    throw new Error(`Invalid VCR cassette entry at index ${idx}: missing hashes`);
  }
  if (!isPlainRecord(raw.request) || !isPlainRecord(raw.response)) {
    throw new Error(`Invalid VCR cassette entry at index ${idx}: missing request/response`);
  }
  if (typeof raw.request.method !== "string" || typeof raw.request.url !== "string") {
    throw new Error(`Invalid VCR cassette entry at index ${idx}: invalid request`);
  }
  if (typeof raw.response.status !== "number" || !Number.isInteger(raw.response.status)) {
    throw new Error(`Invalid VCR cassette entry at index ${idx}: invalid response status`);
  }
  if (typeof raw.sequenceIndex !== "number" || raw.sequenceIndex !== idx) {
    throw new VcrCassetteMismatchError({
      requestHash: raw.requestHash,
      method: raw.request.method,
      url: raw.request.url,
      reason: `corrupted_cassette_sequence_${idx}`,
    });
  }
  const req = raw.request as unknown as VcrRequest;
  const res = raw.response as unknown as VcrResponse;
  const normalizedReq = normalizeRequest(req, scrub);
  const expectedRequestHash = hashVcrRequest(normalizedReq, scrub);
  if (
    raw.requestHash !== expectedRequestHash ||
    canonicalizeJson(req) !== canonicalizeJson(normalizedReq)
  ) {
    throw new VcrCassetteMismatchError({
      requestHash: raw.requestHash,
      method: req.method,
      url: req.url,
      reason: `corrupted_cassette_request_${idx}`,
    });
  }
  const normalizedRes = normalizeResponse(res, scrub);
  const rawEntryHash = hashVcrEntry(expectedRequestHash, res, idx);
  const normalizedEntryHash = hashVcrEntry(expectedRequestHash, normalizedRes, idx);
  if (raw.entryHash !== rawEntryHash || raw.entryHash !== normalizedEntryHash) {
    throw new VcrCassetteMismatchError({
      requestHash: raw.requestHash,
      method: req.method,
      url: req.url,
      reason: `corrupted_cassette_response_${idx}`,
    });
  }
  return {
    requestHash: expectedRequestHash,
    entryHash: normalizedEntryHash,
    request: structuredClone(normalizedReq),
    response: structuredClone(normalizedRes),
    sequenceIndex: idx,
  };
}

export class VcrCassette {
  readonly mode: VcrMode;
  readonly name: string;
  private readonly scrubOpts?: VcrScrubOptions;
  private readonly strictOrder: boolean;
  private readonly entries: VcrEntry[];
  private readonly consumed = new Set<number>();
  private strictCursor = 0;
  private paidNetworkCalls = 0;

  private constructor(mode: VcrMode, name: string, entries: VcrEntry[], opts?: VcrCassetteOptions) {
    this.mode = mode;
    this.name = name;
    this.entries = entries;
    this.scrubOpts = opts?.scrub;
    this.strictOrder = opts?.strictOrder ?? false;
  }

  static createRecorder(name: string, opts?: VcrCassetteOptions): VcrCassette {
    if (!name.trim()) throw new Error("Cassette name must be non-empty");
    return new VcrCassette("record", name.trim(), [], opts);
  }

  static fromDocument(doc: unknown, opts?: VcrCassetteOptions): VcrCassette {
    if (!isPlainRecord(doc)) {
      throw new Error("Invalid VCR cassette document: expected object");
    }
    if (doc.version !== 1) {
      throw new Error(`Unsupported VCR cassette version: ${String(doc.version)}`);
    }
    if (typeof doc.name !== "string" || !doc.name.trim()) {
      throw new Error("VCR cassette name must be non-empty");
    }
    if (!Array.isArray(doc.entries)) {
      throw new Error("Invalid VCR cassette document: entries must be an array");
    }
    const validated = doc.entries.map((entry, idx) => parseEntry(entry, idx, opts?.scrub));
    return new VcrCassette("replay", doc.name, validated, opts);
  }

  static loadFromFile(filePath: string, opts?: VcrCassetteOptions): VcrCassette {
    const raw = readFileSync(filePath, "utf8");
    const parsed: unknown = JSON.parse(raw);
    return VcrCassette.fromDocument(parsed, opts);
  }

  record(req: VcrRequest, res: VcrResponse): VcrEntry {
    if (this.mode !== "record") {
      throw new Error("Cannot record into a replay-mode VCR cassette");
    }
    const cleanReq = normalizeRequest(req, this.scrubOpts);
    const cleanRes = normalizeResponse(res, this.scrubOpts);
    const requestHash = hashVcrRequest(cleanReq, this.scrubOpts);
    const sequenceIndex = this.entries.length;
    const entry: VcrEntry = {
      requestHash,
      entryHash: hashVcrEntry(requestHash, cleanRes, sequenceIndex),
      request: cleanReq,
      response: cleanRes,
      sequenceIndex,
    };
    this.entries.push(entry);
    return structuredClone(entry);
  }

  replay(req: VcrRequest): VcrResponse {
    if (this.mode !== "replay") {
      throw new Error("Cannot replay from a record-mode VCR cassette");
    }
    const normalized = normalizeRequest(req, this.scrubOpts);
    const requestHash = hashVcrRequest(normalized, this.scrubOpts);
    if (this.strictOrder) {
      const next = this.entries[this.strictCursor];
      if (!next) {
        throw new VcrCassetteMismatchError({
          requestHash,
          method: normalized.method,
          url: normalized.url,
          reason: "cassette_exhausted",
        });
      }
      if (next.requestHash !== requestHash) {
        throw new VcrCassetteMismatchError({
          requestHash,
          method: normalized.method,
          url: normalized.url,
          reason: `strict_order_mismatch_at_${this.strictCursor}`,
        });
      }
      this.consumed.add(this.strictCursor);
      this.strictCursor += 1;
      return structuredClone(next.response);
    }

    let matchedAny = false;
    for (let i = 0; i < this.entries.length; i += 1) {
      const candidate = this.entries[i];
      if (!candidate || candidate.requestHash !== requestHash) continue;
      matchedAny = true;
      if (this.consumed.has(i)) continue;
      this.consumed.add(i);
      return structuredClone(candidate.response);
    }

    throw new VcrCassetteMismatchError({
      requestHash,
      method: normalized.method,
      url: normalized.url,
      reason: matchedAny ? "matching_entries_exhausted" : "no_matching_entry",
    });
  }

  async recordOrReplay(
    req: VcrRequest,
    liveFetch: (req: VcrRequest) => Promise<VcrResponse>,
  ): Promise<VcrResponse> {
    if (this.mode === "replay") {
      return this.replay(req);
    }
    this.paidNetworkCalls += 1;
    const response = await liveFetch(req);
    const entry = this.record(req, response);
    return structuredClone(entry.response);
  }

  toDocument(): VcrCassetteDocument {
    return {
      version: 1,
      name: this.name,
      entries: structuredClone(this.entries),
    };
  }

  saveToFile(filePath: string): void {
    assertNotLedgerPath(filePath);
    const resolved = resolve(filePath);
    mkdirSync(dirname(resolved), { recursive: true });
    assertNotLedgerPath(resolved);
    const tmp = `${resolved}.${process.pid}.${randomBytes(6).toString("hex")}.tmp`;
    const serialized = `${JSON.stringify(this.toDocument(), null, 2)}\n`;
    const flags =
      constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0);
    let fd: number | null = null;
    try {
      fd = openSync(tmp, flags, 0o600);
      writeFileSync(fd, serialized, "utf8");
      fsyncSync(fd);
      closeSync(fd);
      fd = null;
      renameSync(tmp, resolved);
    } catch (error) {
      if (fd !== null) {
        try {
          closeSync(fd);
        } catch {}
      }
      rmSync(tmp, { force: true });
      throw error;
    }
  }

  assertExhausted(): void {
    if (this.consumed.size !== this.entries.length) {
      throw new Error(
        `VCR cassette "${this.name}" has ${this.entries.length - this.consumed.size} unplayed entries`,
      );
    }
  }

  get stats(): VcrStats {
    return {
      mode: this.mode,
      totalEntries: this.entries.length,
      replayedCount: this.consumed.size,
      remainingCount: Math.max(0, this.entries.length - this.consumed.size),
      paidNetworkCalls: this.paidNetworkCalls,
    };
  }
}
