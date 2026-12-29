export type BotDirectWriteScope = { "mode": "read_only", reason: BotWriteScopeReason, } | { "mode": "workspace_write" } | { "mode": "unavailable", reason: BotWriteScopeReason, blockedBy: string, };

export type BotEffectiveWriteScope = { direct: BotDirectWriteScope, };

export type BotWriteScopeReason = "as_configured" | "repo_tree" | "workspace_unverified";

export type CoverageRetention = "sufficient" | "short" | "unknown" | "not_installed";

export type CreateImprovementReportRequest = { botId: string, conversationId: string, clientMessageId: string, report: ImprovementReportSource, };

export type CreateImprovementReportResponse = { reportId: string, revision: number, messageId: string, };

export type GetImprovementReportResponse = { reportId: string, revision: number, projectId: string, conversationId: string, statusCode: ImprovementReportStatus, candidates: Array<ImprovementCandidateSummary>, selectedCandidateId?: string, };

export type ImprovementCandidateRisk = "low" | "medium" | "high";

export type ImprovementCandidateSummary = { id: string, target: string, task: string, risk: ImprovementCandidateRisk, measurementIds: Array<string>, verdict: RefutationVerdict, reasonCode: string | null, approvalId?: string, handoffStatus?: string, handoffRef?: string, };

export type ImprovementFinding = { check: string, target: string, measurementIds: Array<string>, reasonCode: string, };

export type ImprovementGap = { check: string, target: string, reasonCode: string, };

export type ImprovementMeasurementRecord = { id: string, projectId: string, check: string, target: string, metric: string, unit: string, lowerIsBetter: boolean, before: Observation, after: Observation | null, improvement: number | null, improvementPct: number | null, reproduce: Array<string>, rollback: string, verifiedScope: Array<string>, unverifiedScope: Array<string>, };

export type ImprovementMessageReportRef = { messageId: string, };

export type ImprovementReport = { schema: string, projectId: string, commit: string | null, asOfMs: number, coverage: Array<SourceCoverage>, measurements: Array<ImprovementMeasurementRecord>, findings: Array<ImprovementFinding>, gaps: Array<ImprovementGap>, };

export type ImprovementReportSource = ImprovementMessageReportRef | ImprovementReport;

export type ImprovementReportStatus = "running" | "ready" | "failed";

export type Observation = { commit: string | null, environment: string, inputDigest: string, value: number, samples: number, evidenceRefs: Array<string>, };

export type RefutationVerdict = "proceed" | "keep" | "needs_check";

export type RefuteImprovementCandidateRequest = { candidateId: string, expectedRevision: number, clientMessageId: string, };

export type RefuteImprovementCandidateResponse = { reportId: string, candidateId: string, reviewTurnId: string, };

export type SelectImprovementCandidateRequest = { candidateId: string, expectedRevision: number, clientMessageId: string, };

export type SelectImprovementCandidateResponse = { reportId: string, candidateId: string, approvalId: string, policyEpoch: number, payloadSha256: string, };

export type SourceCoverage = { deviceId: string, sourceId: string, retention: CoverageRetention, missing: Array<Span>, };

export type Span = { fromMs: number, untilMs: number, };
