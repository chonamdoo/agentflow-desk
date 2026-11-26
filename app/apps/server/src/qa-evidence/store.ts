import { randomUUID } from "node:crypto";
import {
  QA_EVIDENCE_SCHEMA_VERSION,
  type QaArtifactRef,
  type QaEvidenceListQuery,
  type QaEvidenceListResponse,
  type QaEvidenceRecord,
  QaEvidenceRecord as QaEvidenceRecordSchema,
  type QaEvidenceSubmitRequest,
  redactSecrets,
} from "@codeden/contracts";
import { and, asc, eq, type SQL, sql } from "drizzle-orm";
import { type Database, type Db, openDatabase } from "../db/client";
import { qaEvidenceRecords } from "../db/schema-qa";
import { badRequest } from "../services/errors";
import {
  assertNoQaEvidenceSecrets,
  evaluateQaEvidenceVerdict,
  hashDeviceSerial,
  readVerifiedQaArtifact,
  verifyQaArtifactsOnDisk,
} from "./verifier";

export type QaImageReadResult =
  | { readonly ok: true; readonly artifact: QaArtifactRef; readonly bytes: Buffer }
  | {
      readonly ok: false;
      readonly status: 404 | 409 | 503;
      readonly code: string;
      readonly message: string;
    };

export interface QaEvidenceCollectorOptions {
  readonly db?: Db;
  readonly artifactRootDir?: string;
  readonly maxRecords?: number;
}

export class QaEvidenceCollector {
  private readonly db: Db;
  private readonly ownedDatabase?: Database;
  private readonly artifactRootDir?: string;
  private readonly maxRecords: number;

  constructor(options: QaEvidenceCollectorOptions = {}) {
    if (options.db) {
      this.db = options.db;
    } else {
      const owned = openDatabase(":memory:");
      this.ownedDatabase = owned;
      this.db = owned.db;
    }
    this.artifactRootDir = options.artifactRootDir;
    this.maxRecords = options.maxRecords ?? 500;
  }

  close(): void {
    this.ownedDatabase?.close();
  }

  submit(
    input: QaEvidenceSubmitRequest,
    submittedBy: string,
    submittedAtIso?: string,
  ): QaEvidenceRecord {
    assertNoQaEvidenceSecrets(input);

    if (this.artifactRootDir && input.artifacts.length > 0) {
      const check = verifyQaArtifactsOnDisk(input.artifacts, this.artifactRootDir);
      if (!check.ok) {
        throw badRequest(`Artifact verification failed: ${check.errors.join("; ")}`);
      }
    }

    const serialHashFromRaw = input.rawDeviceSerial
      ? hashDeviceSerial(input.rawDeviceSerial)
      : null;

    const normalizedDevice = input.device
      ? {
          ...input.device,
          deviceSerialHash: input.device.deviceSerialHash ?? serialHashFromRaw,
        }
      : null;

    const normalizedStoreDecision = input.storeDecision
      ? {
          ...input.storeDecision,
          attribution:
            input.storeDecision.officialNoticeRef && input.storeDecision.noticeDate
              ? input.storeDecision.attribution
              : ("user_reported_unverified" as const),
        }
      : null;

    const normalizedTransitions = input.transitions.map((step) => ({
      ...step,
      ...(step.note ? { note: redactSecrets(step.note).trim() } : {}),
    }));

    const normalizedManual = input.manualVerification
      ? {
          ...input.manualVerification,
          summary: redactSecrets(input.manualVerification.summary).trim(),
        }
      : null;

    const evidenceId = `qa-${randomUUID()}`;
    const submittedAt = submittedAtIso ?? new Date().toISOString();

    const baseRecord = {
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      evidenceId,
      projectId: input.projectId,
      runId: input.runId,
      layer: input.layer,
      hostCli: input.hostCli,
      externalManualHandoff: input.externalManualHandoff,
      submittedBy,
      submittedAt,
      build: { ...input.build },
      device: normalizedDevice,
      triage: input.triage
        ? { ...input.triage, playVersionCodes: [...input.triage.playVersionCodes] }
        : null,
      transitions: normalizedTransitions,
      staticPreflight: input.staticPreflight ? { ...input.staticPreflight } : null,
      manualVerification: normalizedManual,
      storeDecision: normalizedStoreDecision,
      artifacts: input.artifacts.map((artifact) => ({ ...artifact })),
      unverifiedScopeNote: input.unverifiedScopeNote
        ? redactSecrets(input.unverifiedScopeNote).trim()
        : null,
    };

    const verdict = evaluateQaEvidenceVerdict(baseRecord);
    const record: QaEvidenceRecord = {
      ...baseRecord,
      verdict,
    };

    this.db.transaction((tx) => {
      const existing = tx
        .select({ evidenceId: qaEvidenceRecords.evidenceId })
        .from(qaEvidenceRecords)
        .orderBy(asc(qaEvidenceRecords.createdSeq))
        .all();
      const overflow = existing.length - (this.maxRecords - 1);
      if (overflow > 0) {
        for (const stale of existing.slice(0, overflow)) {
          tx.delete(qaEvidenceRecords)
            .where(eq(qaEvidenceRecords.evidenceId, stale.evidenceId))
            .run();
        }
      }

      const maxRow = tx
        .select({
          maxSeq: sql<number>`COALESCE(MAX(${qaEvidenceRecords.createdSeq}), 0)`,
        })
        .from(qaEvidenceRecords)
        .get();
      const nextSeq = (maxRow?.maxSeq ?? 0) + 1;

      tx.insert(qaEvidenceRecords)
        .values({
          evidenceId: record.evidenceId,
          projectId: record.projectId,
          runId: record.runId,
          layer: record.layer,
          hostCli: record.hostCli,
          externalManualHandoff: record.externalManualHandoff,
          submittedBy: record.submittedBy,
          submittedAt: record.submittedAt,
          verdictStatus: record.verdict.status,
          recordJson: JSON.stringify(record),
          createdSeq: nextSeq,
        })
        .run();
    });

    return record;
  }

  /**
   * The captured image behind a record's visual evidence. The bytes are re-read from the artifact
   * root and must hash to the SHA-256 recorded at submit time, or nothing is served.
   */
  readImage(evidenceId: string, artifactId?: string): QaImageReadResult {
    const record = this.getById(evidenceId);
    if (!record) {
      return {
        ok: false,
        status: 404,
        code: "evidence_not_found",
        message: "QA evidence not found",
      };
    }
    const images = record.artifacts.filter((artifact) => artifact.mimeType.startsWith("image/"));
    const artifact =
      artifactId === undefined
        ? (images.find((candidate) => candidate.kind === "moru_screenshot_jpeg") ?? images[0])
        : images.find((candidate) => candidate.artifactId === artifactId);
    if (!artifact) {
      return { ok: false, status: 404, code: "image_not_found", message: "No such image artifact" };
    }
    if (!this.artifactRootDir) {
      return {
        ok: false,
        status: 503,
        code: "artifact_root_unavailable",
        message: "No QA artifact directory is configured on this host",
      };
    }
    const read = readVerifiedQaArtifact(artifact, this.artifactRootDir);
    if (!read.ok) {
      return { ok: false, status: 409, code: "artifact_unverified", message: read.error };
    }
    return { ok: true, artifact, bytes: read.bytes };
  }

  getById(evidenceId: string): QaEvidenceRecord | null {
    const row = this.db
      .select({ recordJson: qaEvidenceRecords.recordJson })
      .from(qaEvidenceRecords)
      .where(eq(qaEvidenceRecords.evidenceId, evidenceId))
      .get();
    if (!row) return null;
    return QaEvidenceRecordSchema.parse(JSON.parse(row.recordJson));
  }

  list(query: QaEvidenceListQuery = {}, generatedAtIso?: string): QaEvidenceListResponse {
    const countsByLayer = {
      release_build: 0,
      android_qa_observation: 0,
      static_preflight: 0,
      manual_verification: 0,
      store_decision: 0,
    };

    const conditions: SQL[] = [];
    if (query.projectId) conditions.push(eq(qaEvidenceRecords.projectId, query.projectId));
    if (query.runId) conditions.push(eq(qaEvidenceRecords.runId, query.runId));
    if (query.layer) conditions.push(eq(qaEvidenceRecords.layer, query.layer));

    const baseQuery = this.db
      .select({ recordJson: qaEvidenceRecords.recordJson })
      .from(qaEvidenceRecords);
    const rows =
      conditions.length > 0
        ? baseQuery
            .where(and(...conditions))
            .orderBy(asc(qaEvidenceRecords.createdSeq))
            .all()
        : baseQuery.orderBy(asc(qaEvidenceRecords.createdSeq)).all();

    const filtered: QaEvidenceRecord[] = [];
    for (const row of rows) {
      const record = QaEvidenceRecordSchema.parse(JSON.parse(row.recordJson));
      const effectiveRecord: QaEvidenceRecord =
        record.layer === "manual_verification" &&
        (query.currentBuildSha || query.currentDeclarationVersion)
          ? {
              ...record,
              verdict: evaluateQaEvidenceVerdict(record, {
                currentBuildSha: query.currentBuildSha,
                currentDeclarationVersion: query.currentDeclarationVersion,
              }),
            }
          : record;

      countsByLayer[effectiveRecord.layer] += 1;
      filtered.push(effectiveRecord);
    }

    return {
      schema: QA_EVIDENCE_SCHEMA_VERSION,
      generatedAt: generatedAtIso ?? new Date().toISOString(),
      records: filtered,
      countsByLayer,
    };
  }
}
