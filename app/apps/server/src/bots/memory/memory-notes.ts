import { timingSafeEqual } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { defaultP45SecretScanner, type SecretScanPort } from "../scenarios/scenario-ports.js";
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
  type MemoryNoteMutation,
  MemoryRevisionConflictError,
  type MemorySaveDelta,
  type MemoryTitleFamilyDelta,
  noteExistsOrTombstonedInMemoryDb,
  readBotMemoryTokenCap,
  readMemorySeqCounter,
  type SaveMemoryStoreStateResult,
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

function cloneMutableNote(note: MutableMemoryNote): MutableMemoryNote {
  return {
    ...note,
    warnings: [...note.warnings],
  };
}

const MEMORY_GUARD_PROBES = new WeakMap<BotMemoryStore, MemoryStoreGuardProbeFlags>();

export class BotMemoryStore {
  private readonly db: DatabaseSync | null;
  private readonly now: MemoryStoreClock;
  private readonly secretScanner: SecretScanPort;
  private readonly notes = new Map<string, MutableMemoryNote>();
  private readonly noteRevisions = new Map<string, number>();
  private readonly tombstones = new Map<string, number>();
  private readonly proposalsPerRun = new Map<string, { readonly botId: string; count: number }>();
  private readonly seenTitleFamilies = new Set<string>();
  private readonly titleFamilyUpdates = new Map<string, number>();
  private readonly promotedTitleFamilies = new Set<string>();
  private seqCounter = 0;

  constructor(options: BotMemoryStoreOptions = {}) {
    this.db = options.db ?? null;
    this.now = options.now ?? (() => Date.now());
    this.secretScanner = defaultP45SecretScanner;
    if (this.db !== null) {
      ensureMemorySqliteSchema(this.db);
      this.seqCounter = loadMemoryStoreState(this.db, {
        notes: this.notes,
        noteRevisions: this.noteRevisions,
        tombstones: this.tombstones,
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
    this.assertNoSecretMaterial(title, body, null);
    const priority = this.validatePriority(input.priority ?? 0);
    const expiresAt = this.validateExpiresAt(input.expiresAt ?? null);
    const pinned = input.pinned === true;

    const key = noteStorageKey(botId, noteId);
    this.assertNotTombstoned(botId, noteId, key);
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

    const record: MutableMemoryNote =
      existing !== undefined
        ? {
            ...existing,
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
            updatedAt: now,
            warnings,
            expiryNoticeEmitted: false,
          }
        : {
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

    const promotionPlan = this.planSkillPromotion(botId, noteId, title, body);
    const expectedRev = this.noteRevisions.get(key) ?? 0;
    const saved = this.persist({
      notes: [
        {
          botId,
          noteId,
          kind: "upsert",
          expectedRev,
          note: record,
        },
      ],
      titleFamilyDelta: promotionPlan.delta,
    });

    this.commitNoteInMemory(key, record, saved.committedNoteRevs.get(key));
    const skillPromotionSuggestion = this.commitTitleFamily(
      promotionPlan,
      saved.committedTitleFamily,
    );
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

    this.assertNoSecretMaterial(title, body, sourceRef);

    let candidateSeq = this.seqCounter;
    let noteId: string;
    let seqUpdated = false;
    if (input.noteId) {
      noteId = assertMemoryId(input.noteId, "noteId");
    } else {
      const next = this.allocateNoteId(botId);
      noteId = next.noteId;
      candidateSeq = next.nextSeq;
      seqUpdated = true;
    }

    const key = noteStorageKey(botId, noteId);
    this.assertNotTombstoned(botId, noteId, key);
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

    const saved = this.persist(
      {
        notes: [
          {
            botId,
            noteId,
            kind: "upsert",
            expectedRev: this.noteRevisions.get(key) ?? 0,
            note: record,
          },
        ],
        runProposalDelta: { sourceRunId, botId },
        updateSeqCounter: seqUpdated,
      },
      candidateSeq,
    );

    this.seqCounter = saved.committedSeqCounter ?? candidateSeq;
    this.commitNoteInMemory(key, record, saved.committedNoteRevs.get(key));
    this.proposalsPerRun.set(sourceRunId, {
      botId,
      count: saved.committedRunProposalCount?.count ?? existingCount + 1,
    });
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

    const key = noteStorageKey(botId, noteId);
    this.assertNotTombstoned(botId, noteId, key);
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
    this.assertNoSecretMaterial(nextTitle, nextBody, record.sourceRef);
    const nextPriority = input.priority !== undefined ? this.validatePriority(input.priority) : 0;
    const nextPinned = input.pinned === true;
    const nextProvenance: MemoryProvenance = edited ? "owner" : "verified";

    this.assertNoteInvariant(nextProvenance, "active");

    const now = this.now();
    const updated: MutableMemoryNote = {
      ...record,
      title: nextTitle,
      body: nextBody,
      bodySha256: sha256Hex(nextBody),
      provenance: nextProvenance,
      status: "active",
      pinned: nextPinned,
      priority: nextPriority,
      expiresAt: edited ? null : now + MEMORY_VERIFIED_TTL_MS,
      updatedAt: now,
      warnings: scanImperativeWarnings(nextTitle, nextBody),
      expiryNoticeEmitted: false,
    };

    const promotionPlan = this.planSkillPromotion(botId, noteId, nextTitle, nextBody);
    const saved = this.persist({
      notes: [
        {
          botId,
          noteId,
          kind: "upsert",
          expectedRev: this.noteRevisions.get(key) ?? 1,
          note: updated,
        },
      ],
      titleFamilyDelta: promotionPlan.delta,
    });

    this.commitNoteInMemory(key, updated, saved.committedNoteRevs.get(key));
    const skillPromotionSuggestion = this.commitTitleFamily(
      promotionPlan,
      saved.committedTitleFamily,
    );
    return { note: this.snapshotNote(updated), skillPromotionSuggestion };
  }

  rejectProposal(input: { readonly botId: string; readonly noteId: string }): MemoryNoteRecord {
    const botId = assertMemoryId(input.botId, "botId");
    const noteId = assertMemoryId(input.noteId, "noteId");
    const key = noteStorageKey(botId, noteId);
    this.assertNotTombstoned(botId, noteId, key);
    const record = this.requireBotNote(botId, noteId);
    if (record.status !== "pending" && record.status !== "quarantined") {
      throw new MemoryNoteError(
        "invalid_note_status",
        `Cannot reject note in status ${record.status}`,
      );
    }
    const updated: MutableMemoryNote = {
      ...record,
      status: "rejected",
      updatedAt: this.now(),
    };
    const saved = this.persist({
      notes: [
        {
          botId,
          noteId,
          kind: "upsert",
          expectedRev: this.noteRevisions.get(key) ?? 1,
          note: updated,
        },
      ],
    });
    this.commitNoteInMemory(key, updated, saved.committedNoteRevs.get(key));
    return this.snapshotNote(updated);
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
    const key = noteStorageKey(botId, noteId);
    this.assertNotTombstoned(botId, noteId, key);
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
    const updated: MutableMemoryNote = {
      ...record,
      status: "active",
      expiresAt: now + ttlMs,
      updatedAt: now,
      expiryNoticeEmitted: false,
    };
    const saved = this.persist({
      notes: [
        {
          botId,
          noteId,
          kind: "upsert",
          expectedRev: this.noteRevisions.get(key) ?? 1,
          note: updated,
        },
      ],
    });
    this.commitNoteInMemory(key, updated, saved.committedNoteRevs.get(key));
    return this.snapshotNote(updated);
  }

  deleteOwnerNote(input: { readonly botId: string; readonly noteId: string }): void {
    const botId = assertMemoryId(input.botId, "botId");
    const noteId = assertMemoryId(input.noteId, "noteId");
    const key = noteStorageKey(botId, noteId);
    this.assertNotTombstoned(botId, noteId, key);
    this.requireBotNote(botId, noteId);
    const saved = this.persist({
      notes: [
        {
          botId,
          noteId,
          kind: "delete",
          expectedRev: this.noteRevisions.get(key) ?? 1,
          forgottenAt: this.now(),
        },
      ],
    });
    this.notes.delete(key);
    this.noteRevisions.delete(key);
    this.tombstones.set(key, saved.committedTombstones.get(key) ?? 1);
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
    this.assertNoSecretMaterial(title, body, sourceRef);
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
    this.assertNotTombstoned(botId, noteId, key);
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
    const saved = this.persist({
      notes: [
        {
          botId,
          noteId,
          kind: "upsert",
          expectedRev: this.noteRevisions.get(key) ?? 0,
          note: mutable,
        },
      ],
    });
    this.commitNoteInMemory(key, mutable, saved.committedNoteRevs.get(key));
    return this.snapshotNote(mutable);
  }

  sweepExpired(at?: number): ExpirySweepResult {
    const clonedByKey = new Map<string, MutableMemoryNote>();
    for (const [key, note] of this.notes.entries()) {
      clonedByKey.set(key, cloneMutableNote(note));
    }
    let nextSeq =
      this.db !== null ? Math.max(this.seqCounter, readMemorySeqCounter(this.db)) : this.seqCounter;
    const result = sweepExpiredNotes(clonedByKey.values(), at ?? this.now(), (prefix) => {
      nextSeq += 1;
      return `${prefix}_${nextSeq}`;
    });

    if (result.expiredNoteIds.length > 0 || result.renewalCards.length > 0) {
      const mutations: MemoryNoteMutation[] = [];
      for (const [key, cloned] of clonedByKey.entries()) {
        const original = this.notes.get(key);
        if (
          original !== undefined &&
          (original.status !== cloned.status ||
            original.updatedAt !== cloned.updatedAt ||
            original.expiryNoticeEmitted !== cloned.expiryNoticeEmitted)
        ) {
          mutations.push({
            botId: cloned.botId,
            noteId: cloned.noteId,
            kind: "upsert",
            expectedRev: this.noteRevisions.get(key) ?? 1,
            note: cloned,
          });
        }
      }

      const saved = this.persist(
        {
          notes: mutations,
          updateSeqCounter: nextSeq !== this.seqCounter,
        },
        nextSeq,
      );

      this.seqCounter = saved.committedSeqCounter ?? nextSeq;
      for (const mutation of mutations) {
        if (!mutation.note) continue;
        const key = noteStorageKey(mutation.botId, mutation.noteId);
        this.commitNoteInMemory(key, mutation.note, saved.committedNoteRevs.get(key));
      }
    }
    return result;
  }

  buildMemoryPack(botId: string, at?: number, tokenCap?: number | null): MemoryPackResult {
    const validBotId = assertMemoryId(botId, "botId");
    const effectiveTokenCap =
      tokenCap !== undefined
        ? tokenCap
        : this.db !== null
          ? readBotMemoryTokenCap(this.db, validBotId)
          : null;
    if (this.isBotProposedActiveDisabled()) {
      const snapshot = [...this.notes.values()];
      markTestOnlyPackBypass(snapshot);
      return buildDeterministicMemoryPack(
        snapshot,
        validBotId,
        at ?? this.now(),
        effectiveTokenCap,
      );
    }
    return buildDeterministicMemoryPack(
      this.notes.values(),
      validBotId,
      at ?? this.now(),
      effectiveTokenCap,
    );
  }

  getNote(botId: string, noteId: string): MemoryNoteRecord | null {
    const validBotId = assertMemoryId(botId, "botId");
    const validNoteId = assertMemoryId(noteId, "noteId");
    const key = noteStorageKey(validBotId, validNoteId);
    if (this.tombstones.has(key)) {
      return null;
    }
    const record = this.notes.get(key);
    return record !== undefined ? this.snapshotNote(record) : null;
  }

  listNotesForBot(botId: string): readonly MemoryNoteRecord[] {
    const validBotId = assertMemoryId(botId, "botId");
    const result: MemoryNoteRecord[] = [];
    for (const [key, note] of this.notes.entries()) {
      if (note.botId === validBotId && !this.tombstones.has(key)) {
        result.push(this.snapshotNote(note));
      }
    }
    result.sort((a, b) => compareCodeUnits(a.noteId, b.noteId));
    return result;
  }

  private assertNoSecretMaterial(title: string, body: string, sourceRef: string | null): void {
    const titleScan = this.secretScanner.scan(title);
    const bodyScan = this.secretScanner.scan(body);
    const refScan = sourceRef !== null ? this.secretScanner.scan(sourceRef) : { clean: true };
    if (!titleScan.clean || !bodyScan.clean || !refScan.clean) {
      throw new MemoryNoteError("invalid_input", "Memory note rejected: secret material detected");
    }
  }

  private assertNotTombstoned(botId: string, noteId: string, key: string): void {
    const tombRev = this.tombstones.get(key);
    if (tombRev !== undefined) {
      throw new MemoryRevisionConflictError(
        `Memory note (${botId}, ${noteId}) was forgotten at rev ${tombRev}`,
      );
    }
  }

  private persist(delta: MemorySaveDelta, seqCounterOverride?: number): SaveMemoryStoreStateResult {
    if (this.db === null) {
      const committedNoteRevs = new Map<string, number>();
      const committedTombstones = new Map<string, number>();
      for (const mutation of delta.notes) {
        const key = noteStorageKey(mutation.botId, mutation.noteId);
        if (mutation.kind === "delete") {
          committedNoteRevs.set(key, 0);
          committedTombstones.set(key, (this.noteRevisions.get(key) ?? 1) + 1);
        } else {
          committedNoteRevs.set(key, (this.noteRevisions.get(key) ?? 0) + 1);
        }
      }
      return { committedNoteRevs, committedTombstones };
    }
    return saveMemoryStoreState(this.db, {
      notes: this.notes,
      proposalsPerRun: this.proposalsPerRun,
      seenTitleFamilies: this.seenTitleFamilies,
      titleFamilyUpdates: this.titleFamilyUpdates,
      promotedTitleFamilies: this.promotedTitleFamilies,
      seqCounter: seqCounterOverride ?? this.seqCounter,
      delta,
      noteRevisions: this.noteRevisions,
      noteStorageKey,
    });
  }

  private commitNoteInMemory(
    key: string,
    record: MutableMemoryNote,
    committedRev: number | undefined,
  ): void {
    this.notes.set(key, record);
    if (committedRev !== undefined && committedRev > 0) {
      this.noteRevisions.set(key, committedRev);
    } else if (committedRev === 0) {
      this.noteRevisions.delete(key);
    } else {
      this.noteRevisions.set(key, (this.noteRevisions.get(key) ?? 0) + 1);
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

  private planSkillPromotion(
    botId: string,
    noteId: string,
    title: string,
    body: string,
  ): {
    readonly botId: string;
    readonly noteId: string;
    readonly normalizedTitle: string;
    readonly familyKey: string;
    readonly numberedStepsCount: number;
    readonly nextUpdateCount: number;
    readonly nextPromoted: boolean;
    readonly delta: MemoryTitleFamilyDelta;
  } {
    const normalizedTitle = normalizeTitleFamily(title);
    const familyKey = JSON.stringify([botId, normalizedTitle]);
    const alreadySeen = this.seenTitleFamilies.has(familyKey);
    const updateCount = alreadySeen ? (this.titleFamilyUpdates.get(familyKey) ?? 0) + 1 : 0;
    const numberedStepsCount = countNumberedSteps(body);
    const willPromoteRepeated =
      numberedStepsCount < MEMORY_SKILL_PROMOTION_STEP_THRESHOLD &&
      updateCount >= MEMORY_SKILL_PROMOTION_UPDATE_THRESHOLD &&
      !this.promotedTitleFamilies.has(familyKey);

    return {
      botId,
      noteId,
      normalizedTitle,
      familyKey,
      numberedStepsCount,
      nextUpdateCount: updateCount,
      nextPromoted: willPromoteRepeated || this.promotedTitleFamilies.has(familyKey),
      delta: {
        familyKey,
        incrementUpdate: alreadySeen,
        promoted: willPromoteRepeated,
      },
    };
  }

  private commitTitleFamily(
    plan: ReturnType<BotMemoryStore["planSkillPromotion"]>,
    dbCommitted?: {
      readonly familyKey: string;
      readonly updateCount: number;
      readonly promoted: boolean;
    },
  ): SkillPromotionSuggestion | null {
    const previouslyPromoted = this.promotedTitleFamilies.has(plan.familyKey);
    this.seenTitleFamilies.add(plan.familyKey);
    const effectiveUpdateCount = dbCommitted?.updateCount ?? plan.nextUpdateCount;
    const effectivePromoted = dbCommitted?.promoted ?? plan.nextPromoted;
    if (effectiveUpdateCount > 0) {
      this.titleFamilyUpdates.set(plan.familyKey, effectiveUpdateCount);
    }
    if (effectivePromoted) {
      this.promotedTitleFamilies.add(plan.familyKey);
    }

    if (plan.numberedStepsCount >= MEMORY_SKILL_PROMOTION_STEP_THRESHOLD) {
      return Object.freeze({
        botId: plan.botId,
        noteId: plan.noteId,
        normalizedTitle: plan.normalizedTitle,
        reason: "numbered_steps",
        numberedStepsCount: plan.numberedStepsCount,
      });
    }
    if (
      effectiveUpdateCount >= MEMORY_SKILL_PROMOTION_UPDATE_THRESHOLD &&
      !previouslyPromoted &&
      effectivePromoted
    ) {
      return Object.freeze({
        botId: plan.botId,
        noteId: plan.noteId,
        normalizedTitle: plan.normalizedTitle,
        reason: "repeated_title_updates",
        titleUpdateCount: effectiveUpdateCount,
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

  private allocateNoteId(botId: string): { readonly noteId: string; readonly nextSeq: number } {
    let seq =
      this.db !== null ? Math.max(this.seqCounter, readMemorySeqCounter(this.db)) : this.seqCounter;
    let candidate: string;
    do {
      seq += 1;
      candidate = `mem_${seq}`;
    } while (
      this.notes.has(noteStorageKey(botId, candidate)) ||
      this.tombstones.has(noteStorageKey(botId, candidate)) ||
      (this.db !== null && noteExistsOrTombstonedInMemoryDb(this.db, botId, candidate))
    );
    return { noteId: candidate, nextSeq: seq };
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
