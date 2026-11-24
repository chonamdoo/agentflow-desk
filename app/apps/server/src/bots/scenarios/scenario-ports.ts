import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { P45ActionClass } from "../../../../../packages/contracts/src/p45-scenarios";

export function sha256Hex(input: Buffer | Uint8Array | string): string {
  return createHash("sha256").update(input).digest("hex");
}

function normalizeCanonicalValue(value: unknown): unknown {
  if (typeof value === "string") {
    return value.normalize("NFC");
  }
  if (Array.isArray(value)) {
    return value.map((item) => normalizeCanonicalValue(item));
  }
  if (value !== null && typeof value === "object") {
    const obj = value as Record<string, unknown>;
    const sorted: Record<string, unknown> = {};
    for (const key of Object.keys(obj).sort()) {
      const entry = obj[key];
      if (entry !== undefined) {
        sorted[key.normalize("NFC")] = normalizeCanonicalValue(entry);
      }
    }
    return sorted;
  }
  return value;
}

export function canonicalJson(value: unknown): string {
  return JSON.stringify(normalizeCanonicalValue(value));
}

export function truncateUtf8Safe(text: string, maxBytes: number): string {
  if (maxBytes <= 0) return "";
  if (Buffer.byteLength(text, "utf8") <= maxBytes) return text;
  let bytes = 0;
  let end = 0;
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i);
    if (cp === undefined) break;
    const chLen = cp > 0xffff ? 2 : 1;
    const chBytes = cp <= 0x7f ? 1 : cp <= 0x7ff ? 2 : cp <= 0xffff ? 3 : 4;
    if (bytes + chBytes > maxBytes) break;
    bytes += chBytes;
    end = i + chLen;
    i += chLen;
  }
  return text.slice(0, end);
}

const P45_SECRET_PATTERNS: ReadonlyArray<{ readonly kind: string; readonly re: RegExp }> = [
  { kind: "pem_private_key", re: /-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY-----/i },
  {
    kind: "github_token",
    re: /(?<![A-Za-z0-9_-])(?:gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{20,})(?![A-Za-z0-9_-])/,
  },
  {
    kind: "provider_sk_token",
    re: /(?<![A-Za-z0-9_-])(?:(?:sk|rk)[-_](?:proj[-_]|ant[-_]|live[-_]|test[-_])?[A-Za-z0-9_-]{16,}|xai-[A-Za-z0-9_-]{16,}|glpat-[A-Za-z0-9_-]{16,}|npm_[A-Za-z0-9]{20,})(?![A-Za-z0-9_-])/,
  },
  {
    kind: "aws_key",
    re: /(?<![A-Za-z0-9_-])(?:AKIA|ASIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}(?![A-Za-z0-9_-])/,
  },
  {
    kind: "channel_token",
    re: /(?<![A-Za-z0-9_-])(?:xox[baprs]-[A-Za-z0-9-]{10,}|cdc_[A-Za-z0-9_-]{16,}|whsec_[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{35})(?![A-Za-z0-9_-])/,
  },
  {
    kind: "jwt_token",
    re: /(?<![A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?![A-Za-z0-9_-])/,
  },
  { kind: "auth_header", re: /\b(?:Bearer|Basic|Token)\s+[A-Za-z0-9._~+/=-]{8,}/i },
  { kind: "url_credentials", re: /\b[a-z][a-z0-9+.-]{1,15}:\/\/[^/\s:@]{1,128}:[^/\s@]{1,}@/i },
  {
    kind: "secret_assignment",
    re: /(?:["']?)(?<![A-Za-z0-9_-])[a-z0-9_-]{0,40}(?:api[_-]?key|secret[_-]?access[_-]?key|access[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|client[_-]?secret|secret[_-]?key|private[_-]?key|password|passwd|pwd)(?:["']?)\s*[:=]\s*(?!\[REDACTED\])(?:"[^"\r\n]{4,}"|'[^'\r\n]{4,}'|[^\s"',;&}\])]{4,})/i,
  },
];

export interface SecretScanHit {
  readonly kind: string;
  readonly offset: number;
  readonly length: number;
}

export interface SecretScanPort {
  scan(text: string): { readonly clean: boolean; readonly hits: readonly SecretScanHit[] };
  redact?(text: string): { readonly redacted: string; readonly hitCount: number };
}

export function redactP45Secrets(text: string): {
  readonly redacted: string;
  readonly hitCount: number;
} {
  let out = text;
  let hitCount = 0;
  for (const { kind, re } of P45_SECRET_PATTERNS) {
    const flags = re.flags.includes("g") ? re.flags : `${re.flags}g`;
    const globalRe = new RegExp(re.source, flags);
    if (kind === "pem_private_key") {
      out = out.replace(
        /-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]{0,40}PRIVATE KEY-----|$)/gi,
        () => {
          hitCount += 1;
          return "[REDACTED_SECRET]";
        },
      );
      continue;
    }
    out = out.replace(globalRe, () => {
      hitCount += 1;
      return "[REDACTED_SECRET]";
    });
  }
  return { redacted: out, hitCount };
}

export const defaultP45SecretScanner: SecretScanPort = {
  scan(text: string) {
    const hits: SecretScanHit[] = [];
    for (const { kind, re } of P45_SECRET_PATTERNS) {
      const m = re.exec(text);
      if (m) {
        hits.push({ kind, offset: m.index, length: m[0].length });
      }
    }
    return { clean: hits.length === 0, hits };
  },
  redact(text: string) {
    return redactP45Secrets(text);
  },
};

export interface ApprovalsPort {
  consume(req: {
    readonly approvalId: string;
    readonly ownerId: string;
    readonly botId: string;
    readonly runId: string;
    readonly actionClass: P45ActionClass;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
    readonly nowMs: number;
  }): { readonly ok: true } | { readonly ok: false; readonly code: string };
}

export interface PolicyDecisionRequest {
  readonly botId: string;
  readonly runId: string;
  readonly actionClass: P45ActionClass;
  readonly target: string;
  readonly payloadSha256: string;
  readonly taint: 0 | 1;
  readonly policyEpoch: number;
}

export type PolicyDecisionResult =
  | { readonly verdict: "allow"; readonly policyEpoch: number }
  | { readonly verdict: "ask"; readonly policyEpoch: number; readonly reason: string }
  | { readonly verdict: "deny"; readonly policyEpoch: number; readonly reason: string };

export interface PolicyPort {
  decide(req: PolicyDecisionRequest): PolicyDecisionResult;
}

export interface JailSpawnRequest {
  readonly file: string;
  readonly scriptBytes: Buffer;
  readonly scriptSha256: string;
  readonly argv: readonly string[];
  readonly env: Readonly<Record<string, string>>;
  readonly cwd: string;
  readonly networkAccess: "none";
  readonly timeoutMs: number;
  readonly maxOutputBytes: number;
}

export interface JailSpawnResult {
  readonly exitCode: number | null;
  readonly stdoutRef: string;
  readonly closed: boolean;
  readonly timedOut: boolean;
}

export interface JailSpawnPort {
  run(req: JailSpawnRequest): Promise<JailSpawnResult> | JailSpawnResult;
}

export interface EstopPort {
  isEstopped(): boolean;
}

export interface ClockPort {
  nowMs(): number;
}

export interface BotProvisionRequest {
  readonly ownerId: string;
  readonly packSha256: string;
  readonly idempotencyKey: string;
  readonly autonomyLevel: 0;
  readonly providerBinding: null;
  readonly enabledCapabilities: readonly [];
  readonly routinesPaused: true;
  readonly scriptsInert: true;
}

export interface BotProvisionPort {
  provisionFromPack(req: BotProvisionRequest): {
    readonly botId: string;
    readonly replayed: boolean;
  };
  listConnectorSlots(
    ownerId: string,
  ): ReadonlyArray<{ readonly slot: string; readonly credentialed: boolean }>;
}

export interface SkillTreeFileReadResult {
  readonly ok: true;
  readonly bytes: Buffer;
  readonly sha256: string;
}

export interface SkillTreeFileReadError {
  readonly ok: false;
  readonly code: "not_found" | "symlink" | "outside_root" | "not_file" | "io_error";
}

export interface SkillTreeFsPort {
  resolveSkillRoot(botId: string, skillId: string): string | null;
  verifyTree(
    skillRoot: string,
    expectedTreeSha256: string,
    expectedFiles: ReadonlyArray<{
      readonly relPath: string;
      readonly role: string;
      readonly sha256: string;
      readonly bytes: number;
    }>,
  ): { readonly ok: true } | { readonly ok: false; readonly reason: string };
  readFileNoFollow(
    skillRoot: string,
    relPath: string,
    maxBytes: number,
  ): SkillTreeFileReadResult | SkillTreeFileReadError;
}

export interface BlobSpillPort {
  put(content: string): string;
}

let p45SavepointSeq = 0;

export function runInP45SavepointTx<T>(db: DatabaseSync, fn: () => T): T {
  if (!db.isTransaction) {
    db.exec("BEGIN IMMEDIATE;");
    try {
      const result = fn();
      db.exec("COMMIT;");
      return result;
    } catch (err) {
      if (db.isTransaction) {
        try {
          db.exec("ROLLBACK;");
        } catch {}
      }
      throw err;
    }
  }
  p45SavepointSeq += 1;
  const sp = `p45_${p45SavepointSeq}`;
  db.exec(`SAVEPOINT ${sp};`);
  try {
    const result = fn();
    db.exec(`RELEASE SAVEPOINT ${sp};`);
    return result;
  } catch (err) {
    try {
      db.exec(`ROLLBACK TO SAVEPOINT ${sp};`);
      db.exec(`RELEASE SAVEPOINT ${sp};`);
    } catch {}
    throw err;
  }
}

export type P45VitestFaultKind =
  | "disableDiscoveryTrim"
  | "disableActivationGate"
  | "disableTreePinVerify"
  | "disableScriptApprovalGate"
  | "disableActivationBudget"
  | "disableStdioMcpReject"
  | "disableInstallApproval";

const P45_VITEST_FAULT_SYM = Symbol("afdesk.p45.vitestFaults");

interface P45FaultCarrier {
  [P45_VITEST_FAULT_SYM]?: Set<P45VitestFaultKind>;
}

export function attachVitestFault(target: object, fault: P45VitestFaultKind): void {
  if (process.env.VITEST !== "true") {
    throw new Error("E_FAULT_HARNESS_OUTSIDE_VITEST");
  }
  const carrier = target as P45FaultCarrier;
  let set = carrier[P45_VITEST_FAULT_SYM];
  if (!set) {
    set = new Set<P45VitestFaultKind>();
    Object.defineProperty(carrier, P45_VITEST_FAULT_SYM, {
      value: set,
      enumerable: false,
      configurable: true,
      writable: true,
    });
  }
  set.add(fault);
}

export function clearVitestFaults(target: object): void {
  const carrier = target as P45FaultCarrier;
  if (P45_VITEST_FAULT_SYM in carrier) {
    delete carrier[P45_VITEST_FAULT_SYM];
  }
}

export function hasVitestFault(target: object, fault: P45VitestFaultKind): boolean {
  if (process.env.VITEST !== "true") return false;
  return (target as P45FaultCarrier)[P45_VITEST_FAULT_SYM]?.has(fault) === true;
}
