import type { P45ActionClass } from "../../../../../packages/contracts/src/p45-scenarios";
import {
  P45_SKILL_LIMITS,
  PROGRESSIVE_SKILL_META_TOOLS,
  type ProgressiveSkillMetaTool,
  type SkillStage1DiscoveryView,
  type SkillStage2ActivateResult,
  type SkillStage3ReferenceResult,
  type SkillStage3ScriptResult,
} from "../../../../../packages/contracts/src/p45-skills";
import {
  type ApprovalsPort,
  type BlobSpillPort,
  type ClockPort,
  canonicalJson,
  defaultP45SecretScanner,
  type EstopPort,
  hasVitestFault,
  type JailSpawnPort,
  type PolicyPort,
  redactP45Secrets,
  type SecretScanPort,
  type SkillTreeFsPort,
  sha256Hex,
  truncateUtf8Safe,
} from "./scenario-ports";
import type { BotSkillCatalogRecord, SkillCatalogStore } from "./skill-catalog-store";
import { assertPlainUtf8Text, parseSkillMarkdown, stripHiddenUnicode } from "./skill-frontmatter";
import { assertNonRepoScratchCwd, normalizeSkillRelPath } from "./skill-tree-verify";

export interface StaticSkillMetaToolDescriptor {
  readonly name: ProgressiveSkillMetaTool;
  readonly description: string;
  readonly parameters: Readonly<Record<string, unknown>>;
}

function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === "object") {
    Object.freeze(value);
    for (const key of Object.keys(value as Record<string, unknown>)) {
      deepFreeze((value as Record<string, unknown>)[key]);
    }
  }
  return value;
}

const STATIC_META_TOOLS: readonly StaticSkillMetaToolDescriptor[] = deepFreeze([
  {
    name: "skill_search" as const,
    description: "Search owner-pinned skill catalog metadata without loading instructions",
    parameters: {
      type: "object",
      properties: {
        query: { type: "string", maxLength: 128 },
        limit: { type: "integer", minimum: 1, maximum: 24 },
      },
      required: ["query"],
      additionalProperties: false,
    },
  },
  {
    name: "skill_activate" as const,
    description: "Load verified SKILL.md instructions for one pinned skill as a tool output",
    parameters: {
      type: "object",
      properties: { skillId: { type: "string", maxLength: 64 } },
      required: ["skillId"],
      additionalProperties: false,
    },
  },
  {
    name: "skill_read_reference" as const,
    description: "Lazily read a pinned references document for an already-activated skill",
    parameters: {
      type: "object",
      properties: {
        skillId: { type: "string", maxLength: 64 },
        relPath: { type: "string", maxLength: 256 },
      },
      required: ["skillId", "relPath"],
      additionalProperties: false,
    },
  },
  {
    name: "skill_run_script" as const,
    description:
      "Execute an owner-approved pinned scripts file inside the jailed non-repo scratch directory",
    parameters: {
      type: "object",
      properties: {
        skillId: { type: "string", maxLength: 64 },
        relPath: { type: "string", maxLength: 256 },
        args: { type: "object", additionalProperties: { type: "string" } },
      },
      required: ["skillId", "relPath"],
      additionalProperties: false,
    },
  },
]);

export interface SkillSearchMatch {
  readonly skillId: string;
  readonly name: string;
  readonly description: string;
  readonly triggers: readonly string[];
  readonly score: number;
}

export interface ProgressiveSkillLoaderOptions {
  readonly store: SkillCatalogStore;
  readonly fs: SkillTreeFsPort;
  readonly estop: EstopPort;
  readonly policy: PolicyPort;
  readonly approvals: ApprovalsPort;
  readonly jail: JailSpawnPort;
  readonly clock: ClockPort;
  readonly scratchRoot: string;
  readonly scriptActionClass?: "write_scoped" | "write_external" | "destructive";
  readonly secretScanner?: SecretScanPort;
  readonly blobSpill?: BlobSpillPort;
  readonly activationBudgetBytes?: number;
}

const SCRIPT_ARG_KEY_RE = /^[A-Za-z][A-Za-z0-9_]{0,31}$/;
const ALLOWED_SCRIPT_ACTION_CLASSES = new Set<P45ActionClass>([
  "write_scoped",
  "write_external",
  "destructive",
]);

function sanitizeDiscoveryField(raw: string, scanner: SecretScanPort): string {
  const stripped = stripHiddenUnicode(raw)
    .cleaned.replace(/[\r\n\t]+/g, " ")
    .trim();
  const scan = scanner.scan(stripped);
  if (scan.clean) return stripped;
  const redacted = scanner.redact
    ? scanner.redact(stripped).redacted
    : redactP45Secrets(stripped).redacted;
  return scanner.scan(redacted).clean ? redacted : "[REDACTED_SECRET]";
}

function formatDiscoveryEntryLine(
  record: BotSkillCatalogRecord,
  scanner: SecretScanPort,
): {
  readonly line: string;
  readonly name: string;
  readonly description: string;
  readonly triggers: string[];
} {
  const name = sanitizeDiscoveryField(record.name, scanner);
  const description = sanitizeDiscoveryField(record.description, scanner);
  const triggers = record.triggers.map((t) => sanitizeDiscoveryField(t, scanner));
  const triggerPart = triggers.length > 0 ? ` [triggers: ${triggers.join(", ")}]` : "";
  return {
    line: `- ${record.skillId} (${name}): ${description}${triggerPart}`,
    name,
    description,
    triggers,
  };
}

export function computeScriptApprovalPayloadSha256(input: {
  readonly botId: string;
  readonly skillId: string;
  readonly relPath: string;
  readonly treeSha256: string;
  readonly scriptSha256: string;
}): string {
  return sha256Hex(
    canonicalJson([
      "skill_script_approve",
      input.botId,
      input.skillId,
      input.relPath,
      input.treeSha256,
      input.scriptSha256,
    ]),
  );
}

export class ProgressiveSkillLoader {
  private readonly store: SkillCatalogStore;
  private readonly fs: SkillTreeFsPort;
  private readonly estop: EstopPort;
  private readonly policy: PolicyPort;
  private readonly approvals: ApprovalsPort;
  private readonly jail: JailSpawnPort;
  private readonly clock: ClockPort;
  private readonly scratchRoot: string;
  private readonly scriptActionClass: "write_scoped" | "write_external" | "destructive";
  private readonly secretScanner: SecretScanPort;
  private readonly blobSpill?: BlobSpillPort;
  private readonly activationBudgetBytes: number;

  constructor(opts: ProgressiveSkillLoaderOptions) {
    const budget = opts.activationBudgetBytes ?? P45_SKILL_LIMITS.defaultActivationBudgetBytes;
    if (
      !Number.isInteger(budget) ||
      budget < 1 ||
      budget > P45_SKILL_LIMITS.maxActivationBudgetBytes
    ) {
      throw new Error(
        `activationBudgetBytes must be between 1 and ${P45_SKILL_LIMITS.maxActivationBudgetBytes}`,
      );
    }
    const cleanScratch = opts.scratchRoot.trim();
    if (cleanScratch.length === 0) {
      throw new Error("scratchRoot must be a non-empty path");
    }
    const actionClass = opts.scriptActionClass ?? "write_scoped";
    if (!ALLOWED_SCRIPT_ACTION_CLASSES.has(actionClass)) {
      throw new Error(`Invalid scriptActionClass '${actionClass}'`);
    }
    this.store = opts.store;
    this.fs = opts.fs;
    this.estop = opts.estop;
    this.policy = opts.policy;
    this.approvals = opts.approvals;
    this.jail = opts.jail;
    this.clock = opts.clock;
    this.scratchRoot = cleanScratch;
    this.scriptActionClass = actionClass;
    this.secretScanner = opts.secretScanner ?? defaultP45SecretScanner;
    this.blobSpill = opts.blobSpill;
    this.activationBudgetBytes = budget;
  }

  getStaticMetaTools(): readonly StaticSkillMetaToolDescriptor[] {
    return STATIC_META_TOOLS;
  }

  getStaticMetaToolNames(): readonly ProgressiveSkillMetaTool[] {
    return PROGRESSIVE_SKILL_META_TOOLS;
  }

  buildDiscoveryIndex(botId: string): SkillStage1DiscoveryView {
    const allSkills = this.store.listSkillsForBot(botId);
    const disableTrim = hasVitestFault(this, "disableDiscoveryTrim");
    const header = "<skill_catalog_index>\n";
    const footer = "\n</skill_catalog_index>";
    const truncReserve = "\n[truncated: call skill_search for remaining skills]";
    const overheadBytes = Buffer.byteLength(header + footer + truncReserve, "utf8");
    const maxBytes = P45_SKILL_LIMITS.maxDiscoveryIndexBytes;

    const lines: string[] = [];
    const entries: Array<{
      skillId: string;
      name: string;
      description: string;
      triggers: string[];
    }> = [];
    let currentBytes = overheadBytes;
    let truncated = false;

    for (const skill of allSkills) {
      const formatted = formatDiscoveryEntryLine(skill, this.secretScanner);
      const lineBytes = Buffer.byteLength(formatted.line, "utf8") + (lines.length > 0 ? 1 : 0);
      if (!disableTrim && currentBytes + lineBytes > maxBytes) {
        truncated = true;
        break;
      }
      lines.push(formatted.line);
      currentBytes += lineBytes;
      entries.push({
        skillId: skill.skillId,
        name: formatted.name,
        description: formatted.description,
        triggers: formatted.triggers,
      });
    }

    const body = truncated ? `${lines.join("\n")}${truncReserve}` : lines.join("\n");
    const formattedIndex = `${header}${body}${footer}`;
    const indexBytes = Buffer.byteLength(formattedIndex, "utf8");
    const indexSha256 = sha256Hex(formattedIndex);

    return {
      totalPinnedSkills: allSkills.length,
      includedCount: entries.length,
      truncated,
      indexBytes,
      indexSha256,
      formattedIndex,
      entries,
    };
  }

  searchSkills(botId: string, query: string, limit = 12): readonly SkillSearchMatch[] {
    const safeLimit = Math.max(1, Math.min(24, Math.floor(limit)));
    const tokens = query
      .toLowerCase()
      .split(/[^a-z0-9_-]+/)
      .filter((t) => t.length > 0);
    const allSkills = this.store.listSkillsForBot(botId);

    const scored: SkillSearchMatch[] = [];
    for (const skill of allSkills) {
      let score = 0;
      if (tokens.length === 0) {
        score = 1;
      } else {
        const idLow = skill.skillId.toLowerCase();
        const nameLow = skill.name.toLowerCase();
        const descLow = skill.description.toLowerCase();
        const triggerLows = skill.triggers.map((t) => t.toLowerCase());
        for (const token of tokens) {
          if (idLow === token || nameLow === token) score += 10;
          else if (idLow.startsWith(token) || nameLow.startsWith(token)) score += 6;
          else if (idLow.includes(token) || nameLow.includes(token)) score += 4;
          if (triggerLows.some((tr) => tr === token)) score += 8;
          else if (triggerLows.some((tr) => tr.includes(token))) score += 4;
          if (descLow.includes(token)) score += 2;
        }
      }
      if (score > 0) {
        scored.push({
          skillId: skill.skillId,
          name: skill.name,
          description: skill.description,
          triggers: [...skill.triggers],
          score,
        });
      }
    }

    scored.sort((a, b) =>
      b.score !== a.score
        ? b.score - a.score
        : a.skillId < b.skillId
          ? -1
          : a.skillId > b.skillId
            ? 1
            : 0,
    );
    return scored.slice(0, safeLimit);
  }

  approveSkillScript(input: {
    readonly ownerId: string;
    readonly botId: string;
    readonly runId: string;
    readonly skillId: string;
    readonly relPath: string;
    readonly approvalId: string;
    readonly policyEpoch: number;
  }):
    | { readonly ok: true; readonly scriptSha256: string }
    | { readonly ok: false; readonly code: string } {
    if (this.estop.isEstopped()) {
      return { ok: false, code: "E_ESTOP" };
    }
    let cleanRel: string;
    try {
      cleanRel = normalizeSkillRelPath(input.relPath);
    } catch {
      return { ok: false, code: "E_SCRIPT_OUTSIDE_SCRIPTS_DIR" };
    }
    if (!cleanRel.startsWith("scripts/")) {
      return { ok: false, code: "E_SCRIPT_OUTSIDE_SCRIPTS_DIR" };
    }
    const catalog = this.store.getSkill(input.botId, input.skillId);
    if (!catalog) {
      return { ok: false, code: "E_SKILL_NOT_PINNED" };
    }
    const entry = catalog.manifest.find((e) => e.relPath === cleanRel && e.role === "script");
    if (!entry) {
      return { ok: false, code: "E_SCRIPT_NOT_IN_MANIFEST" };
    }

    const nowMs = this.clock.nowMs();
    const payloadSha256 = computeScriptApprovalPayloadSha256({
      botId: input.botId,
      skillId: input.skillId,
      relPath: cleanRel,
      treeSha256: catalog.treeSha256,
      scriptSha256: entry.sha256,
    });
    const consumed = this.approvals.consume({
      approvalId: input.approvalId,
      ownerId: input.ownerId,
      botId: input.botId,
      runId: input.runId,
      actionClass: "write_scoped",
      payloadSha256,
      policyEpoch: input.policyEpoch,
      nowMs,
    });
    if (!consumed.ok) {
      return { ok: false, code: "E_APPROVAL_REJECTED" };
    }
    this.store.recordScriptApproval({
      botId: input.botId,
      skillId: input.skillId,
      relPath: cleanRel,
      treeSha256: catalog.treeSha256,
      scriptSha256: entry.sha256,
      approvalId: input.approvalId,
      approvedAt: nowMs,
    });
    return { ok: true, scriptSha256: entry.sha256 };
  }

  activate(runId: string, botId: string, skillId: string): SkillStage2ActivateResult {
    if (this.estop.isEstopped()) {
      return { status: "refused", code: "E_ESTOP" };
    }
    const catalog = this.store.getSkill(botId, skillId);
    if (!catalog) {
      return { status: "refused", code: "E_SKILL_NOT_PINNED" };
    }
    const skillRoot = this.fs.resolveSkillRoot(botId, skillId);
    if (!skillRoot) {
      return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
    }

    const skillMdManifestEntry = catalog.manifest.find(
      (e) => e.relPath === "SKILL.md" && e.role === "skill_md",
    );
    if (!skillMdManifestEntry) {
      return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
    }

    if (!hasVitestFault(this, "disableTreePinVerify")) {
      const treeCheck = this.fs.verifyTree(skillRoot, catalog.treeSha256, catalog.manifest);
      if (!treeCheck.ok) {
        return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
      }
    }

    const skillMdRes = this.fs.readFileNoFollow(
      skillRoot,
      "SKILL.md",
      P45_SKILL_LIMITS.maxFrontmatterBytes + P45_SKILL_LIMITS.maxInstructionsBytes + 1024,
    );
    if (!skillMdRes.ok) {
      return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
    }
    if (
      !hasVitestFault(this, "disableTreePinVerify") &&
      skillMdRes.sha256 !== skillMdManifestEntry.sha256
    ) {
      return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
    }

    let parsed: ReturnType<typeof parseSkillMarkdown>;
    try {
      parsed = parseSkillMarkdown(skillMdRes.bytes);
    } catch {
      return { status: "refused", code: "E_SKILL_ENCODING" };
    }

    const metaSecretCheck = this.secretScanner.scan(
      `${parsed.metadata.name}\n${parsed.metadata.description}\n${parsed.metadata.triggers.join(" ")}`,
    );
    const bodySecretCheck = this.secretScanner.scan(parsed.instructionsMd);
    if (!metaSecretCheck.clean || !bodySecretCheck.clean) {
      return { status: "refused", code: "E_SKILL_SECRET_DETECTED" };
    }

    const existingActivations = this.store.listActivations(runId, botId);
    const already = existingActivations.find((a) => a.skillId === skillId);
    const usedBytes = existingActivations.reduce((sum, a) => sum + a.instructionsBytes, 0);

    const approvalsByRelPath = new Map(
      this.store.listScriptApprovalsForSkill(botId, skillId).map((a) => [a.relPath, a]),
    );
    const availableReferences = catalog.manifest
      .filter((e) => e.role === "reference")
      .map((e) => e.relPath);
    const availableScripts = catalog.manifest
      .filter((e) => e.role === "script")
      .map((e) => {
        const appr = approvalsByRelPath.get(e.relPath);
        return {
          relPath: e.relPath,
          sha256: e.sha256,
          executableApproved:
            appr !== undefined &&
            appr.treeSha256 === catalog.treeSha256 &&
            appr.scriptSha256 === e.sha256,
        };
      });

    if (already) {
      if (
        !hasVitestFault(this, "disableTreePinVerify") &&
        already.treeSha256 !== catalog.treeSha256
      ) {
        return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
      }
      return {
        status: "activated",
        skillId,
        seq: already.seq,
        treeSha256: catalog.treeSha256,
        instructionsMd: parsed.instructionsMd,
        instructionsBytes: parsed.instructionsBytes,
        availableReferences,
        availableScripts,
        budgetRemainingBytes: Math.max(0, this.activationBudgetBytes - usedBytes),
        alreadyActive: true,
      };
    }

    if (existingActivations.length >= P45_SKILL_LIMITS.maxActiveSkillsPerRun) {
      return { status: "refused", code: "E_SKILL_MAX_ACTIVE" };
    }
    if (
      !hasVitestFault(this, "disableActivationBudget") &&
      usedBytes + parsed.instructionsBytes > this.activationBudgetBytes
    ) {
      return { status: "refused", code: "E_SKILL_BUDGET_EXCEEDED" };
    }

    const saved = this.store.appendActivation({
      runId,
      botId,
      skillId,
      treeSha256: catalog.treeSha256,
      instructionsBytes: parsed.instructionsBytes,
      activatedAt: this.clock.nowMs(),
    });

    return {
      status: "activated",
      skillId,
      seq: saved.seq,
      treeSha256: catalog.treeSha256,
      instructionsMd: parsed.instructionsMd,
      instructionsBytes: parsed.instructionsBytes,
      availableReferences,
      availableScripts,
      budgetRemainingBytes: Math.max(
        0,
        this.activationBudgetBytes - (usedBytes + parsed.instructionsBytes),
      ),
      alreadyActive: false,
    };
  }

  readReference(
    runId: string,
    botId: string,
    skillId: string,
    relPath: string,
  ): SkillStage3ReferenceResult {
    if (this.estop.isEstopped()) {
      return { status: "refused", code: "E_ESTOP" };
    }
    const catalog = this.store.getSkill(botId, skillId);
    if (!catalog) {
      return { status: "refused", code: "E_SKILL_NOT_ACTIVATED" };
    }
    if (!hasVitestFault(this, "disableActivationGate")) {
      const activation = this.store.getActivation(runId, botId, skillId);
      if (!activation) {
        return { status: "refused", code: "E_SKILL_NOT_ACTIVATED" };
      }
      if (
        !hasVitestFault(this, "disableTreePinVerify") &&
        activation.treeSha256 !== catalog.treeSha256
      ) {
        return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
      }
    }
    let cleanRel: string;
    try {
      cleanRel = normalizeSkillRelPath(relPath);
    } catch {
      return { status: "refused", code: "E_REF_OUTSIDE_REFERENCES_DIR" };
    }
    if (!cleanRel.startsWith("references/")) {
      return { status: "refused", code: "E_REF_OUTSIDE_REFERENCES_DIR" };
    }

    const manifestEntry = catalog.manifest.find(
      (e) => e.relPath === cleanRel && e.role === "reference",
    );
    if (!manifestEntry) {
      return { status: "refused", code: "E_REF_NOT_IN_MANIFEST" };
    }

    const priorReads = this.store.countReferenceReads(runId, botId);
    if (priorReads >= P45_SKILL_LIMITS.maxReferenceReadsPerRun) {
      return { status: "refused", code: "E_REF_READ_LIMIT" };
    }

    const skillRoot = this.fs.resolveSkillRoot(botId, skillId);
    if (!skillRoot) {
      return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
    }
    const readRes = this.fs.readFileNoFollow(
      skillRoot,
      cleanRel,
      P45_SKILL_LIMITS.maxSingleSkillFileBytes,
    );
    if (!readRes.ok) {
      if (readRes.code === "symlink") {
        return { status: "refused", code: "E_REF_SYMLINK_FORBIDDEN" };
      }
      if (readRes.code === "outside_root") {
        return { status: "refused", code: "E_REF_OUTSIDE_REFERENCES_DIR" };
      }
      return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
    }
    if (!hasVitestFault(this, "disableTreePinVerify") && readRes.sha256 !== manifestEntry.sha256) {
      return { status: "refused", code: "E_SKILL_PIN_MISMATCH" };
    }

    let text: string;
    try {
      text = assertPlainUtf8Text(readRes.bytes);
    } catch {
      return { status: "refused", code: "E_SKILL_ENCODING" };
    }

    this.store.recordReferenceRead({
      runId,
      botId,
      skillId,
      relPath: cleanRel,
      sha256: readRes.sha256,
      readAt: this.clock.nowMs(),
    });

    const totalBytes = Buffer.byteLength(text, "utf8");
    const truncated = totalBytes > P45_SKILL_LIMITS.maxReferenceReadBytes;
    const outputRef = truncated && this.blobSpill ? this.blobSpill.put(text) : null;
    const content = truncated
      ? truncateUtf8Safe(text, P45_SKILL_LIMITS.maxReferenceReadBytes)
      : text;

    return {
      status: "loaded",
      skillId,
      relPath: cleanRel,
      sha256: readRes.sha256,
      content,
      truncated,
      outputRef,
      tainted: catalog.origin !== "owner",
    };
  }

  async runScript(input: {
    readonly ownerId: string;
    readonly runId: string;
    readonly botId: string;
    readonly skillId: string;
    readonly relPath: string;
    readonly cwd: string;
    readonly taint: 0 | 1;
    readonly policyEpoch: number;
    readonly args?: Readonly<Record<string, string>>;
    readonly executionApprovalId?: string;
    readonly timeoutMs?: number;
  }): Promise<SkillStage3ScriptResult> {
    if (this.estop.isEstopped()) {
      return { status: "refused", code: "E_ESTOP" };
    }

    const catalog = this.store.getSkill(input.botId, input.skillId);
    if (!catalog) {
      return { status: "refused", code: "E_SKILL_NOT_ACTIVATED" };
    }

    if (!hasVitestFault(this, "disableActivationGate")) {
      const activation = this.store.getActivation(input.runId, input.botId, input.skillId);
      if (!activation) {
        return { status: "refused", code: "E_SKILL_NOT_ACTIVATED" };
      }
      if (
        !hasVitestFault(this, "disableTreePinVerify") &&
        activation.treeSha256 !== catalog.treeSha256
      ) {
        return { status: "refused", code: "E_SKILL_SCRIPT_CHANGED" };
      }
    }

    let cleanRel: string;
    try {
      cleanRel = normalizeSkillRelPath(input.relPath);
    } catch {
      return { status: "refused", code: "E_SCRIPT_OUTSIDE_SCRIPTS_DIR" };
    }
    if (!cleanRel.startsWith("scripts/")) {
      return { status: "refused", code: "E_SCRIPT_OUTSIDE_SCRIPTS_DIR" };
    }

    const manifestEntry = catalog.manifest.find(
      (e) => e.relPath === cleanRel && e.role === "script",
    );
    if (!manifestEntry) {
      return { status: "refused", code: "E_SCRIPT_NOT_IN_MANIFEST" };
    }

    if (!hasVitestFault(this, "disableScriptApprovalGate")) {
      const approval = this.store.getScriptApproval(input.botId, input.skillId, cleanRel);
      if (
        !approval ||
        approval.treeSha256 !== catalog.treeSha256 ||
        approval.scriptSha256 !== manifestEntry.sha256
      ) {
        return { status: "refused", code: "E_SCRIPT_INERT_UNAPPROVED" };
      }
    }

    const skillRoot = this.fs.resolveSkillRoot(input.botId, input.skillId);
    if (!skillRoot) {
      return { status: "refused", code: "E_SKILL_SCRIPT_CHANGED" };
    }
    const liveRead = this.fs.readFileNoFollow(
      skillRoot,
      cleanRel,
      P45_SKILL_LIMITS.maxSingleSkillFileBytes,
    );
    if (!liveRead.ok) {
      return { status: "refused", code: "E_SKILL_SCRIPT_CHANGED" };
    }
    if (!hasVitestFault(this, "disableTreePinVerify") && liveRead.sha256 !== manifestEntry.sha256) {
      return { status: "refused", code: "E_SKILL_SCRIPT_CHANGED" };
    }

    const env: Record<string, string> = {
      PATH: "/usr/bin:/bin",
      HOME: this.scratchRoot,
      LANG: "C.UTF-8",
    };
    const seenEnvKeys = new Set<string>();
    let totalArgBytes = 0;
    const rawArgs = input.args ?? {};
    for (const [k, v] of Object.entries(rawArgs)) {
      if (!SCRIPT_ARG_KEY_RE.test(k) || typeof v !== "string" || v.includes("\0")) {
        return { status: "refused", code: "E_SCRIPT_ARG_INVALID" };
      }
      const envKey = `AF_SKILL_ARG_${k.toUpperCase()}`;
      if (seenEnvKeys.has(envKey)) {
        return { status: "refused", code: "E_SCRIPT_ARG_INVALID" };
      }
      seenEnvKeys.add(envKey);
      const bLen = Buffer.byteLength(v, "utf8");
      if (bLen > P45_SKILL_LIMITS.maxScriptArgBytes) {
        return { status: "refused", code: "E_SCRIPT_ARG_INVALID" };
      }
      totalArgBytes += bLen;
      if (totalArgBytes > P45_SKILL_LIMITS.maxScriptTotalArgBytes) {
        return { status: "refused", code: "E_SCRIPT_ARG_INVALID" };
      }
      env[envKey] = v;
    }

    const cwdCheck = assertNonRepoScratchCwd(input.cwd, this.scratchRoot);
    if (!cwdCheck.ok) {
      return { status: "refused", code: "E_WF_CODE_IN_REPO" };
    }

    const safeTimeout =
      typeof input.timeoutMs === "number" && Number.isFinite(input.timeoutMs)
        ? Math.floor(input.timeoutMs)
        : 30_000;
    const timeoutMs = Math.max(100, Math.min(safeTimeout, P45_SKILL_LIMITS.maxScriptTimeoutMs));

    const actionClass: P45ActionClass = this.scriptActionClass;
    const execPayloadSha256 = sha256Hex(
      canonicalJson([
        "skill_run_script",
        input.botId,
        input.runId,
        input.skillId,
        cleanRel,
        liveRead.sha256,
        cwdCheck.realCwd,
        timeoutMs,
        rawArgs,
      ]),
    );
    const decision = this.policy.decide({
      botId: input.botId,
      runId: input.runId,
      actionClass,
      target: `${input.skillId}/${cleanRel}`,
      payloadSha256: execPayloadSha256,
      taint: input.taint,
      policyEpoch: input.policyEpoch,
    });
    if (decision.verdict === "deny") {
      return { status: "refused", code: "E_POLICY_DENIED" };
    }
    if (decision.verdict === "ask") {
      if (!input.executionApprovalId) {
        return { status: "refused", code: "E_APPROVAL_REQUIRED" };
      }
      const consumed = this.approvals.consume({
        approvalId: input.executionApprovalId,
        ownerId: input.ownerId,
        botId: input.botId,
        runId: input.runId,
        actionClass,
        payloadSha256: execPayloadSha256,
        policyEpoch: input.policyEpoch,
        nowMs: this.clock.nowMs(),
      });
      if (!consumed.ok) {
        return { status: "refused", code: "E_APPROVAL_REQUIRED" };
      }
    }

    const spawnRes = await this.jail.run({
      file: cleanRel,
      scriptBytes: liveRead.bytes,
      scriptSha256: liveRead.sha256,
      argv: [],
      env,
      cwd: cwdCheck.realCwd,
      networkAccess: "none",
      timeoutMs,
      maxOutputBytes: P45_SKILL_LIMITS.maxScriptOutputBytes,
    });

    return {
      status: "executed",
      skillId: input.skillId,
      relPath: cleanRel,
      scriptSha256: liveRead.sha256,
      exitCode: spawnRes.exitCode,
      stdoutRef: spawnRes.stdoutRef,
      timedOut: spawnRes.timedOut,
    };
  }
}
