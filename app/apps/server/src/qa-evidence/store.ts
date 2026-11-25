import { randomUUID } from "node:crypto";
import {
  QA_EVIDENCE_SCHEMA_VERSION,
  type QaEvidenceListQuery,
  type QaEvidenceListResponse,
  type QaEvidenceRecord,
  type QaEvidenceSubmitRequest,
  redactSecrets,
} from "@codeden/contracts";
import { badRequest } from "../services/errors";
import {
  assertNoQaEvidenceSecrets,
  evaluateQaEvidenceVerdict,
  hashDeviceSerial,
  verifyQaArtifactsOnDisk,
} from "./verifier";

export interface QaEvidenceCollectorOptions {
  readonly artifactRootDir?: string;
  readonly maxRecords?: number;
}

export class QaEvidenceCollector {
  private readonly records = new Map<string, QaEvidenceRecord>();
  private readonly artifactRootDir?: string;
  private readonly maxRecords: number;

  constructor(options: QaEvidenceCollectorOptions = {}) {
    this.artifactRootDir = options.artifactRootDir;
    this.maxRecords = options.maxRecords ?? 500;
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

    if (this.records.size >= this.maxRecords) {
      const oldestKey = this.records.keys().next().value;
      if (oldestKey !== undefined) this.records.delete(oldestKey);
    }
    this.records.set(evidenceId, record);
    return record;
  }

  getById(evidenceId: string): QaEvidenceRecord | null {
    return this.records.get(evidenceId) ?? null;
  }

  list(query: QaEvidenceListQuery = {}, generatedAtIso?: string): QaEvidenceListResponse {
    const countsByLayer = {
      release_build: 0,
      android_qa_observation: 0,
      static_preflight: 0,
      manual_verification: 0,
      store_decision: 0,
    };
    const filtered: QaEvidenceRecord[] = [];

    for (const record of this.records.values()) {
      if (query.projectId && record.projectId !== query.projectId) continue;
      if (query.runId && record.runId !== query.runId) continue;
      if (query.layer && record.layer !== query.layer) continue;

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
