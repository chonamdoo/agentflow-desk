import { timingSafeEqual } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  buildDeterministicMemoryPack,
  compareCodeUnits,
  type MutableMemoryNote,
  markTestOnlyPackBypass,
  sweepExpiredNotes,
} from "./memory-pack.js";
import {
  ensureMemorySqliteSchema,
  loadMemoryStoreState,
  saveMemoryStoreState,
} from "./memory-sqlite-store.js";
import {
  type ApproveProposalInput,
  assertMemoryId,
  assertProvenance,
  assertSha256,
  assertStatus,
  assertValidBody,
  assertValidTitle,
  BOT_MEMORY_TOOL_SURFACE,
  type BotMemoryStoreOptions,
  type BotMemoryToolDescriptor,
  countNumberedSteps,
  type ExpirySweepResult,
  MEMORY_MAX_ACTIVE_PER_BOT,
  MEMORY_MAX_PROPOSALS_PER_RUN,
  MEMORY_SKILL_PROMOTION_STEP_THRESHOLD,
  MEMORY_SKILL_PROMOTION_UPDATE_THRESHOLD,
  MEMORY_VERIFIED_TTL_MS,
  MemoryNoteError,
  type MemoryNoteRecord,
  type MemoryNoteStatus,
  type MemoryPackResult,
  type MemoryProvenance,
  type MemoryStoreClock,
  type MemoryStoreGuardProbeFlags,
  type MemoryWarningBadge,
  normalizeTitleFamily,
  type ProposeFromTurnInput,
  type ProposeNoteInput,
  type SkillPromotionSuggestion,
  scanImperativeWarnings,
  sha256Hex,
  type UpsertOwnerNoteInput,
} from "./memory-types.js";

function constantTimeHexEqual(a: string, b: string): boolean {
  const bufA = Buffer.from(a, "utf8");
  const bufB = Buffer.from(b, "utf8");
  if (bufA.length !== bufB.length) {
    return false;
  }
  return timingSafeEqual(bufA, bufB);
}

function noteStorageKey(botId: string, noteId: string): string {
  return JSON.stringify([botId, noteId]);
}

const MEMORY_GUARD_PROBES = new WeakMap<BotMemoryStore, MemoryStoreGuardProbeFlags>();

export class BotMemoryStore {
  private readonly db: DatabaseSync | null;
  private readonly now: MemoryStoreClock;
  private readonly notes = new Map<string, MutableMemoryNote>();
  private readonly proposalsPerRun = new Map<string, { readonly botId: string; count: number }>();
  private readonly seenTitleFamilies = new Set<string>();
  private readonly titleFamilyUpdates = new Map<string, number>();
  private readonly promotedTitleFamilies = new Set<string>();
  private seqCounter = 0;

  constructor(options: BotMemoryStoreOptions = {}) {
    this.db = options.db ?? null;
    this.now = options.now ?? (() => Date.now());
    if (this.db !== null) {
      ensureMemorySqliteSchema(this.db);
      this.seqCounter = loadMemoryStoreState(this.db, {
        notes: this.notes,
        proposalsPerRun: this.proposalsPerRun,
        seenTitleFamilies: this.seenTitleFamilies,
        titleFamilyUpdates: this.titleFamilyUpdates,
        promotedTitleFamilies: this.promotedTitleFamilies,
        assertNoteInvariant: (p, s) => this.assertNoteInvariant(p, s),
        noteStorageKey,
      });
    }
  }

  getBotToolSurface(): readonly BotMemoryToolDescriptor[] {
    return BOT_MEMORY_TOOL_SURFACE;
  }

  assertNoteInvariant(provenance: MemoryProvenance, status: MemoryNoteStatus): void {
    assertProvenance(provenance);
    assertStatus(status);
    if (
      !this.isBotProposedActiveDisabled() &&
      provenance === "bot_proposed" &&
      status === "active"
    ) {
      throw new MemoryNoteError(
        "invariant_violation",
        "Memory note cannot be both provenance=bot_proposed and status=active",
      );
    }
  }

  upsertOwnerNote(input: UpsertOwnerNoteInput): {
    readonly note: MemoryNoteRecord;
    readonly skillPromotionSuggestion: SkillPromotionSuggestion | null;
  } {
    const noteId = assertMemoryId(input.noteId, "noteId");
    const botId = assertMemoryId(input.botId, "botId");
    const title = assertValidTitle(input.title);
    const body = assertValidBody(input.body);
    const priority = this.validatePriority(input.priority ?? 0);
    const expiresAt = this.validateExpiresAt(input.expiresAt ?? null);
    const pinned = input.pinned === true;

    const key = noteStorageKey(botId, noteId);
    const existing = this.notes.get(key);
    if (
      existing !== undefined &&
      (existing.status === "pending" || existing.status === "quarantined")
    ) {
      throw new MemoryNoteError(
        "invalid_note_status",
        "Use approveProposal with expectedBodySha256 to activate pending or quarantined proposals",
      );
    }
    const willBecomeNewActive = existing === undefined || existing.status !== "active";
    if (willBecomeNewActive && this.countActiveNotes(botId) >= MEMORY_MAX_ACTIVE_PER_BOT) {
      throw new MemoryNoteError(
        "active_limit_exceeded",
        `Bot ${botId} reached active note limit (${MEMORY_MAX_ACTIVE_PER_BOT})`,
      );
    }

    this.assertNoteInvariant("owner", "active");
    const now = this.now();
    const bodySha256 = sha256Hex(body);
    const warnings = scanImperativeWarnings(title, body);

    let record: MutableMemoryNote;
    if (existing !== undefined) {
      existing.title = title;
      existing.body = body;
      existing.bodySha256 = bodySha256;
      existing.provenance = "owner";
      existing.status = "active";
      existing.sourceRunId = null;
      existing.sourceTaint = 0;
      existing.sourceRef = null;
      existing.pinned = pinned;
      existing.priority = priority;
      existing.expiresAt = expiresAt;
      existing.updatedAt = now;
      existing.warnings = warnings;
      existing.expiryNoticeEmitted = false;
      record = existing;
    } else {
      record = {
        noteId,
        botId,
        title,
        body,
        bodySha256,
        provenance: "owner",
        status: "active",
        sourceRunId: null,
        sourceTaint: 0,
        sourceRef: null,
        pinned,
        priority,
        expiresAt,
        createdAt: now,
        updatedAt: now,
        warnings,
        expiryNoticeEmitted: false,
      };
      this.notes.set(key, record);
    }

    const skillPromotionSuggestion = this.evaluateSkillPromotion(botId, noteId, title, body);
    this.persist();
    return { note: this.snapshotNote(record), skillPromotionSuggestion };
  }

  proposeNote(input: ProposeNoteInput): {
    readonly note: MemoryNoteRecord;
    readonly warnings: readonly MemoryWarningBadge[];
  } {
    const botId = assertMemoryId(input.botId, "botId");
    const sourceRunId = assertMemoryId(input.sourceRunId, "sourceRunId");
    const title = assertValidTitle(input.title);
    const body = assertValidBody(input.body);
    if (input.sourceTaint !== 0 && input.sourceTaint !== 1) {
      throw new MemoryNoteError("invalid_input", "sourceTaint must be 0 or 1");
    }

    const runTracker = this.proposalsPerRun.get(sourceRunId);
    if (runTracker !== undefined && runTracker.botId !== botId) {
      throw new MemoryNoteError("bot_mismatch", `Run ${sourceRunId} belongs to another bot`);
    }
    const existingCount = runTracker?.count ?? 0;
    if (existingCount >= MEMORY_MAX_PROPOSALS_PER_RUN) {
      throw new MemoryNoteError(
        "proposal_limit_exceeded",
        `Run ${sourceRunId} exceeded max ${MEMORY_MAX_PROPOSALS_PER_RUN} memory proposals`,
      );
    }

    let sourceRef: string | null = null;
    if (input.sourceTaint === 1) {
      if (
        typeof input.sourceRef !== "string" ||
        input.sourceRef.trim().length === 0 ||
        input.sourceRef.includes("\0")
      ) {
        throw new MemoryNoteError(
          "source_ref_required",
          "Tainted memory proposal requires non-empty sourceRef",
        );
      }
      sourceRef = input.sourceRef;
    } else if (input.sourceRef !== undefined && input.sourceRef !== null) {
      if (
        typeof input.sourceRef !== "string" ||
        input.sourceRef.trim().length === 0 ||
        input.sourceRef.includes("\0")
      ) {
        throw new MemoryNoteError("invalid_input", "sourceRef must be non-empty when provided");
      }
      sourceRef = input.sourceRef;
    }

    const noteId = input.noteId ? assertMemoryId(input.noteId, "noteId") : this.nextNoteId(botId);
    const key = noteStorageKey(botId, noteId);
    if (this.notes.has(key)) {
      throw new MemoryNoteError("invalid_input", `Note ID already exists for bot: ${noteId}`);
    }

    const status: MemoryNoteStatus = input.sourceTaint === 1 ? "quarantined" : "pending";
    this.assertNoteInvariant("bot_proposed", status);

    const now = this.now();
    const warnings = scanImperativeWarnings(title, body);
    const record: MutableMemoryNote = {
      noteId,
      botId,
      title,
      body,
      bodySha256: sha256Hex(body),
      provenance: "bot_proposed",
      status,
      sourceRunId,
      sourceTaint: input.sourceTaint,
      sourceRef,
      pinned: false,
      priority: 0,
      expiresAt: null,
      createdAt: now,
      updatedAt: now,
      warnings,
      expiryNoticeEmitted: false,
    };

    this.notes.set(key, record);
    this.proposalsPerRun.set(sourceRunId, { botId, count: existingCount + 1 });
    this.persist();
    return { note: this.snapshotNote(record), warnings };
  }

  proposeNoteFromTurn(input: ProposeFromTurnInput): {
    readonly note: MemoryNoteRecord;
    readonly warnings: readonly MemoryWarningBadge[];
  } {
    const observed = input.turnAuthority.observeTurnTaint({
      roomId: input.roomId,
      botId: input.botId,
      turnSeq: input.turnSeq,
      turnTainted: input.turnTainted,
    });
    return this.proposeNote({
      noteId: input.noteId,
      botId: observed.botId,
      sourceRunId: input.sourceRunId,
      title: input.title,
      body: input.body,
      sourceTaint: observed.taint,
      sourceRef: input.sourceRef,
    });
  }

  approveProposal(input: ApproveProposalInput): {
    readonly note: MemoryNoteRecord;
    readonly skillPromotionSuggestion: SkillPromotionSuggestion | null;
  } {
    const botId = assertMemoryId(input.botId, "botId");
    const noteId = assertMemoryId(input.noteId, "noteId");
    const expectedHash = assertSha256(input.expectedBodySha256, "expectedBodySha256");

    const record = this.requireBotNote(botId, noteId);
    if (record.status !== "pending" && record.status !== "quarantined") {
      throw new MemoryNoteError(
        "invalid_note_status",
        `Cannot approve note in status ${record.status}`,
      );
    }
    if (!this.isApprovalHashDisabled() && !constantTimeHexEqual(expectedHash, record.bodySha256)) {
      throw new MemoryNoteError("body_hash_mismatch", `Approval hash mismatch for note ${noteId}`);
    }
    if (this.countActiveNotes(botId) >= MEMORY_MAX_ACTIVE_PER_BOT) {
      throw new MemoryNoteError(
        "active_limit_exceeded",
        `Bot ${botId} reached active note limit (${MEMORY_MAX_ACTIVE_PER_BOT})`,
      );
    }

    const edited = input.editedTitle !== undefined || input.editedBody !== undefined;
    const nextTitle =
      input.editedTitle !== undefined ? assertValidTitle(input.editedTitle) : record.title;
    const nextBody =
      input.editedBody !== undefined ? assertValidBody(input.editedBody) : record.body;
    const nextPriority = input.priority !== undefined ? this.validatePriority(input.priority) : 0;
    const nextPinned = input.pinned === true;
    const nextProvenance: MemoryProvenance = edited ? "owner" : "verified";

    this.assertNoteInvariant(nextProvenance, "active");

    const now = this.now();
    record.title = nextTitle;
    record.body = nextBody;
    record.bodySha256 = sha256Hex(nextBody);
    record.provenance = nextProvenance;
    record.status = "active";
    record.pinned = nextPinned;
    record.priority = nextPriority;
    record.expiresAt = edited ? null : now + MEMORY_VERIFIED_TTL_MS;
    record.updatedAt = now;
    record.warnings = scanImperativeWarnings(nextTitle, nextBody);
    record.expiryNoticeEmitted = false;

    const skillPromotionSuggestion = this.evaluateSkillPromotion(
      botId,
      noteId,
      nextTitle,
      nextBody,
    );
    this.persist();
    return { note: this.snapshotNote(record), skillPromotionSuggestion };
  }

  rejectProposal(input: { readonly botId: string; readonly noteId: string }): MemoryNoteRecord {
    const record = this.requireBotNote(
      assertMemoryId(input.botId, "botId"),
      assertMemoryId(input.noteId, "noteId"),
    );
    if (record.status !== "pending" && record.status !== "quarantined") {
      throw new MemoryNoteError(
        "invalid_note_status",
        `Cannot reject note in status ${record.status}`,
      );
    }
    record.status = "rejected";
    record.updatedAt = this.now();
    this.persist();
    return this.snapshotNote(record);
  }

  extendNote(input: {
    readonly botId: string;
    readonly noteId: string;
    readonly ttlMs?: number;
  }): MemoryNoteRecord {
    const botId = assertMemoryId(input.botId, "botId");
    const noteId = assertMemoryId(input.noteId, "noteId");
    const ttlMs = input.ttlMs ?? MEMORY_VERIFIED_TTL_MS;
    if (!Number.isInteger(ttlMs) || ttlMs <= 0) {
      throw new MemoryNoteError("invalid_input", "ttlMs must be positive integer");
    }
    const record = this.requireBotNote(botId, noteId);
    if (record.provenance === "bot_proposed") {
      throw new MemoryNoteError(
        "invariant_violation",
        "Cannot extend unapproved bot_proposed note",
      );
    }
    if (record.provenance === "owner" && record.expiresAt === null) {
      throw new MemoryNoteError("invalid_note_status", "Cannot extend a non-expiring owner note");
    }
    if (record.status !== "active" && record.status !== "expired") {
      throw new MemoryNoteError(
        "invalid_note_status",
        `Cannot extend note in status ${record.status}`,
      );
    }
    if (record.status === "expired" && this.countActiveNotes(botId) >= MEMORY_MAX_ACTIVE_PER_BOT) {
      throw new MemoryNoteError(
        "active_limit_exceeded",
        `Bot ${botId} reached active note limit (${MEMORY_MAX_ACTIVE_PER_BOT})`,
      );
    }
    const now = this.now();
    this.assertNoteInvariant(record.provenance, "active");
    record.status = "active";
    record.expiresAt = now + ttlMs;
    record.updatedAt = now;
    record.expiryNoticeEmitted = false;
    this.persist();
    return this.snapshotNote(record);
  }

  deleteOwnerNote(input: { readonly botId: string; readonly noteId: string }): void {
    const botId = assertMemoryId(input.botId, "botId");
    const noteId = assertMemoryId(input.noteId, "noteId");
    this.requireBotNote(botId, noteId);
    this.notes.delete(noteStorageKey(botId, noteId));
    this.persist();
  }

  restoreNoteSnapshot(record: MemoryNoteRecord): MemoryNoteRecord {
    const noteId = assertMemoryId(record.noteId, "noteId");
    const botId = assertMemoryId(record.botId, "botId");
    const title = assertValidTitle(record.title);
    const body = assertValidBody(record.body);
    const provenance = assertProvenance(record.provenance);
    const status = assertStatus(record.status);
    const bodySha256 = assertSha256(record.bodySha256, "bodySha256");
    if (bodySha256 !== sha256Hex(body)) {
      throw new MemoryNoteError("body_hash_mismatch", "Snapshot bodySha256 does not match body");
    }
    if (record.sourceTaint !== 0 && record.sourceTaint !== 1) {
      throw new MemoryNoteError("invalid_input", "sourceTaint must be 0 or 1");
    }
    const sourceRunId =
      record.sourceRunId === null ? null : assertMemoryId(record.sourceRunId, "sourceRunId");
    const sourceRef =
      record.sourceRef === null
        ? null
        : typeof record.sourceRef === "string" &&
            record.sourceRef.trim().length > 0 &&
            !record.sourceRef.includes("\0")
          ? record.sourceRef
          : (() => {
              throw new MemoryNoteError("invalid_input", "Invalid sourceRef in snapshot");
            })();
    if (provenance === "bot_proposed" && record.sourceTaint === 1 && sourceRef === null) {
      throw new MemoryNoteError(
        "source_ref_required",
        "Tainted bot_proposed snapshot requires non-empty sourceRef",
      );
    }
    if (provenance === "bot_proposed" && (record.pinned === true || record.priority !== 0)) {
      throw new MemoryNoteError(
        "invalid_input",
        "bot_proposed snapshot cannot set pinned or non-zero priority",
      );
    }
    const priority = this.validatePriority(record.priority);
    const expiresAt = this.validateExpiresAt(record.expiresAt);
    if (provenance === "verified" && expiresAt === null) {
      throw new MemoryNoteError("invalid_input", "verified snapshot requires non-null expiresAt");
    }
    if (
      !Number.isInteger(record.createdAt) ||
      record.createdAt < 0 ||
      !Number.isInteger(record.updatedAt) ||
      record.updatedAt < 0
    ) {
      throw new MemoryNoteError(
        "invalid_input",
        "Snapshot timestamps must be non-negative integers",
      );
    }
    const key = noteStorageKey(botId, noteId);
    const existing = this.notes.get(key);
    this.assertNoteInvariant(provenance, status);
    const willAddActive =
      status === "active" && (existing === undefined || existing.status !== "active");
    if (willAddActive && this.countActiveNotes(botId) >= MEMORY_MAX_ACTIVE_PER_BOT) {
      throw new MemoryNoteError(
        "active_limit_exceeded",
        `Bot ${botId} reached active note limit (${MEMORY_MAX_ACTIVE_PER_BOT})`,
      );
    }
    const mutable: MutableMemoryNote = {
      noteId,
      botId,
      title,
      body,
      bodySha256,
      provenance,
      status,
      sourceRunId,
      sourceTaint: record.sourceTaint,
      sourceRef,
      pinned: record.pinned === true,
      priority,
      expiresAt,
      createdAt: record.createdAt,
      updatedAt: record.updatedAt,
      warnings: scanImperativeWarnings(title, body),
      expiryNoticeEmitted: record.expiryNoticeEmitted === true,
    };
    this.notes.set(key, mutable);
    this.persist();
    return this.snapshotNote(mutable);
  }

  sweepExpired(at?: number): ExpirySweepResult {
    const result = sweepExpiredNotes(this.notes.values(), at ?? this.now(), (prefix) =>
      this.nextId(prefix),
    );
    if (result.expiredNoteIds.length > 0 || result.renewalCards.length > 0) {
      this.persist();
    }
    return result;
  }

  buildMemoryPack(botId: string, at?: number): MemoryPackResult {
    if (this.isBotProposedActiveDisabled()) {
      const snapshot = [...this.notes.values()];
      markTestOnlyPackBypass(snapshot);
      return buildDeterministicMemoryPack(snapshot, botId, at ?? this.now());
    }
    return buildDeterministicMemoryPack(this.notes.values(), botId, at ?? this.now());
  }

  getNote(botId: string, noteId: string): MemoryNoteRecord | null {
    const record = this.notes.get(
      noteStorageKey(assertMemoryId(botId, "botId"), assertMemoryId(noteId, "noteId")),
    );
    return record !== undefined ? this.snapshotNote(record) : null;
  }

  listNotesForBot(botId: string): readonly MemoryNoteRecord[] {
    const validBotId = assertMemoryId(botId, "botId");
    const result: MemoryNoteRecord[] = [];
    for (const note of this.notes.values()) {
      if (note.botId === validBotId) {
        result.push(this.snapshotNote(note));
      }
    }
    result.sort((a, b) => compareCodeUnits(a.noteId, b.noteId));
    return result;
  }

  private persist(): void {
    if (this.db !== null) {
      saveMemoryStoreState(this.db, {
        notes: this.notes,
        proposalsPerRun: this.proposalsPerRun,
        seenTitleFamilies: this.seenTitleFamilies,
        titleFamilyUpdates: this.titleFamilyUpdates,
        promotedTitleFamilies: this.promotedTitleFamilies,
        seqCounter: this.seqCounter,
      });
    }
  }

  private isBotProposedActiveDisabled(): boolean {
    return (
      process.env.VITEST === "true" &&
      MEMORY_GUARD_PROBES.get(this)?.disableBotProposedActiveInvariant === true
    );
  }

  private isApprovalHashDisabled(): boolean {
    return (
      process.env.VITEST === "true" &&
      MEMORY_GUARD_PROBES.get(this)?.disableApprovalHashBinding === true
    );
  }

  private requireBotNote(botId: string, noteId: string): MutableMemoryNote {
    const record = this.notes.get(noteStorageKey(botId, noteId));
    if (record === undefined) {
      throw new MemoryNoteError("note_not_found", `Note not found: ${noteId}`);
    }
    return record;
  }

  private countActiveNotes(botId: string): number {
    let count = 0;
    for (const note of this.notes.values()) {
      if (note.botId === botId && note.status === "active") {
        count += 1;
      }
    }
    return count;
  }

  private evaluateSkillPromotion(
    botId: string,
    noteId: string,
    title: string,
    body: string,
  ): SkillPromotionSuggestion | null {
    const normalizedTitle = normalizeTitleFamily(title);
    const familyKey = JSON.stringify([botId, normalizedTitle]);
    let updateCount = this.titleFamilyUpdates.get(familyKey) ?? 0;
    if (!this.seenTitleFamilies.has(familyKey)) {
      this.seenTitleFamilies.add(familyKey);
    } else {
      updateCount += 1;
      this.titleFamilyUpdates.set(familyKey, updateCount);
    }

    const numberedStepsCount = countNumberedSteps(body);
    if (numberedStepsCount >= MEMORY_SKILL_PROMOTION_STEP_THRESHOLD) {
      return Object.freeze({
        botId,
        noteId,
        normalizedTitle,
        reason: "numbered_steps",
        numberedStepsCount,
      });
    }
    if (
      updateCount >= MEMORY_SKILL_PROMOTION_UPDATE_THRESHOLD &&
      !this.promotedTitleFamilies.has(familyKey)
    ) {
      this.promotedTitleFamilies.add(familyKey);
      return Object.freeze({
        botId,
        noteId,
        normalizedTitle,
        reason: "repeated_title_updates",
        titleUpdateCount: updateCount,
      });
    }
    return null;
  }

  private validatePriority(priority: number): number {
    if (!Number.isInteger(priority) || !Number.isFinite(priority)) {
      throw new MemoryNoteError("invalid_input", "Priority must be a finite integer");
    }
    return priority;
  }

  private validateExpiresAt(expiresAt: number | null): number | null {
    if (expiresAt === null) {
      return null;
    }
    if (!Number.isInteger(expiresAt) || expiresAt < 0) {
      throw new MemoryNoteError(
        "invalid_input",
        "expiresAt must be a non-negative integer or null",
      );
    }
    return expiresAt;
  }

  private snapshotNote(record: MutableMemoryNote): MemoryNoteRecord {
    return Object.freeze({
      noteId: record.noteId,
      botId: record.botId,
      title: record.title,
      body: record.body,
      bodySha256: record.bodySha256,
      provenance: record.provenance,
      status: record.status,
      sourceRunId: record.sourceRunId,
      sourceTaint: record.sourceTaint,
      sourceRef: record.sourceRef,
      pinned: record.pinned,
      priority: record.priority,
      expiresAt: record.expiresAt,
      createdAt: record.createdAt,
      updatedAt: record.updatedAt,
      warnings: Object.freeze([...record.warnings]),
      expiryNoticeEmitted: record.expiryNoticeEmitted,
    });
  }

  private nextId(prefix: string): string {
    this.seqCounter += 1;
    return `${prefix}_${this.seqCounter}`;
  }

  private nextNoteId(botId: string): string {
    let candidate: string;
    do {
      this.seqCounter += 1;
      candidate = `mem_${this.seqCounter}`;
    } while (this.notes.has(noteStorageKey(botId, candidate)));
    return candidate;
  }
}

export function createTestMemoryStoreWithGuardProbe(
  options: BotMemoryStoreOptions,
  flags: MemoryStoreGuardProbeFlags,
): BotMemoryStore {
  if (process.env.VITEST !== "true") {
    throw new MemoryNoteError(
      "invalid_input",
      "Guard probe factory is only permitted under Vitest",
    );
  }
  const store = new BotMemoryStore(options);
  MEMORY_GUARD_PROBES.set(store, Object.freeze({ ...flags }));
  return store;
}
