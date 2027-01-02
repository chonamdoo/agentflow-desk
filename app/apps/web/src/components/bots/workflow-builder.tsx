import type { Project } from "@codeden/contracts";
import {
  PredicateOperatorSchema,
  stableStringify,
  WORKFLOW_PREDICATE_ERROR_CODES,
  type WorkflowPredicate,
  type WorkflowPredicateErrorCode,
  WorkflowPredicateSchema,
  type WorkflowRunSnapshot,
  type WorkflowStepDisplayState,
} from "@codeden/contracts/bots";
import { QueryClientContext, useQuery } from "@tanstack/react-query";
import { useContext, useEffect, useEffectEvent, useMemo, useRef, useState } from "react";
import { useOptionalClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import {
  canonicalizeTimezoneAlias,
  localTimezone,
  toIntlTimeZone,
  zoneObservesDst,
} from "@/lib/cron";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { onLiveEvent, onWorkflowLifecycleEvent } from "@/lib/realtime";
import {
  buildLocalPreviewRequest,
  COMMON_TIMEZONES,
  dstTransitionNote,
  isValidLocalIanaTimezone,
  renderLocalPreviewText,
  type SchedulePreviewBuildResult,
  type SchedulePreviewNotice,
  scheduleValidationMessage,
  timezoneDisplayLabel,
  useSchedulePreview,
} from "@/lib/schedule-preview";
import { useConnectionStore } from "@/stores/connection";
import type { BotPinnedSkillsState } from "../agents/skill-sync-api";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_LIST,
  ToneBadge,
  type ToneKey,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import {
  BotApiError,
  cancelBotWorkflowRun,
  completeBotWorkflowHandoff,
  createBotWorkflowDefinition,
  deleteBotWorkflowDefinition,
  getBotWorkflowRunSteps,
  listBotWorkflowDefinitions,
  listBotWorkflowRuns,
  patchBotWorkflowDefinition,
  runBotWorkflowDefinition,
  type StoredWorkflowStepWeb,
  type WorkflowDefinitionRecordWeb,
  type WorkflowHandoffWeb,
  type WorkflowRunRecordWeb,
  type WorkflowStepExecutionOutputWeb,
  type WorkflowStepExecutionWeb,
  type WorkflowStepWeb,
  type WorkflowTriggerWeb,
} from "./bot-templates-api";
import {
  formatRoutineNextRun,
  normalizeRoutineTimezone,
  SchedulePreviewSurface,
} from "./routine-editor";
import { formatWorkflowStepKindLabel, WorkflowTrialPanel } from "./workflow-trial-panel";
import {
  adoptWorkflowTrial,
  cancelWorkflowTrial,
  confirmWorkflowTrial,
  createWorkflowTrial,
  deleteWorkflowTrial,
  formatWorkflowTrialError,
  getWorkflowTrial,
  getWorkflowTrialTools,
  type WorkflowTrialRecord,
  type WorkflowTrialToolCatalog,
} from "./workflow-trials-api";

export interface WorkflowBuilderProps {
  readonly botId: string;
  readonly estopActive?: boolean;
  readonly bootHold?: boolean;
  readonly readOnly?: boolean;
  readonly availableBots?: ReadonlyArray<{
    readonly botId: string;
    readonly name: string;
  }>;
  readonly availableSkills?: ReadonlyArray<{
    readonly skillId: string;
    readonly name: string;
    readonly withdrawn?: {
      readonly reason: string;
      readonly replacement: string | null;
    } | null;
  }>;
  readonly skillsState?: BotPinnedSkillsState;
  readonly onDefinitionsChanged?: (workflows: readonly WorkflowDefinitionRecordWeb[]) => void;
}

const STEP_KIND_OPTIONS: ReadonlyArray<{
  readonly kind: WorkflowStepWeb["kind"];
  readonly label: string;
}> = [
  { kind: "check", label: "사전 확인 (check)" },
  { kind: "file", label: "파일 읽기/쓰기 (file)" },
  { kind: "tabular_query", label: "표 데이터 조회 (tabular_query)" },
  { kind: "extract", label: "값 추출 (extract)" },
  { kind: "connector_read", label: "커넥터 조회 (connector_read)" },
  { kind: "decide_rule", label: "분기 규칙 (decide_rule)" },
  { kind: "code", label: "코드 실행 (code)" },
  { kind: "ai", label: "AI 단계 (ai)" },
  { kind: "bot_turn", label: "봇 한 번 답변 (bot_turn)" },
  { kind: "review", label: "검토 (review)" },
  { kind: "ask_owner", label: "사람에게 묻기 (ask_owner)" },
  { kind: "delegate_af", label: "코드 작업 맡기기 (delegate_af)" },
];

const KNOWN_STEP_KINDS = new Set<string>(STEP_KIND_OPTIONS.map((opt) => opt.kind));

function isTerminalRunStatus(status: string): boolean {
  return status === "SUCCEEDED" || status === "FAILED" || status === "CANCELLED";
}

function resolveDisplayStateBadge(
  displayState: WorkflowStepDisplayState,
  lang: "ko" | "en",
): { readonly tone: ToneKey; readonly label: string } {
  switch (displayState) {
    case "succeeded":
      return { tone: "done", label: lang === "ko" ? "완료" : "Succeeded" };
    case "failed":
      return { tone: "failed", label: lang === "ko" ? "실패" : "Failed" };
    case "running":
      return { tone: "running", label: lang === "ko" ? "실행 중" : "Running" };
    case "skipped":
      return { tone: "idle", label: lang === "ko" ? "건너뜀" : "Skipped" };
    case "not_run":
      return { tone: "idle", label: lang === "ko" ? "실행 안 함" : "Not run" };
    case "awaiting_approval":
      return { tone: "needs", label: lang === "ko" ? "승인 대기" : "Awaiting approval" };
    case "cancelled":
      return { tone: "idle", label: lang === "ko" ? "중단됨" : "Cancelled" };
  }
}

function useWorkflowTrialMutationAccess(readOnly: boolean): {
  readonly isReadOnly: boolean;
  readonly canMutateTrials: boolean;
} {
  const client = useOptionalClient();
  const queryClient = useContext(QueryClientContext);
  const hostKey = useConnectionStore((s) => s.hostInstanceId ?? "local");
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const draftScope = useConnectionStore((s) => s.draftScope);
  const session = useQuery(
    {
      queryKey: ["auth", "status", "owner-settings", hostKey],
      queryFn: ({ signal }) => {
        if (!client) return Promise.resolve({ authenticated: false });
        return client.diagnostics.getRealtimeAuthContext({ signal });
      },
      enabled: Boolean(client && queryClient),
      staleTime: 30_000,
      retry: false,
    },
    queryClient ?? undefined,
  );
  const isReadOnly = readOnly || viewOnly || session.data?.scope === "mobile:readonly";
  if (isReadOnly) return { isReadOnly: true, canMutateTrials: false };
  if ((draftScope && draftScope.deviceId !== null) || session.data?.deviceId) {
    return { isReadOnly: false, canMutateTrials: false };
  }
  if (client && queryClient && !session.data && draftScope === null) {
    return { isReadOnly: false, canMutateTrials: false };
  }
  if (session.data && session.data.mode !== "loopback" && session.data.mode !== "ssh-attach") {
    return { isReadOnly: false, canMutateTrials: false };
  }
  return { isReadOnly: false, canMutateTrials: true };
}

const EMPTY_PROJECTS: readonly Project[] = [];

interface WorkflowRunDisplay {
  readonly tone: ToneKey;
  readonly label: string;
  readonly afRunId?: string;
  readonly reason?: string;
}

function hasUnsupportedWorkflowStep(
  def: WorkflowDefinitionRecordWeb,
  handoffStepsAvailable: boolean,
): boolean {
  return !handoffStepsAvailable && hasDelegateAfStep(def);
}

function resolveWorkflowRunDisplay(
  run: WorkflowRunRecordWeb,
  definitions: readonly WorkflowDefinitionRecordWeb[],
  inspectedStepsForRun: readonly WorkflowStepExecutionWeb[] | null,
  t: (key: MessageKey) => string,
): WorkflowRunDisplay {
  const activeDelegation =
    run.delegation && run.delegation.stepIndex === run.currentStepIndex
      ? run.delegation
      : undefined;
  switch (run.status) {
    case "CANCELLED":
      return { tone: "refusal", label: `CANCELLED · ${t("bots.workflows.status.cancelled")}` };
    case "FAILED":
      if (activeDelegation) {
        return {
          tone: "failed",
          label: `FAILED · ${t("bots.workflows.status.delegationFailed")}`,
          afRunId: activeDelegation.afRunId,
          reason: activeDelegation.reason,
        };
      }
      return { tone: "failed", label: "FAILED" };
    case "NEEDS_YOU":
      return {
        tone: "needs",
        label: `NEEDS_YOU · ${t("bots.workflows.status.needsYou")}`,
        afRunId: activeDelegation?.afRunId,
        reason: activeDelegation?.reason,
      };
    case "WAITING_HANDOFF":
      return {
        tone: "needs",
        label: `WAITING_HANDOFF · ${t("bots.workflows.status.waitingHandoff")}`,
      };
    case "PENDING":
      return { tone: "running", label: `PENDING · ${t("bots.workflows.status.pending")}` };
    case "RUNNING": {
      if (!activeDelegation) {
        return { tone: "running", label: `RUNNING · ${t("bots.workflows.status.running")}` };
      }
      if (activeDelegation.verificationPending) {
        return {
          tone: "needs",
          label: `RUNNING · ${t("bots.workflows.status.verificationPending")}`,
          afRunId: activeDelegation.afRunId,
          reason: activeDelegation.reason,
        };
      }
      if (activeDelegation.delegationStatus === "PENDING") {
        return {
          tone: "running",
          label: `RUNNING · ${t("bots.workflows.status.delegationPending")}`,
          afRunId: activeDelegation.afRunId,
        };
      }
      if (
        activeDelegation.delegationStatus === "SUBMITTED" ||
        activeDelegation.delegationStatus === "RUNNING"
      ) {
        return {
          tone: "running",
          label: `RUNNING · ${t("bots.workflows.status.delegationRunning")}`,
          afRunId: activeDelegation.afRunId,
        };
      }
      if (activeDelegation.delegationStatus === "NEEDS_YOU") {
        return {
          tone: "needs",
          label: `RUNNING · ${t("bots.workflows.status.needsYou")}`,
          afRunId: activeDelegation.afRunId,
          reason: activeDelegation.reason,
        };
      }
      if (activeDelegation.delegationStatus === "FAILED") {
        return {
          tone: "failed",
          label: `RUNNING · ${t("bots.workflows.status.delegationFailed")}`,
          afRunId: activeDelegation.afRunId,
          reason: activeDelegation.reason,
        };
      }
      if (activeDelegation.delegationStatus === "CANCELLED") {
        return {
          tone: "refusal",
          label: `RUNNING · ${t("bots.workflows.status.cancelled")}`,
          afRunId: activeDelegation.afRunId,
        };
      }
      return {
        tone: "running",
        label: `RUNNING · ${t("bots.workflows.status.running")}`,
        afRunId: activeDelegation.afRunId,
      };
    }
    case "SUCCEEDED": {
      const verifiedSet = new Set(run.verifiedStepIndexes ?? []);
      if (inspectedStepsForRun !== null) {
        const delegateStepIndexes = [
          ...new Set(
            inspectedStepsForRun.filter((s) => s.kind === "delegate_af").map((s) => s.stepIndex),
          ),
        ];
        if (delegateStepIndexes.length > 0) {
          const allVerified = delegateStepIndexes.every((idx) => verifiedSet.has(idx));
          return allVerified
            ? { tone: "done", label: `SUCCEEDED · ${t("bots.workflows.status.verifiedSucceeded")}` }
            : { tone: "needs", label: t("bots.workflows.status.legacyUnverifiedSucceeded") };
        }
      }
      const matchedDef = findMatchingDefinition(run, definitions);
      if (matchedDef) {
        if (hasDelegateAfStep(matchedDef)) {
          const defDelegateIndexes = matchedDef.definition.steps
            .map((step, idx) => (step.kind === "delegate_af" ? idx : -1))
            .filter((idx) => idx >= 0);
          const allVerified =
            run.verifiedStepIndexes !== undefined &&
            defDelegateIndexes.every((idx) => verifiedSet.has(idx));
          return allVerified
            ? { tone: "done", label: `SUCCEEDED · ${t("bots.workflows.status.verifiedSucceeded")}` }
            : { tone: "needs", label: t("bots.workflows.status.legacyUnverifiedSucceeded") };
        }
        return { tone: "done", label: "SUCCEEDED" };
      }
      if (isRoutineLinkedWorkflowRun(run)) {
        return { tone: "done", label: "SUCCEEDED" };
      }
      if (
        run.verifiedStepIndexes !== undefined &&
        run.verifiedStepIndexes.length >= run.stepCount
      ) {
        return {
          tone: "done",
          label: `SUCCEEDED · ${t("bots.workflows.status.verifiedSucceeded")}`,
        };
      }
      return { tone: "needs", label: "기록상 완료 · 검증 정보 없음" };
    }
    default:
      return { tone: "running", label: run.status };
  }
}

type PredicateOp = WorkflowPredicate["op"];

type PredicateValueType = "string" | "number" | "boolean" | "null" | "json";

type PredicateValueDraft =
  | { readonly type: "missing" }
  | { readonly type: "forbidden" }
  | { readonly type: "string"; readonly text: string }
  | { readonly type: "number"; readonly text: string }
  | { readonly type: "boolean"; readonly value: boolean }
  | { readonly type: "null" }
  | { readonly type: "json"; readonly text: string };

interface PredicateDraft {
  readonly stateKey: string;
  readonly op: PredicateOp | "";
  readonly expected: PredicateValueDraft;
}

interface WorkflowStepDraft {
  readonly id: string;
  readonly step: StoredWorkflowStepWeb;
  readonly predicateDraft?: PredicateDraft;
  readonly predicateError?: string;
}

const PREDICATE_OPERATORS: readonly PredicateOp[] = [
  "equals",
  "not_equals",
  "gt",
  "gte",
  "lt",
  "lte",
  "exists",
  "non_empty",
];

const PREDICATE_ERROR_CODE_KEY_MAP: Readonly<Record<WorkflowPredicateErrorCode, MessageKey>> = {
  E_WORKFLOW_PREDICATE_INVALID: "bots.workflows.error.E_WORKFLOW_PREDICATE_INVALID",
  E_WORKFLOW_PREDICATE_STATE_MISSING: "bots.workflows.error.E_WORKFLOW_PREDICATE_STATE_MISSING",
  E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER:
    "bots.workflows.error.E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER",
};

const PREDICATE_ERROR_I18N_KEYS: ReadonlyMap<string, MessageKey> = new Map<string, MessageKey>([
  ...WORKFLOW_PREDICATE_ERROR_CODES.map((code): readonly [string, MessageKey] => [
    code,
    PREDICATE_ERROR_CODE_KEY_MAP[code],
  ]),
  ["E_WORKFLOW_CHECK_FAILED", "bots.workflows.error.E_WORKFLOW_CHECK_FAILED"],
]);

let draftSequence = 0;

function nextDraftId(): string {
  draftSequence += 1;
  return `wf_step_draft_${draftSequence}`;
}

function isEqualityOp(op: PredicateOp | ""): boolean {
  return op === "equals" || op === "not_equals";
}

function isNumericOp(op: PredicateOp | ""): boolean {
  return op === "gt" || op === "gte" || op === "lt" || op === "lte";
}

function isUnaryOp(op: PredicateOp | ""): boolean {
  return op === "exists" || op === "non_empty";
}

function toExpectedDraftFromValue(value: unknown): PredicateValueDraft {
  if (value === null) {
    return { type: "null" };
  }
  if (typeof value === "boolean") {
    return { type: "boolean", value };
  }
  if (typeof value === "number" && Number.isFinite(value)) {
    return { type: "number", text: String(value) };
  }
  if (typeof value === "string") {
    return { type: "string", text: value };
  }
  if (typeof value === "object") {
    try {
      return { type: "json", text: JSON.stringify(value) };
    } catch {
      return { type: "missing" };
    }
  }
  return { type: "missing" };
}

function toPredicateDraft(predicate: WorkflowPredicate): PredicateDraft {
  const { stateKey, op } = predicate;
  if (op === "exists" || op === "non_empty") {
    return { stateKey, op, expected: { type: "forbidden" } };
  }
  return { stateKey, op, expected: toExpectedDraftFromValue(predicate.expected) };
}

function toStoredStepDraft(
  step: StoredWorkflowStepWeb,
  legacyErrorMessage: string,
): WorkflowStepDraft {
  if (step.kind !== "check" && step.kind !== "decide_rule") {
    return { id: nextDraftId(), step };
  }
  const parsed = WorkflowPredicateSchema.safeParse(step.predicate);
  if (parsed.success) {
    return {
      id: nextDraftId(),
      step,
      predicateDraft: toPredicateDraft(parsed.data),
    };
  }
  const raw =
    step.predicate && typeof step.predicate === "object" && !Array.isArray(step.predicate)
      ? (step.predicate as Record<string, unknown>)
      : {};
  const stateKey = typeof raw.stateKey === "string" ? raw.stateKey : "";
  const parsedOp = PredicateOperatorSchema.safeParse(raw.op);
  const op: PredicateOp | "" = parsedOp.success ? parsedOp.data : "";
  const hasExpected = Object.hasOwn(raw, "expected");
  const expected: PredicateValueDraft = isUnaryOp(op)
    ? { type: "forbidden" }
    : isNumericOp(op)
      ? hasExpected && typeof raw.expected === "number" && Number.isFinite(raw.expected)
        ? { type: "number", text: String(raw.expected) }
        : { type: "number", text: "" }
      : isEqualityOp(op) && hasExpected
        ? toExpectedDraftFromValue(raw.expected)
        : { type: "missing" };
  return {
    id: nextDraftId(),
    step,
    predicateDraft: { stateKey, op, expected },
    predicateError: legacyErrorMessage,
  };
}

function changePredicateOp(draft: PredicateDraft, nextOp: PredicateOp): PredicateDraft {
  if (isUnaryOp(nextOp)) {
    return { ...draft, op: nextOp, expected: { type: "forbidden" } };
  }
  if (isNumericOp(nextOp)) {
    return {
      ...draft,
      op: nextOp,
      expected: draft.expected.type === "number" ? draft.expected : { type: "number", text: "" },
    };
  }
  if (isUnaryOp(draft.op) || draft.op === "") {
    return { ...draft, op: nextOp, expected: { type: "missing" } };
  }
  return { ...draft, op: nextOp };
}

function changePredicateValueType(nextType: PredicateValueType | "missing"): PredicateValueDraft {
  switch (nextType) {
    case "string":
      return { type: "string", text: "" };
    case "number":
      return { type: "number", text: "" };
    case "boolean":
      return { type: "boolean", value: true };
    case "null":
      return { type: "null" };
    case "json":
      return { type: "json", text: "{}" };
    case "missing":
      return { type: "missing" };
  }
}

function parsePredicateValue(draft: PredicateValueDraft, t: (key: MessageKey) => string): unknown {
  switch (draft.type) {
    case "string":
      return draft.text;
    case "boolean":
      return draft.value;
    case "null":
      return null;
    case "number": {
      const text = draft.text.trim();
      if (!/^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?$/.test(text)) {
        throw new Error(t("bots.workflows.predicate.error.numberInvalid"));
      }
      const value = Number(text);
      if (!Number.isFinite(value)) {
        throw new Error(t("bots.workflows.predicate.error.numberNotFinite"));
      }
      return value;
    }
    case "json": {
      let value: unknown;
      try {
        value = JSON.parse(draft.text);
      } catch {
        throw new Error(t("bots.workflows.predicate.error.jsonInvalid"));
      }
      if (value === null || typeof value !== "object") {
        throw new Error(t("bots.workflows.predicate.error.jsonInvalid"));
      }
      return value;
    }
    case "missing":
      throw new Error(t("bots.workflows.predicate.error.expectedRequired"));
    case "forbidden":
      throw new Error(t("bots.workflows.predicate.error.expectedForbidden"));
  }
}

function buildPredicate(draft: PredicateDraft, t: (key: MessageKey) => string): WorkflowPredicate {
  const keyLength = Array.from(draft.stateKey.trim()).length;
  if (keyLength < 1 || keyLength > 128) {
    throw new Error(t("bots.workflows.predicate.error.stateKeyRequired"));
  }
  const parsedOp = PredicateOperatorSchema.safeParse(draft.op);
  if (!parsedOp.success) {
    throw new Error(t("bots.workflows.predicate.error.legacyInvalid"));
  }
  const base = {
    stateKey: draft.stateKey,
    op: parsedOp.data,
  };
  if (isUnaryOp(parsedOp.data)) {
    return WorkflowPredicateSchema.parse(base);
  }
  return WorkflowPredicateSchema.parse({
    ...base,
    expected: parsePredicateValue(draft.expected, t),
  });
}

const differs = (a: unknown, b: unknown) => stableStringify(a) !== stableStringify(b);

function reconcileDecideRuleTargets(
  prevDrafts: readonly WorkflowStepDraft[],
  nextDrafts: readonly WorkflowStepDraft[],
): WorkflowStepDraft[] {
  const prevIndexById = new Map<string, number>();
  prevDrafts.forEach((draft, idx) => {
    prevIndexById.set(draft.id, idx);
  });
  const nextIndexById = new Map<string, number>();
  nextDrafts.forEach((draft, idx) => {
    nextIndexById.set(draft.id, idx);
  });

  return nextDrafts.map((draft, nextIdx) => {
    if (draft.step.kind !== "decide_rule") return draft;
    const prevIdx = prevIndexById.get(draft.id);
    if (prevIdx === undefined) return draft;

    const remapTarget = (rawTarget: unknown): number | undefined => {
      if (typeof rawTarget !== "number" || !Number.isInteger(rawTarget)) {
        return undefined;
      }
      if (rawTarget <= prevIdx || rawTarget > prevDrafts.length) {
        return undefined;
      }
      if (rawTarget === prevDrafts.length) {
        return nextDrafts.length;
      }
      const targetDraft = prevDrafts[rawTarget];
      if (!targetDraft) return undefined;
      const mappedIdx = nextIndexById.get(targetDraft.id);
      if (mappedIdx === undefined || mappedIdx <= nextIdx) {
        return undefined;
      }
      return mappedIdx;
    };

    const nextThen = remapTarget(draft.step.thenNextIndex);
    const nextElse = remapTarget(draft.step.elseNextIndex);
    if (nextThen === draft.step.thenNextIndex && nextElse === draft.step.elseNextIndex) {
      return draft;
    }
    return {
      ...draft,
      step: {
        ...draft.step,
        thenNextIndex: nextThen,
        elseNextIndex: nextElse,
      },
    };
  });
}

function readStepExecutionOutput(
  step: WorkflowStepExecutionWeb,
): WorkflowStepExecutionOutputWeb | null {
  if (step.output && typeof step.output === "object" && !Array.isArray(step.output)) {
    return step.output;
  }
  if (!step.outputJson) return null;
  try {
    const parsed: unknown = JSON.parse(step.outputJson);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return parsed as WorkflowStepExecutionOutputWeb;
    }
  } catch {
    return null;
  }
  return null;
}

function createDefaultStep(
  kind: WorkflowStepWeb["kind"],
  index: number,
  defaultRepoId?: string,
  defaultBotId?: string,
): WorkflowStepWeb {
  const stepName = `${kind}_${index + 1}`;
  switch (kind) {
    case "check":
      return {
        kind: "check",
        stepName,
        predicate: { stateKey: "ready", op: "equals", expected: true },
        outputKey: `check_${index + 1}`,
      };
    case "file":
      return {
        kind: "file",
        stepName,
        relPath: "notes/summary.md",
        mode: "read",
        outputKey: `file_${index + 1}`,
      };
    case "tabular_query":
      return {
        kind: "tabular_query",
        stepName,
        inputFormat: "csv",
        sourceStateKey: "tableData",
        sql: "SELECT COUNT(*) AS cnt FROM input",
        outputKey: `query_${index + 1}`,
      };
    case "extract":
      return {
        kind: "extract",
        stepName,
        sourceStateKey: "input",
        pointer: "/summary",
        valueType: "string",
        outputKey: `extract_${index + 1}`,
      };
    case "connector_read":
      return {
        kind: "connector_read",
        stepName,
        connectorId: "github",
        operation: "list_issues",
        params: {},
        outputKey: `conn_${index + 1}`,
      };
    case "decide_rule":
      return {
        kind: "decide_rule",
        stepName,
        predicate: { stateKey: "ready", op: "equals", expected: true },
        thenNextIndex: index + 1,
        elseNextIndex: index + 1,
      };
    case "code":
      return {
        kind: "code",
        stepName,
        command: "links.check",
        sourceStateKey: "input",
        outputKey: `code_${index + 1}`,
      };
    case "ai":
      return {
        kind: "ai",
        stepName,
        goalPrompt: "입력 자료를 요약해 주세요.",
        inputStateKeys: [],
        outputKey: `ai_${index + 1}`,
      };
    case "bot_turn":
      return {
        kind: "bot_turn",
        stepName,
        assigneeBotId: defaultBotId && defaultBotId.length > 0 ? defaultBotId : "bot_default",
        goalPrompt: "지정된 입력을 바탕으로 JSON 객체로 답변해 주세요.",
        inputStateKeys: [],
        outputKey: `bot_turn_${index + 1}`,
      };
    case "review":
      return {
        kind: "review",
        stepName,
        goalPrompt: "산출물이 기준에 맞는지 검토해 주세요.",
        inputStateKeys: [],
        outputKey: `review_${index + 1}`,
        approvalLabel: "승인/거절 필요",
      };
    case "ask_owner":
      return {
        kind: "ask_owner",
        stepName,
        question: "다음 단계로 진행할까요?",
        inputStateKeys: [],
        outputKey: `owner_${index + 1}`,
        approvalLabel: "승인/거절 필요",
      };
    case "delegate_af":
      return {
        kind: "delegate_af",
        stepName,
        repoId: defaultRepoId && defaultRepoId.length > 0 ? defaultRepoId : "default-repo",
        taskSummary: "코딩 작업 내용을 입력해 주세요.",
        inputStateKeys: [],
        outputKey: `af_${index + 1}`,
        approvalLabel: "코딩 위임 실행 승인",
      };
  }
}

const DELEGATE_UNAVAILABLE_MESSAGE = "코딩 위임을 아직 실행할 수 없습니다.";

function hasDelegateAfStep(def: WorkflowDefinitionRecordWeb): boolean {
  return def.definition.steps.some((step) => step.kind === "delegate_af");
}

function findMatchingDefinition(
  run: WorkflowRunRecordWeb,
  definitions: readonly WorkflowDefinitionRecordWeb[],
): WorkflowDefinitionRecordWeb | undefined {
  if (typeof run.definitionSha256 !== "string" || run.definitionSha256.length === 0) {
    return undefined;
  }
  return definitions.find(
    (def) =>
      def.botId === run.botId &&
      def.workflowId === run.workflowId &&
      def.version === run.definitionVersion &&
      def.definitionSha256 === run.definitionSha256,
  );
}

function isRoutineLinkedWorkflowRun(run: WorkflowRunRecordWeb): boolean {
  if (
    run.stepCount !== 1 ||
    typeof run.definitionSha256 !== "string" ||
    run.definitionSha256.length === 0 ||
    run.definitionSha256 !== run.stateSha256 ||
    typeof run.stateJson !== "string"
  ) {
    return false;
  }
  try {
    const parsed = JSON.parse(run.stateJson) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return false;
    }
    const record = parsed as Record<string, unknown>;
    return (
      typeof record.botRunId === "string" &&
      record.botRunId.length > 0 &&
      record.workflowId === run.workflowId
    );
  } catch {
    return false;
  }
}

function resolveStepStatusBadge(
  step: WorkflowStepExecutionWeb,
  verifiedSet: ReadonlySet<number>,
  t: (key: MessageKey) => string,
): {
  readonly tone: ToneKey;
  readonly label: string;
  readonly verified?: boolean;
} {
  if (step.kind === "delegate_af" && step.status === "succeeded") {
    if (verifiedSet.has(step.stepIndex)) {
      return {
        tone: "done",
        label: `${step.status} · ${t("bots.workflows.delegation.stepVerified")}`,
        verified: true,
      };
    }
    return { tone: "needs", label: "승인 기록 · 코딩 검증 미확인", verified: false };
  }
  if (step.status === "succeeded") {
    return { tone: "done", label: step.status };
  }
  if (step.status === "failed") {
    return { tone: "failed", label: step.status };
  }
  return { tone: "needs", label: step.status };
}

function formatWorkflowError(err: unknown, fallback: string): string {
  if (err instanceof BotApiError) {
    if (
      (err.code === "capability_unavailable" && err.capability === "bots.workflow_handoff_steps") ||
      err.code === "af_delegate_not_implemented"
    ) {
      return DELEGATE_UNAVAILABLE_MESSAGE;
    }
    switch (err.code) {
      case "handoff_stale_step":
        return "작업 흐름이 변경되었습니다. 새 실행을 시작해 주세요.";
      case "handoff_stale_generation":
        return "이 승인 요청은 더 이상 유효하지 않습니다.";
      case "workflow_state_conflict":
        return "저장된 실행 상태를 확인할 수 없습니다. 실행 기록을 확인해 주세요.";
      case "invalid_workflow_run":
        return "실행 입력을 확인해 주세요.";
      case "workflow_run_terminal":
        return "이미 종료된 실행입니다.";
      default:
        return err.message;
    }
  }
  return err instanceof Error ? err.message : fallback;
}

function createDefaultStepDraft(
  kind: WorkflowStepWeb["kind"],
  index: number,
  defaultRepoId?: string,
  defaultBotId?: string,
): WorkflowStepDraft {
  const step = createDefaultStep(kind, index, defaultRepoId, defaultBotId);
  if (step.kind === "check" || step.kind === "decide_rule") {
    return {
      id: nextDraftId(),
      step,
      predicateDraft: toPredicateDraft(step.predicate),
    };
  }
  return { id: nextDraftId(), step };
}

const openPanels = new Set<{ readonly botId: string; readonly reload: () => Promise<void> }>();

const reloadOpenPanels = (botId: string) =>
  Promise.all([...openPanels].filter((panel) => panel.botId === botId).map((p) => p.reload()));

export function WorkflowBuilder(props: WorkflowBuilderProps) {
  return <SingleBotWorkflowBuilder key={props.botId} {...props} />;
}

function SingleBotWorkflowBuilder({
  botId,
  estopActive = false,
  bootHold = false,
  readOnly = false,
  availableBots = [],
  availableSkills = [],
  skillsState,
  onDefinitionsChanged,
}: WorkflowBuilderProps) {
  const { lang, t } = useI18n();
  const defaultTimezone = useMemo(() => normalizeRoutineTimezone(localTimezone()), []);
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const projects = useOptionalSnapshotData((s) => s.projects, EMPTY_PROJECTS);
  const { isReadOnly, canMutateTrials } = useWorkflowTrialMutationAccess(readOnly);
  const handoffStepsAvailable = isCapabilityAvailable(capabilities, "bots.workflow_handoff_steps");
  const triggersSkillsAvailable = isCapabilityAvailable(
    capabilities,
    "bots.workflow_triggers_skills",
  );
  const workflowTrialsAvailable = isCapabilityAvailable(capabilities, "bots.workflow_trials");
  const visibleStepKindOptions = STEP_KIND_OPTIONS.filter(
    (opt) =>
      (opt.kind !== "delegate_af" || handoffStepsAvailable) &&
      ((opt.kind !== "extract" && opt.kind !== "bot_turn") || workflowTrialsAvailable),
  );
  const [definitions, setDefinitions] = useState<WorkflowDefinitionRecordWeb[]>([]);
  const [runs, setRuns] = useState<WorkflowRunRecordWeb[]>([]);
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<WorkflowDefinitionRecordWeb | null>(null);
  const [nameDraft, setNameDraft] = useState("");
  const [descDraft, setDescDraft] = useState("");
  const [triggerType, setTriggerType] = useState<WorkflowTriggerWeb["type"]>("manual");
  const [triggerCron, setTriggerCron] = useState("0 9 * * 1-5");
  const [triggerTimezone, setTriggerTimezone] = useState(defaultTimezone);
  const [selectedSkills, setSelectedSkills] = useState<string[]>([]);
  const [stepsDraft, setStepsDraft] = useState<WorkflowStepDraft[]>(() => [
    createDefaultStepDraft("check", 0),
    createDefaultStepDraft("ask_owner", 1),
  ]);
  const [newStepKind, setNewStepKind] = useState<WorkflowStepWeb["kind"]>("check");
  const activeStepKind = visibleStepKindOptions.some((opt) => opt.kind === newStepKind)
    ? newStepKind
    : (visibleStepKindOptions[0]?.kind ?? "check");
  const [dryRunSummary, setDryRunSummary] = useState<string | null>(null);
  const [inspectedRunId, setInspectedRunId] = useState<string | null>(null);
  const [inspectedRun, setInspectedRun] = useState<WorkflowRunRecordWeb | null>(null);
  const [inspectedRunStatus, setInspectedRunStatus] = useState<string | null>(null);
  const [inspectedSnapshot, setInspectedSnapshot] = useState<WorkflowRunSnapshot | null>(null);
  const [inspectedSteps, setInspectedSteps] = useState<readonly WorkflowStepExecutionWeb[]>([]);
  const [inspectedHandoffs, setInspectedHandoffs] = useState<readonly WorkflowHandoffWeb[]>([]);
  const [activeTrial, setActiveTrial] = useState<WorkflowTrialRecord | null>(null);
  const [trialTools, setTrialTools] = useState<WorkflowTrialToolCatalog | null>(null);
  const [trialToolsLoading, setTrialToolsLoading] = useState(false);
  const [trialBusy, setTrialBusy] = useState(false);
  const [trialCancelling, setTrialCancelling] = useState(false);
  const [trialError, setTrialError] = useState<string | null>(null);
  const [trialNotice, setTrialNotice] = useState<string | null>(null);
  const [trialRunImmediately, setTrialRunImmediately] = useState(true);
  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const blockedByGuard = estopActive || bootHold;

  const mounted = useRef(false);
  const startedLoad = useRef(0);
  const appliedLoad = useRef(0);
  const startedRunsLoad = useRef(0);
  const runsLoadWhenAsked = useRef(0);
  const appliedRunsLoad = useRef(0);
  const startedInspect = useRef(0);
  const appliedInspect = useRef(0);
  const startedTrialLoad = useRef(0);
  const appliedTrialLoad = useRef(0);
  const startedTrialToolsLoad = useRef(0);
  const trialSessionEpochRef = useRef(0);
  const trialFetchAbortRef = useRef<AbortController | null>(null);
  const activeTrialIdRef = useRef<string | null>(null);
  const activeTrialGenerationRef = useRef(0);
  const activeTrialRevisionRef = useRef(0);
  const trialToolsRef = useRef<WorkflowTrialToolCatalog | null>(null);
  trialToolsRef.current = trialTools;
  const inspectedRunIdRef = useRef<string | null>(null);
  const knownRunIdsRef = useRef(new Set<string>());
  knownRunIdsRef.current = new Set(runs.map((r) => r.workflowRunId));
  const runsRefreshInFlight = useRef(false);
  const runsRefreshPending = useRef(false);
  const pendingRefreshRunIds = useRef(new Set<string>());
  const pendingRefreshAll = useRef(false);
  const [loadFailed, setLoadFailed] = useState(false);

  const inspectRun = async (runId: string, opts?: { readonly preserveError?: boolean }) => {
    const seq = ++startedInspect.current;
    const runsSnapshotAtStart = startedRunsLoad.current;
    try {
      const details = await getBotWorkflowRunSteps(runId);
      if (!mounted.current || seq < appliedInspect.current) return;
      appliedInspect.current = seq;
      inspectedRunIdRef.current = runId;
      setInspectedRunId(runId);
      setInspectedRun(details.workflowRun ?? null);
      setInspectedRunStatus(details.workflowRun?.status ?? null);
      setInspectedSnapshot(details.snapshot ?? null);
      setInspectedSteps(details.steps);
      setInspectedHandoffs(details.handoffs);
      if (details.workflowRun && appliedRunsLoad.current <= runsSnapshotAtStart) {
        setRuns((prev) =>
          prev.some((r) => r.workflowRunId === details.workflowRun.workflowRunId)
            ? prev.map((r) =>
                r.workflowRunId === details.workflowRun.workflowRunId &&
                details.workflowRun.updatedAt >= r.updatedAt
                  ? details.workflowRun
                  : r,
              )
            : prev,
        );
      }
    } catch (err) {
      if (seq === startedInspect.current && !opts?.preserveError) {
        setErrorMsg(formatWorkflowError(err, "단계 기록을 불러오지 못했습니다."));
      }
    }
  };

  const reload = async () => {
    const load = ++startedLoad.current;
    const runsLoad = ++startedRunsLoad.current;
    try {
      const [defs, runList] = await Promise.all([
        listBotWorkflowDefinitions(botId),
        listBotWorkflowRuns(botId),
      ]);
      if (!mounted.current || load < appliedLoad.current) return;
      appliedLoad.current = load;
      const nextDefs = Array.isArray(defs) ? defs : [];
      const nextRuns = Array.isArray(runList) ? runList : [];
      setDefinitions(nextDefs);
      if (runsLoad >= appliedRunsLoad.current) {
        appliedRunsLoad.current = runsLoad;
        setRuns(nextRuns);
      }
      if (load === startedLoad.current) setLoadFailed(false);
      onDefinitionsChanged?.(nextDefs);
    } catch {
      if (load === startedLoad.current) setLoadFailed(true);
    }
  };

  const flushRunsRefresh = async () => {
    try {
      while (mounted.current) {
        runsRefreshPending.current = false;
        const refreshAll = pendingRefreshAll.current;
        pendingRefreshAll.current = false;
        const batchRunIds = new Set(pendingRefreshRunIds.current);
        pendingRefreshRunIds.current.clear();

        const alreadyReloading = startedRunsLoad.current > runsLoadWhenAsked.current;
        if (!alreadyReloading) {
          const runsLoad = ++startedRunsLoad.current;
          try {
            const runList = await listBotWorkflowRuns(botId);
            if (mounted.current && runsLoad >= appliedRunsLoad.current) {
              appliedRunsLoad.current = runsLoad;
              setRuns(Array.isArray(runList) ? runList : []);
              if (runsLoad === startedRunsLoad.current) {
                setLoadFailed(false);
              }
            }
          } catch {
            if (runsLoad === startedRunsLoad.current && mounted.current) {
              setLoadFailed(true);
            }
          }
        }

        const currentInspected = inspectedRunIdRef.current;
        if (
          mounted.current &&
          currentInspected &&
          (refreshAll || batchRunIds.has(currentInspected))
        ) {
          await inspectRun(currentInspected);
        }

        if (!runsRefreshPending.current) break;
      }
    } finally {
      runsRefreshInFlight.current = false;
    }
  };

  const scheduleRunsRefresh = (runId?: string) => {
    if (runId) {
      pendingRefreshRunIds.current.add(runId);
    } else {
      pendingRefreshAll.current = true;
    }
    runsLoadWhenAsked.current = startedRunsLoad.current;
    if (runsRefreshInFlight.current) {
      runsRefreshPending.current = true;
      return;
    }
    runsRefreshInFlight.current = true;
    queueMicrotask(() => {
      if (!mounted.current) {
        runsRefreshInFlight.current = false;
        return;
      }
      void flushRunsRefresh();
    });
  };

  const loadFirst = useEffectEvent(() => {
    onDefinitionsChanged?.([]);
    void reload();
  });
  const reloadHere = useEffectEvent(() => reload());
  const scheduleRunsRefreshHere = useEffectEvent((runId?: string) => scheduleRunsRefresh(runId));
  const isAbortError = (err: unknown): boolean =>
    (err instanceof DOMException && err.name === "AbortError") ||
    (err instanceof Error && err.name === "AbortError");
  const toTrialTriggerProfile = (
    value: string | null | undefined,
  ): WorkflowTriggerWeb["type"] | null => {
    if (value === "manual" || value === "schedule" || value === "event" || value === "watch") {
      return value;
    }
    return null;
  };
  const invalidateTrialSession = () => {
    trialSessionEpochRef.current += 1;
    appliedTrialLoad.current = ++startedTrialLoad.current;
    trialFetchAbortRef.current?.abort();
    trialFetchAbortRef.current = null;
    activeTrialIdRef.current = null;
    activeTrialGenerationRef.current = 0;
    activeTrialRevisionRef.current = 0;
  };
  const applyActiveTrial = (
    nextTrial: WorkflowTrialRecord,
    opts?: { readonly allowOpen?: boolean; readonly expectedEpoch?: number },
  ): boolean => {
    if (!mounted.current) return false;
    if (opts?.expectedEpoch !== undefined && opts.expectedEpoch !== trialSessionEpochRef.current) {
      return false;
    }
    const currentId = activeTrialIdRef.current;
    if (!opts?.allowOpen && currentId !== nextTrial.trialId) return false;
    if (
      currentId === nextTrial.trialId &&
      (nextTrial.generation < activeTrialGenerationRef.current ||
        (nextTrial.generation === activeTrialGenerationRef.current &&
          nextTrial.revision < activeTrialRevisionRef.current))
    ) {
      return false;
    }
    activeTrialIdRef.current = nextTrial.trialId;
    activeTrialGenerationRef.current = nextTrial.generation;
    activeTrialRevisionRef.current = nextTrial.revision;
    setActiveTrial(nextTrial);
    return true;
  };
  const refreshTrialById = async (
    trialId: string,
    opts?: { readonly preserveError?: boolean; readonly allowOpen?: boolean },
  ) => {
    if (!workflowTrialsAvailable) return;
    const epoch = trialSessionEpochRef.current;
    const seq = ++startedTrialLoad.current;
    trialFetchAbortRef.current?.abort();
    const controller = new AbortController();
    trialFetchAbortRef.current = controller;
    try {
      const nextTrial = await getWorkflowTrial(botId, trialId, controller.signal);
      if (trialFetchAbortRef.current === controller) {
        trialFetchAbortRef.current = null;
      }
      if (
        !mounted.current ||
        epoch !== trialSessionEpochRef.current ||
        seq < appliedTrialLoad.current
      ) {
        return;
      }
      if (!applyActiveTrial(nextTrial, { allowOpen: opts?.allowOpen, expectedEpoch: epoch })) {
        return;
      }
      appliedTrialLoad.current = seq;
      if (!opts?.preserveError) setTrialError(null);
      const nextProfile = toTrialTriggerProfile(nextTrial.triggerProfile);
      if (canMutateTrials && nextProfile && trialToolsRef.current) {
        if (trialToolsRef.current.triggerProfile !== nextProfile) {
          void handleLoadTrialTools(nextProfile);
        } else {
          startedTrialToolsLoad.current += 1;
          setTrialToolsLoading(false);
        }
      }
    } catch (err) {
      if (trialFetchAbortRef.current === controller) {
        trialFetchAbortRef.current = null;
      }
      if (isAbortError(err)) return;
      if (
        mounted.current &&
        epoch === trialSessionEpochRef.current &&
        seq === startedTrialLoad.current &&
        !opts?.preserveError
      ) {
        setTrialError(formatWorkflowTrialError(err, lang));
      }
    }
  };
  const onTrialWsUpdatedHere = useEffectEvent((trialId: string) => {
    if (!workflowTrialsAvailable) return;
    if (activeTrialIdRef.current === trialId) {
      void refreshTrialById(trialId, { preserveError: true });
    }
  });
  const refreshOpenTrialOnReconnectHere = useEffectEvent(() => {
    if (!workflowTrialsAvailable) return;
    const openTrialId = activeTrialIdRef.current;
    if (openTrialId) {
      void refreshTrialById(openTrialId, { preserveError: true });
    }
  });

  useEffect(() => {
    mounted.current = true;
    loadFirst();
    const panel = { botId, reload: () => reloadHere() };
    openPanels.add(panel);
    const stopListening = onLiveEvent((event) => {
      if (event.type === "schedule.updated") {
        if (event.payload.botId === botId && event.payload.runId) void reloadHere();
      }
    });
    const stopWorkflowLifecycle = onWorkflowLifecycleEvent((event) => {
      if (event.type === "workflow.trial.updated") {
        if (event.botId === botId && event.trialId) {
          onTrialWsUpdatedHere(event.trialId);
        }
        return;
      }
      if (
        event.type === "workflow.definition.created" ||
        event.type === "workflow.definition.updated" ||
        event.type === "workflow.definition.deleted"
      ) {
        if (!event.botId || event.botId === botId) void reloadHere();
        return;
      }
      if (event.type === "workflow.run.created") {
        if (event.botId === botId) scheduleRunsRefreshHere(event.workflowRunId);
        return;
      }
      if (event.botId === botId) {
        scheduleRunsRefreshHere(event.workflowRunId);
        return;
      }
      if (
        event.workflowRunId &&
        !knownRunIdsRef.current.has(event.workflowRunId) &&
        inspectedRunIdRef.current !== event.workflowRunId
      ) {
        return;
      }
      scheduleRunsRefreshHere(event.workflowRunId);
    });
    let lastConnectionPeriod = useConnectionStore.getState().connectionPeriod;
    const stopConnection = useConnectionStore.subscribe((next, prev) => {
      const socketRecovered =
        next.socket === "open" &&
        prev.socket !== "open" &&
        next.connectionPeriod > lastConnectionPeriod;
      const healthRecovered = prev.disconnected && !next.disconnected;
      if (socketRecovered || healthRecovered) {
        lastConnectionPeriod = next.connectionPeriod;
        scheduleRunsRefreshHere(undefined);
        void reloadHere();
        refreshOpenTrialOnReconnectHere();
      }
    });
    return () => {
      mounted.current = false;
      trialFetchAbortRef.current?.abort();
      trialFetchAbortRef.current = null;
      openPanels.delete(panel);
      stopListening();
      stopWorkflowLifecycle();
      stopConnection();
    };
  }, [botId]);
  const shownError =
    errorMsg ??
    (loadFailed ? "워크플로우를 새로 불러오지 못했습니다. 패널을 다시 열어 주세요." : null);

  const openCreator = () => {
    setEditing(null);
    setCreating(true);
    setNameDraft("");
    setDescDraft("");
    setTriggerType("manual");
    setTriggerCron("0 9 * * 1-5");
    setTriggerTimezone(defaultTimezone);
    setSelectedSkills([]);
    setStepsDraft([createDefaultStepDraft("check", 0), createDefaultStepDraft("ask_owner", 1)]);
    setErrorMsg(null);
  };

  const openEditor = (def: WorkflowDefinitionRecordWeb) => {
    const legacyMsg = t("bots.workflows.predicate.error.legacyInvalid");
    const isSchedule = def.trigger.type === "schedule";
    const storedTz = isSchedule ? (def.trigger.timezone?.trim() ?? "") : "";
    setCreating(false);
    setEditing(def);
    setNameDraft(def.name);
    setDescDraft(def.description);
    setTriggerType(def.trigger.type);
    setTriggerCron(def.trigger.cron ?? "0 9 * * 1-5");
    setTriggerTimezone(isSchedule ? storedTz : defaultTimezone);
    setSelectedSkills([...def.skillIds]);
    setStepsDraft(def.definition.steps.map((step) => toStoredStepDraft(step, legacyMsg)));
    setErrorMsg(null);
  };

  const isEditingExistingSchedule = editing?.trigger.type === "schedule";
  const storedScheduleTimezone = isEditingExistingSchedule
    ? (editing.trigger.timezone?.trim() ?? "")
    : "";
  const isScheduleEditorOpen = (creating || editing !== null) && triggerType === "schedule";
  const isUsingServerTimezone = isScheduleEditorOpen && triggerTimezone === "";
  const isUsingStoredTimezone =
    isScheduleEditorOpen &&
    !isUsingServerTimezone &&
    isEditingExistingSchedule &&
    triggerTimezone === storedScheduleTimezone;
  const isStoredNonIanaTimezone =
    isUsingStoredTimezone && !isValidLocalIanaTimezone(triggerTimezone);
  const scheduleIntlTimeZone = triggerTimezone ? toIntlTimeZone(triggerTimezone) : null;
  const scheduleTzChoices = useMemo(() => {
    const set = new Set<string>([
      canonicalizeTimezoneAlias(defaultTimezone),
      "UTC",
      ...COMMON_TIMEZONES,
    ]);
    if (storedScheduleTimezone) set.add(storedScheduleTimezone);
    if (triggerTimezone) set.add(triggerTimezone);
    return [...set];
  }, [defaultTimezone, storedScheduleTimezone, triggerTimezone]);
  const schedulePreviewEnabled =
    triggersSkillsAvailable &&
    isScheduleEditorOpen &&
    !isUsingServerTimezone &&
    !isStoredNonIanaTimezone;
  const schedulePreviewRequest = useMemo<SchedulePreviewBuildResult>(
    () =>
      schedulePreviewEnabled
        ? buildLocalPreviewRequest(
            {
              scheduleMode: "custom",
              timezone: triggerTimezone,
              cron: triggerCron,
            },
            lang,
          )
        : { ok: false, message: "" },
    [lang, schedulePreviewEnabled, triggerCron, triggerTimezone],
  );
  const serverSchedulePreview = useSchedulePreview({
    enabled: schedulePreviewEnabled,
    request: schedulePreviewRequest,
    targetKey: `workflow:${editing?.workflowId ?? "new"}`,
  });
  const isStoredTimezoneUnpreviewable =
    isStoredNonIanaTimezone ||
    (isUsingStoredTimezone &&
      serverSchedulePreview.status === "rejected" &&
      serverSchedulePreview.code === "invalid_timezone");
  const schedulePreviewNotice: SchedulePreviewNotice = isUsingServerTimezone
    ? { tone: "muted", text: t("bots.workflows.schedule.serverTzPreviewUnavailable") }
    : isStoredTimezoneUnpreviewable
      ? {
          tone: "muted",
          text: t("bots.workflows.schedule.nonIanaPreviewUnavailable", { tz: triggerTimezone }),
        }
      : renderLocalPreviewText(serverSchedulePreview, triggerTimezone, lang, formatRoutineNextRun);

  const buildTrigger = (): WorkflowTriggerWeb => {
    const stored = editing?.trigger.type === triggerType ? editing.trigger : null;
    if (triggerType === "schedule") {
      const nextCron = triggerCron.trim() || "0 9 * * 1-5";
      if (!stored) {
        return {
          type: "schedule",
          cron: nextCron,
          timezone: triggerTimezone || defaultTimezone,
        };
      }
      const storedCron = stored.cron ?? "0 9 * * 1-5";
      const storedTz = stored.timezone?.trim() ?? "";
      const cronChanged = nextCron !== storedCron;
      const tzChanged = triggerTimezone !== storedTz;
      if (!cronChanged && !tzChanged) {
        return stored;
      }
      if (triggerTimezone === "") {
        const { timezone: _omitted, ...rest } = stored;
        return { ...rest, type: "schedule", cron: nextCron };
      }
      return { ...stored, type: "schedule", cron: nextCron, timezone: triggerTimezone };
    }
    if (stored) return stored;
    if (triggerType === "watch") return { type: "watch", watchId: "default-watch" };
    if (triggerType === "event") return { type: "event", event: "pr.opened" };
    return { type: "manual" };
  };

  const handleSave = async () => {
    if (!nameDraft.trim()) {
      setErrorMsg("워크플로우 이름을 입력해 주세요.");
      return;
    }
    if (stepsDraft.length === 0) {
      setErrorMsg("최소 1개 이상의 단계를 추가해 주세요.");
      return;
    }
    const builtSteps: StoredWorkflowStepWeb[] = [];
    const nextDrafts: WorkflowStepDraft[] = [];
    let firstError: string | null = null;
    for (let idx = 0; idx < stepsDraft.length; idx += 1) {
      const draft = stepsDraft[idx];
      if (!draft) continue;
      if (draft.step.kind === "check" || draft.step.kind === "decide_rule") {
        try {
          if (!draft.predicateDraft) {
            throw new Error(t("bots.workflows.predicate.error.expectedRequired"));
          }
          const predicate = buildPredicate(draft.predicateDraft, t);
          if (draft.step.kind === "decide_rule") {
            const thenNextIndex = Number(draft.step.thenNextIndex);
            const elseNextIndex = Number(draft.step.elseNextIndex);
            if (
              !Number.isInteger(thenNextIndex) ||
              !Number.isInteger(elseNextIndex) ||
              thenNextIndex <= idx ||
              thenNextIndex > stepsDraft.length ||
              elseNextIndex <= idx ||
              elseNextIndex > stepsDraft.length
            ) {
              throw new Error(t("bots.workflows.predicate.error.branchInvalid"));
            }
            builtSteps.push({
              ...draft.step,
              kind: "decide_rule",
              stepName: draft.step.stepName,
              predicate,
              thenNextIndex,
              elseNextIndex,
            });
          } else {
            const { outputKey, ...step } = draft.step;
            builtSteps.push({
              ...step,
              kind: "check",
              predicate,
              ...(typeof outputKey === "string" && outputKey.length > 0 ? { outputKey } : {}),
            });
          }
          nextDrafts.push({ ...draft, predicateError: undefined });
        } catch (err) {
          const message =
            err instanceof Error ? err.message : t("bots.workflows.predicate.error.legacyInvalid");
          if (!firstError) firstError = message;
          nextDrafts.push({ ...draft, predicateError: message });
        }
      } else {
        builtSteps.push(draft.step);
        nextDrafts.push({ ...draft, predicateError: undefined });
      }
    }
    setStepsDraft(nextDrafts);
    if (firstError) {
      setErrorMsg(firstError);
      return;
    }
    const nextTrigger = triggersSkillsAvailable ? buildTrigger() : null;
    if (nextTrigger?.type === "schedule" && nextTrigger.timezone) {
      const storedSchedule = editing?.trigger.type === "schedule" ? editing.trigger : null;
      const tzTouched = !storedSchedule || nextTrigger.timezone !== storedSchedule.timezone;
      if (tzTouched && !isValidLocalIanaTimezone(nextTrigger.timezone)) {
        setErrorMsg(scheduleValidationMessage("timezone", lang));
        return;
      }
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      if (editing) {
        const trigger = nextTrigger ?? buildTrigger();
        await patchBotWorkflowDefinition(botId, editing.workflowId, {
          ...(nameDraft !== editing.name && { name: nameDraft.trim() }),
          ...(descDraft !== editing.description && { description: descDraft.trim() }),
          ...(differs(trigger, editing.trigger) && { trigger }),
          ...(differs(selectedSkills, editing.skillIds) && { skillIds: selectedSkills }),
          ...(differs(builtSteps, editing.definition.steps) && { steps: builtSteps }),
        });
      } else {
        await createBotWorkflowDefinition(botId, {
          name: nameDraft.trim(),
          description: descDraft.trim(),
          enabled: false,
          trigger: nextTrigger ?? buildTrigger(),
          skillIds: selectedSkills,
          steps: builtSteps,
        });
      }
      setCreating(false);
      setEditing(null);
      await reloadOpenPanels(botId);
    } catch (err) {
      setErrorMsg(formatWorkflowError(err, "워크플로우 저장에 실패했습니다."));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (workflowId: string) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      await deleteBotWorkflowDefinition(botId, workflowId);
      await reloadOpenPanels(botId);
    } catch (err) {
      setErrorMsg(formatWorkflowError(err, "워크플로우 삭제에 실패했습니다."));
    } finally {
      setBusy(false);
    }
  };

  const handleDryRun = async (workflowId: string) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await runBotWorkflowDefinition(botId, workflowId, { dryRun: true });
      if ("dryRun" in res && res.dryRun) {
        const approvals = res.stepsPlanned.filter((s) => s.requiresApproval).length;
        setDryRunSummary(
          `안전 테스트 완료 · 총 ${res.stepsPlanned.length}단계 (승인 경계 ${approvals}곳)`,
        );
      }
    } catch (err) {
      setErrorMsg(formatWorkflowError(err, "안전 테스트 실행에 실패했습니다."));
    } finally {
      setBusy(false);
    }
  };

  const handleRun = async (workflowId: string) => {
    if (busy || blockedByGuard) return;
    const def = definitions.find((item) => item.workflowId === workflowId);
    if (!handoffStepsAvailable && def && hasDelegateAfStep(def)) {
      setErrorMsg(DELEGATE_UNAVAILABLE_MESSAGE);
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await runBotWorkflowDefinition(botId, workflowId, {
        initialState: { ready: true },
      });
      await reloadOpenPanels(botId);
      if ("workflowRun" in res) {
        await inspectRun(res.workflowRun.workflowRunId);
      }
    } catch (err) {
      setErrorMsg(formatWorkflowError(err, "워크플로우 실행에 실패했습니다."));
    } finally {
      setBusy(false);
    }
  };

  const handleHandoffDecision = async (
    runId: string,
    handoff: WorkflowHandoffWeb,
    approved: boolean,
  ) => {
    if (busy || blockedByGuard) return;
    if (approved && !handoffStepsAvailable && handoff.kind === "delegate_af") {
      setErrorMsg(DELEGATE_UNAVAILABLE_MESSAGE);
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    const payload =
      typeof handoff.generation === "number"
        ? { approved, generation: handoff.generation }
        : { approved };
    try {
      const res = await completeBotWorkflowHandoff(runId, handoff.handoffId, payload);
      if (res?.workflowRun) {
        setInspectedRun(res.workflowRun);
        setRuns((prev) =>
          prev.some((r) => r.workflowRunId === res.workflowRun.workflowRunId)
            ? prev.map((r) =>
                r.workflowRunId === res.workflowRun.workflowRunId ? res.workflowRun : r,
              )
            : [res.workflowRun, ...prev],
        );
      }
      await reloadOpenPanels(botId);
      await inspectRun(runId);
    } catch (err) {
      setErrorMsg(formatWorkflowError(err, "승인 처리에 실패했습니다."));
      await reloadOpenPanels(botId);
      await inspectRun(runId, { preserveError: true });
    } finally {
      setBusy(false);
    }
  };

  const handleLoadTrialTools = async (overrideProfile?: WorkflowTriggerWeb["type"]) => {
    if (!workflowTrialsAvailable || !canMutateTrials) return;
    if (trialToolsLoading && !overrideProfile) return;
    const resolvedProfile =
      overrideProfile ??
      toTrialTriggerProfile(activeTrial?.triggerProfile) ??
      definitions.find((d) => d.workflowId === activeTrial?.sourceWorkflowId)?.trigger.type ??
      (creating || editing ? triggerType : null) ??
      definitions[0]?.trigger.type ??
      "manual";
    const toolsSeq = ++startedTrialToolsLoad.current;
    setTrialToolsLoading(true);
    setTrialError(null);
    try {
      const catalog = await getWorkflowTrialTools(botId, resolvedProfile);
      if (mounted.current && toolsSeq === startedTrialToolsLoad.current) {
        setTrialTools(catalog);
      }
    } catch (err) {
      if (mounted.current && toolsSeq === startedTrialToolsLoad.current) {
        setTrialError(formatWorkflowTrialError(err, lang));
      }
    } finally {
      if (mounted.current && toolsSeq === startedTrialToolsLoad.current) {
        setTrialToolsLoading(false);
      }
    }
  };

  const handleStartTrial = async (def: WorkflowDefinitionRecordWeb) => {
    if (
      !workflowTrialsAvailable ||
      !canMutateTrials ||
      blockedByGuard ||
      trialBusy ||
      trialCancelling
    ) {
      return;
    }
    invalidateTrialSession();
    setActiveTrial(null);
    const epoch = trialSessionEpochRef.current;
    setTrialBusy(true);
    setTrialError(null);
    setTrialNotice(null);
    if (trialToolsRef.current) {
      if (trialToolsRef.current.triggerProfile !== def.trigger.type) {
        void handleLoadTrialTools(def.trigger.type);
      } else {
        startedTrialToolsLoad.current += 1;
        setTrialToolsLoading(false);
      }
    }
    let createdTrialId: string | null = null;
    let createdTrialRevision = 0;
    try {
      const created = await createWorkflowTrial(botId, {
        triggerProfile: def.trigger.type,
        runImmediately: false,
        initialState: { ready: true },
        source: {
          kind: "workflow",
          workflowId: def.workflowId,
          expectedSha256: def.definitionSha256,
        },
      });
      createdTrialId = created.trialId;
      createdTrialRevision = created.revision;
      if (!applyActiveTrial(created, { allowOpen: true, expectedEpoch: epoch })) {
        return;
      }
      appliedTrialLoad.current = ++startedTrialLoad.current;
      if (
        trialRunImmediately &&
        created.status === "awaiting_confirmation" &&
        created.lockedSpecSha256
      ) {
        const updated = await confirmWorkflowTrial(botId, created.trialId, {
          expectedRevision: created.revision,
          lockedSpecSha256: created.lockedSpecSha256,
        });
        if (applyActiveTrial(updated, { expectedEpoch: epoch })) {
          appliedTrialLoad.current = ++startedTrialLoad.current;
        }
      }
    } catch (err) {
      if (mounted.current && epoch === trialSessionEpochRef.current) {
        const activeId = createdTrialId ?? activeTrialIdRef.current;
        if (err instanceof BotApiError && err.status === 409) {
          await reloadOpenPanels(botId);
          if (activeId && epoch === trialSessionEpochRef.current) {
            await refreshTrialById(activeId, { preserveError: true });
          }
        }
        const supersededByCancel =
          err instanceof BotApiError &&
          err.status === 409 &&
          createdTrialRevision > 0 &&
          activeTrialRevisionRef.current > createdTrialRevision;
        if (mounted.current && epoch === trialSessionEpochRef.current && !supersededByCancel) {
          setTrialError(formatWorkflowTrialError(err, lang));
        }
      }
    } finally {
      if (mounted.current) {
        setTrialBusy(false);
      }
    }
  };

  const handleInspectTrialById = async (trialId: string) => {
    if (!workflowTrialsAvailable || trialBusy || trialCancelling || !trialId) return;
    invalidateTrialSession();
    setTrialBusy(true);
    setTrialError(null);
    setTrialNotice(null);
    try {
      await refreshTrialById(trialId, { allowOpen: true });
    } finally {
      if (mounted.current) {
        setTrialBusy(false);
      }
    }
  };

  const handleConfirmTrial = async () => {
    if (
      !workflowTrialsAvailable ||
      !canMutateTrials ||
      blockedByGuard ||
      trialBusy ||
      trialCancelling ||
      !activeTrial ||
      !activeTrial.lockedSpecSha256
    ) {
      return;
    }
    const epoch = trialSessionEpochRef.current;
    const targetId = activeTrial.trialId;
    setTrialBusy(true);
    setTrialError(null);
    setTrialNotice(null);
    try {
      const updated = await confirmWorkflowTrial(botId, targetId, {
        expectedRevision: activeTrial.revision,
        lockedSpecSha256: activeTrial.lockedSpecSha256,
      });
      if (applyActiveTrial(updated, { expectedEpoch: epoch })) {
        appliedTrialLoad.current = ++startedTrialLoad.current;
      }
    } catch (err) {
      if (mounted.current && epoch === trialSessionEpochRef.current) {
        setTrialError(formatWorkflowTrialError(err, lang));
        if (err instanceof BotApiError && err.status === 409) {
          await refreshTrialById(targetId, { preserveError: true });
        }
      }
    } finally {
      if (mounted.current) {
        setTrialBusy(false);
      }
    }
  };

  const handleCancelTrial = async () => {
    if (!workflowTrialsAvailable || !canMutateTrials || trialCancelling || !activeTrial) return;
    const epoch = trialSessionEpochRef.current;
    const targetId = activeTrial.trialId;
    setTrialCancelling(true);
    setTrialError(null);
    setTrialNotice(null);
    try {
      const updated = await cancelWorkflowTrial(botId, targetId);
      if (applyActiveTrial(updated, { expectedEpoch: epoch })) {
        appliedTrialLoad.current = ++startedTrialLoad.current;
      }
    } catch (err) {
      if (mounted.current && epoch === trialSessionEpochRef.current) {
        setTrialError(formatWorkflowTrialError(err, lang));
        if (err instanceof BotApiError && err.status === 409) {
          await refreshTrialById(targetId, { preserveError: true });
        }
      }
    } finally {
      if (mounted.current) {
        setTrialCancelling(false);
      }
    }
  };

  const handleAdoptTrial = async () => {
    if (
      !workflowTrialsAvailable ||
      !canMutateTrials ||
      blockedByGuard ||
      trialBusy ||
      trialCancelling ||
      !activeTrial
    ) {
      return;
    }
    const epoch = trialSessionEpochRef.current;
    const targetId = activeTrial.trialId;
    setTrialBusy(true);
    setTrialError(null);
    setTrialNotice(null);
    try {
      const adopted = await adoptWorkflowTrial(botId, targetId, {
        expectedRevision: activeTrial.revision,
        ...(activeTrial.sourceWorkflowId
          ? {
              workflowId: activeTrial.sourceWorkflowId,
              ...(typeof activeTrial.sourceExpectedVersion === "number"
                ? { awaitingRevision: activeTrial.sourceExpectedVersion }
                : {}),
              ...(activeTrial.sourceExpectedSha256
                ? { expectedSha256: activeTrial.sourceExpectedSha256 }
                : {}),
            }
          : {}),
      });
      await reloadOpenPanels(botId);
      if (epoch === trialSessionEpochRef.current && activeTrialIdRef.current === adopted.trialId) {
        await refreshTrialById(adopted.trialId, { preserveError: true });
      }
      if (mounted.current && epoch === trialSessionEpochRef.current) {
        setTrialNotice(
          lang === "ko"
            ? "시범 결과를 워크플로우에 반영했어요."
            : "Adopted the verified trial into the workflow.",
        );
      }
    } catch (err) {
      if (mounted.current && epoch === trialSessionEpochRef.current) {
        setTrialError(formatWorkflowTrialError(err, lang));
        if (err instanceof BotApiError && err.status === 409) {
          await reloadOpenPanels(botId);
          await refreshTrialById(targetId, { preserveError: true });
        }
      }
    } finally {
      if (mounted.current) {
        setTrialBusy(false);
      }
    }
  };

  const handleDeleteTrial = async () => {
    if (
      !workflowTrialsAvailable ||
      !canMutateTrials ||
      trialBusy ||
      trialCancelling ||
      !activeTrial
    ) {
      return;
    }
    const epoch = trialSessionEpochRef.current;
    const targetId = activeTrial.trialId;
    setTrialBusy(true);
    setTrialError(null);
    setTrialNotice(null);
    try {
      await deleteWorkflowTrial(botId, targetId);
      if (mounted.current && epoch === trialSessionEpochRef.current) {
        invalidateTrialSession();
        setActiveTrial(null);
        setTrialNotice(
          lang === "ko" ? "시범 실행 기록을 삭제했어요." : "Deleted the trial record.",
        );
      }
    } catch (err) {
      if (mounted.current && epoch === trialSessionEpochRef.current) {
        setTrialError(formatWorkflowTrialError(err, lang));
        if (err instanceof BotApiError && err.status === 409) {
          await refreshTrialById(targetId, { preserveError: true });
        }
      }
    } finally {
      if (mounted.current) {
        setTrialBusy(false);
      }
    }
  };

  const moveStep = (index: number, delta: -1 | 1) => {
    const nextIdx = index + delta;
    if (nextIdx < 0 || nextIdx >= stepsDraft.length) return;
    setStepsDraft((prev) => {
      const copy = [...prev];
      const item = copy[index];
      if (!item) return prev;
      copy.splice(index, 1);
      copy.splice(nextIdx, 0, item);
      return reconcileDecideRuleTargets(prev, copy);
    });
  };

  const removeStep = (index: number) => {
    setStepsDraft((prev) =>
      reconcileDecideRuleTargets(
        prev,
        prev.filter((_, i) => i !== index),
      ),
    );
  };

  const updateStepField = (
    index: number,
    key: string,
    value: string | number | readonly string[],
  ) => {
    setStepsDraft((prev) =>
      prev.map((draft, i) =>
        i === index
          ? {
              ...draft,
              step: { ...draft.step, [key]: value },
              predicateError: undefined,
            }
          : draft,
      ),
    );
  };

  const updatePredicateDraft = (
    index: number,
    updater: (draft: PredicateDraft) => PredicateDraft,
  ) => {
    setStepsDraft((prev) =>
      prev.map((entry, i) => {
        if (i !== index || !entry.predicateDraft) return entry;
        return {
          ...entry,
          predicateDraft: updater(entry.predicateDraft),
          predicateError: undefined,
        };
      }),
    );
  };

  const toggleSkill = (skillId: string) => {
    setSelectedSkills((prev) =>
      prev.includes(skillId) ? prev.filter((id) => id !== skillId) : [...prev, skillId],
    );
  };
  const skillsStateForBot: BotPinnedSkillsState | undefined = skillsState
    ? skillsState.botId === botId
      ? skillsState
      : { kind: "loading", botId }
    : undefined;
  const skillsReady = !skillsStateForBot || skillsStateForBot.kind === "ready";
  const showSkillsStatus = !skillsReady && (triggersSkillsAvailable || selectedSkills.length > 0);
  const pinnedSkillIdSet = new Set(availableSkills.map((sk) => sk.skillId));
  const unpinnedSelectedSkillIds = skillsReady
    ? selectedSkills.filter((id) => !pinnedSkillIdSet.has(id))
    : [];

  return (
    <div data-testid="workflow-builder" className="flex flex-col gap-2.5 text-xs">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
          다단계 워크플로우 ({definitions.length})
        </span>
        {!isReadOnly ? (
          <button
            type="button"
            data-testid="workflow-create-btn"
            onClick={openCreator}
            className={`${AF_BTN_ACTION} px-2.5 py-1 text-[length:var(--t-2xs)]`}
          >
            + 새 워크플로우
          </button>
        ) : null}
      </div>

      {bootHold ? (
        <div
          data-testid="workflow-boothold-banner"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--needs,var(--status-waiting))]"
        >
          재개 대기(boot-hold) 중이라 워크플로우 실행이 잠겨 있습니다.
        </div>
      ) : estopActive ? (
        <div
          data-testid="workflow-estop-banner"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--refusal)]"
        >
          전체 봇 멈춤이 켜져 있어 워크플로우를 실행할 수 없습니다.
        </div>
      ) : null}

      {shownError ? (
        <div
          role="alert"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
        >
          {shownError}
        </div>
      ) : null}

      {dryRunSummary ? (
        <div
          data-testid="workflow-dry-run-banner"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-foreground"
        >
          {dryRunSummary}
        </div>
      ) : null}

      {creating || editing ? (
        <div
          data-testid="workflow-editor-panel"
          className="flex flex-col gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
        >
          <div className="font-semibold text-foreground">
            {editing ? "워크플로우 편집" : "새 워크플로우 만들기"}
          </div>
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">이름</span>
            <input
              type="text"
              data-testid="workflow-name-input"
              value={nameDraft}
              onChange={(e) => setNameDraft(e.target.value)}
              placeholder="예: PR 검토 후 승인 요청"
              className={AF_INPUT_CLASS}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">설명</span>
            <input
              type="text"
              value={descDraft}
              onChange={(e) => setDescDraft(e.target.value)}
              placeholder="무엇을 자동화하는지 간단히 적어 주세요"
              className={AF_INPUT_CLASS}
            />
          </label>
          {triggersSkillsAvailable ? (
            <div data-testid="workflow-trigger-section" className="flex flex-col gap-2">
              <div className="grid grid-cols-2 gap-2">
                <label className="flex flex-col gap-1">
                  <span className="font-semibold text-muted-foreground">시작 트리거</span>
                  <select
                    value={triggerType}
                    onChange={(e) => {
                      const nextType = e.target.value as WorkflowTriggerWeb["type"];
                      setTriggerType(nextType);
                      if (nextType === "schedule" && !isEditingExistingSchedule) {
                        setTriggerTimezone(defaultTimezone);
                      }
                    }}
                    className={AF_INPUT_CLASS}
                  >
                    <option value="manual">직접 실행</option>
                    <option value="schedule">예약 (Cron)</option>
                    <option value="watch">감시 변경 시</option>
                    <option value="event">이벤트 발생 시</option>
                  </select>
                </label>
                {triggerType === "schedule" ? (
                  <label className="flex flex-col gap-1">
                    <span className="font-semibold text-muted-foreground">Cron</span>
                    <input
                      type="text"
                      value={triggerCron}
                      onChange={(e) => setTriggerCron(e.target.value)}
                      className={`${AF_INPUT_CLASS} font-mono`}
                    />
                  </label>
                ) : (
                  <div />
                )}
              </div>
              {triggerType === "schedule" ? (
                <>
                  <label className="flex flex-col gap-1">
                    <span className="font-semibold text-muted-foreground">
                      {t("bots.workflows.schedule.timezone")}
                    </span>
                    <select
                      data-testid="workflow-timezone-select"
                      value={triggerTimezone}
                      onChange={(e) => setTriggerTimezone(e.target.value)}
                      className={AF_INPUT_CLASS}
                    >
                      {isEditingExistingSchedule && storedScheduleTimezone === "" ? (
                        <option value="">{t("bots.workflows.schedule.serverTzOption")}</option>
                      ) : null}
                      {scheduleTzChoices.map((tz) => (
                        <option key={tz} value={tz}>
                          {timezoneDisplayLabel(tz, lang)}
                        </option>
                      ))}
                    </select>
                  </label>
                  {isUsingServerTimezone ? (
                    <div
                      data-testid="workflow-schedule-server-tz-note"
                      className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2.5 py-1.5 text-[length:var(--t-2xs)] text-muted-foreground"
                    >
                      {t("bots.workflows.schedule.serverTzNote")}
                    </div>
                  ) : null}
                  {!isUsingServerTimezone &&
                  !isStoredTimezoneUnpreviewable &&
                  scheduleIntlTimeZone &&
                  zoneObservesDst(scheduleIntlTimeZone) ? (
                    <div
                      data-testid="workflow-schedule-dst-note"
                      className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2.5 py-1.5 text-[length:var(--t-2xs)] text-muted-foreground"
                    >
                      {dstTransitionNote(lang)}
                    </div>
                  ) : null}
                  <SchedulePreviewSurface
                    testId="workflow-schedule-preview"
                    role={schedulePreviewNotice.tone === "error" ? "alert" : "status"}
                    notice={schedulePreviewNotice}
                  />
                </>
              ) : null}
            </div>
          ) : null}

          {(triggersSkillsAvailable && availableSkills.length > 0) ||
          showSkillsStatus ||
          unpinnedSelectedSkillIds.length > 0 ? (
            <div data-testid="workflow-skills-section" className="flex flex-col gap-1">
              <span className="font-semibold text-muted-foreground">연결 스킬</span>
              {skillsStateForBot?.kind === "loading" ? (
                <div
                  data-testid="workflow-skills-loading"
                  className={`${AF_SURFACE_LIST} p-(--s3u) text-center text-3xs text-muted-foreground`}
                >
                  고정 스킬 목록을 불러오는 중...
                </div>
              ) : skillsStateForBot?.kind === "error" ? (
                <div
                  role="alert"
                  data-testid="workflow-skills-error"
                  className="rounded-md border border-[var(--failed)]/40 bg-[var(--failed)]/10 p-(--s3u) text-3xs text-[var(--failed)]"
                >
                  고정 스킬 조회 오류 (
                  {skillsStateForBot.status > 0 ? `HTTP ${skillsStateForBot.status} · ` : ""}
                  {skillsStateForBot.code}): {skillsStateForBot.message}
                </div>
              ) : null}
              {skillsReady && triggersSkillsAvailable && availableSkills.length > 0 ? (
                <div className="flex flex-wrap gap-1">
                  {availableSkills.map((sk) => {
                    const active = selectedSkills.includes(sk.skillId);
                    const blockedWithdrawn = Boolean(sk.withdrawn && !active);
                    return (
                      <button
                        key={sk.skillId}
                        type="button"
                        data-testid={`workflow-skill-toggle-${sk.skillId}`}
                        disabled={blockedWithdrawn}
                        onClick={() => {
                          if (!blockedWithdrawn) toggleSkill(sk.skillId);
                        }}
                        title={
                          sk.withdrawn
                            ? `${sk.withdrawn.reason}${sk.withdrawn.replacement ? ` · 대체: ${sk.withdrawn.replacement}` : ""}`
                            : undefined
                        }
                        className={`${active ? AF_BTN_ACTION : AF_BTN_SECONDARY} px-2 py-0.5 text-2xs disabled:cursor-not-allowed disabled:opacity-55`}
                      >
                        {sk.name}
                        {sk.withdrawn ? " · 철회됨" : ""}
                      </button>
                    );
                  })}
                </div>
              ) : null}
              {unpinnedSelectedSkillIds.length > 0 ? (
                <div className="flex flex-col gap-1">
                  <p
                    data-testid="workflow-unpinned-skills-note"
                    className="text-2xs text-[var(--needs,var(--status-waiting))]"
                  >
                    {t("bots.workflows.skills.unpinnedNote")}
                  </p>
                  <div className="flex flex-wrap gap-1">
                    {unpinnedSelectedSkillIds.map((skillId) => (
                      <button
                        key={skillId}
                        type="button"
                        aria-pressed={true}
                        data-testid={`workflow-unpinned-skill-${skillId}`}
                        onClick={() => toggleSkill(skillId)}
                        className={`${AF_BTN_DANGER} max-w-full break-all px-2 py-0.5 text-2xs`}
                      >
                        {skillId} · {t("bots.workflows.skills.unpinnedBadge")}
                      </button>
                    ))}
                  </div>
                </div>
              ) : null}
            </div>
          ) : null}

          <div className="flex flex-col gap-1.5 border-t border-[var(--line,var(--border))] pt-2">
            <span className="font-semibold text-muted-foreground">
              단계 목록 ({stepsDraft.length})
            </span>
            {stepsDraft.map((draft, idx) => {
              const { step, predicateDraft, predicateError } = draft;
              const needsApproval =
                step.kind === "ask_owner" || step.kind === "review" || step.kind === "delegate_af";
              const branchTargets = [
                ...stepsDraft
                  .map((targetDraft, targetIdx) => ({
                    index: targetIdx,
                    label: `#${targetIdx + 1} ${targetDraft.step.stepName}`,
                  }))
                  .filter((target) => target.index > idx),
                {
                  index: stepsDraft.length,
                  label: t("bots.workflows.predicate.endWorkflow"),
                },
              ];
              return (
                <div
                  key={draft.id}
                  data-testid={`workflow-step-${idx}`}
                  className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-2"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5">
                      <span className="font-mono text-[length:var(--t-3xs)] text-muted-foreground">
                        #{idx + 1}
                      </span>
                      <span className="font-semibold text-foreground">{step.kind}</span>
                      {needsApproval ? (
                        <ToneBadge tone="needs" glyph="alert">
                          {step.kind === "delegate_af" ? "코딩 위임 승인" : "승인/거절"}
                        </ToneBadge>
                      ) : null}
                    </div>
                    <div className="flex gap-1">
                      <button
                        type="button"
                        onClick={() => moveStep(idx, -1)}
                        disabled={idx === 0}
                        className={`${AF_BTN_SECONDARY} px-1.5 py-0.5 text-[length:var(--t-3xs)]`}
                      >
                        위
                      </button>
                      <button
                        type="button"
                        onClick={() => moveStep(idx, 1)}
                        disabled={idx === stepsDraft.length - 1}
                        className={`${AF_BTN_SECONDARY} px-1.5 py-0.5 text-[length:var(--t-3xs)]`}
                      >
                        아래
                      </button>
                      <button
                        type="button"
                        onClick={() => removeStep(idx)}
                        className={`${AF_BTN_DANGER} px-1.5 py-0.5 text-[length:var(--t-3xs)]`}
                      >
                        제거
                      </button>
                    </div>
                  </div>
                  <input
                    type="text"
                    value={step.stepName}
                    onChange={(e) => updateStepField(idx, "stepName", e.target.value)}
                    placeholder="단계 식별자"
                    className={`${AF_INPUT_CLASS} font-mono`}
                  />
                  {predicateDraft ? (
                    <div className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-2">
                      <div className="grid grid-cols-2 gap-1.5">
                        <label className="flex flex-col gap-0.5">
                          <span className="text-[length:var(--t-3xs)] font-semibold text-muted-foreground">
                            {t("bots.workflows.predicate.stateKey")}
                          </span>
                          <input
                            type="text"
                            data-testid="workflow-predicate-state-key"
                            value={predicateDraft.stateKey}
                            onChange={(e) =>
                              updatePredicateDraft(idx, (prev) => ({
                                ...prev,
                                stateKey: e.target.value,
                              }))
                            }
                            className={`${AF_INPUT_CLASS} font-mono`}
                          />
                        </label>
                        <label className="flex flex-col gap-0.5">
                          <span className="text-[length:var(--t-3xs)] font-semibold text-muted-foreground">
                            {t("bots.workflows.predicate.op")}
                          </span>
                          <select
                            data-testid="workflow-predicate-op"
                            value={predicateDraft.op}
                            onChange={(e) => {
                              if (!e.target.value) return;
                              updatePredicateDraft(idx, (prev) =>
                                changePredicateOp(prev, e.target.value as PredicateOp),
                              );
                            }}
                            className={`${AF_INPUT_CLASS} font-mono`}
                          >
                            {predicateDraft.op === "" ? (
                              <option value="">{t("bots.workflows.predicate.selectOp")}</option>
                            ) : null}
                            {PREDICATE_OPERATORS.map((op) => (
                              <option key={op} value={op}>
                                {op}
                              </option>
                            ))}
                          </select>
                        </label>
                      </div>
                      {predicateDraft.op !== "" && !isUnaryOp(predicateDraft.op) ? (
                        <div className="grid grid-cols-2 gap-1.5">
                          <label className="flex flex-col gap-0.5">
                            <span className="text-[length:var(--t-3xs)] font-semibold text-muted-foreground">
                              {t("bots.workflows.predicate.valueType")}
                            </span>
                            <select
                              data-testid="workflow-predicate-type"
                              disabled={isNumericOp(predicateDraft.op)}
                              value={
                                isNumericOp(predicateDraft.op)
                                  ? "number"
                                  : predicateDraft.expected.type === "forbidden"
                                    ? "missing"
                                    : predicateDraft.expected.type
                              }
                              onChange={(e) =>
                                updatePredicateDraft(idx, (prev) => ({
                                  ...prev,
                                  expected: changePredicateValueType(
                                    e.target.value as PredicateValueType | "missing",
                                  ),
                                }))
                              }
                              className={AF_INPUT_CLASS}
                            >
                              {isEqualityOp(predicateDraft.op) &&
                              predicateDraft.expected.type === "missing" ? (
                                <option value="missing">
                                  {t("bots.workflows.predicate.type.missing")}
                                </option>
                              ) : null}
                              {isEqualityOp(predicateDraft.op) ? (
                                <>
                                  <option value="string">
                                    {t("bots.workflows.predicate.type.string")}
                                  </option>
                                  <option value="number">
                                    {t("bots.workflows.predicate.type.number")}
                                  </option>
                                  <option value="boolean">
                                    {t("bots.workflows.predicate.type.boolean")}
                                  </option>
                                  <option value="null">
                                    {t("bots.workflows.predicate.type.null")}
                                  </option>
                                  <option value="json">
                                    {t("bots.workflows.predicate.type.json")}
                                  </option>
                                </>
                              ) : (
                                <option value="number">
                                  {t("bots.workflows.predicate.type.number")}
                                </option>
                              )}
                            </select>
                          </label>
                          <div className="flex flex-col gap-0.5">
                            <span className="text-[length:var(--t-3xs)] font-semibold text-muted-foreground">
                              {t("bots.workflows.predicate.expectedValue")}
                            </span>
                            {predicateDraft.expected.type === "boolean" ? (
                              <select
                                aria-label={t("bots.workflows.predicate.expectedValue")}
                                data-testid="workflow-predicate-boolean"
                                value={predicateDraft.expected.value ? "true" : "false"}
                                onChange={(e) =>
                                  updatePredicateDraft(idx, (prev) => ({
                                    ...prev,
                                    expected: {
                                      type: "boolean",
                                      value: e.target.value === "true",
                                    },
                                  }))
                                }
                                className={`${AF_INPUT_CLASS} font-mono`}
                              >
                                <option value="true">true</option>
                                <option value="false">false</option>
                              </select>
                            ) : predicateDraft.expected.type === "null" ? (
                              <div className="flex items-center rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2 py-1 font-mono text-[length:var(--t-3xs)] text-muted-foreground">
                                {t("bots.workflows.predicate.nullHint")}
                              </div>
                            ) : predicateDraft.expected.type === "string" ||
                              predicateDraft.expected.type === "number" ||
                              predicateDraft.expected.type === "json" ? (
                              <input
                                type="text"
                                aria-label={t("bots.workflows.predicate.expectedValue")}
                                data-testid="workflow-predicate-value"
                                value={predicateDraft.expected.text}
                                onChange={(e) => {
                                  const nextText = e.target.value;
                                  const expectedType = predicateDraft.expected.type;
                                  if (
                                    expectedType !== "string" &&
                                    expectedType !== "number" &&
                                    expectedType !== "json"
                                  ) {
                                    return;
                                  }
                                  updatePredicateDraft(idx, (prev) => ({
                                    ...prev,
                                    expected: { type: expectedType, text: nextText },
                                  }));
                                }}
                                className={`${AF_INPUT_CLASS} font-mono`}
                              />
                            ) : null}
                          </div>
                        </div>
                      ) : null}
                      {step.kind === "decide_rule" ? (
                        <div className="grid grid-cols-2 gap-1.5">
                          {(() => {
                            const validIndices = new Set(
                              branchTargets.map((target) => target.index),
                            );
                            const thenVal =
                              typeof step.thenNextIndex === "number" &&
                              validIndices.has(step.thenNextIndex)
                                ? String(step.thenNextIndex)
                                : "";
                            const elseVal =
                              typeof step.elseNextIndex === "number" &&
                              validIndices.has(step.elseNextIndex)
                                ? String(step.elseNextIndex)
                                : "";
                            return (
                              <>
                                <label className="flex flex-col gap-0.5">
                                  <span className="text-[length:var(--t-3xs)] font-semibold text-muted-foreground">
                                    {t("bots.workflows.predicate.thenNext")}
                                  </span>
                                  <select
                                    data-testid="workflow-then-next"
                                    value={thenVal}
                                    onChange={(e) => {
                                      if (!e.target.value) return;
                                      updateStepField(idx, "thenNextIndex", Number(e.target.value));
                                    }}
                                    className={AF_INPUT_CLASS}
                                  >
                                    {thenVal === "" ? (
                                      <option value="">
                                        {t("bots.workflows.predicate.selectBranchTarget")}
                                      </option>
                                    ) : null}
                                    {branchTargets.map((target) => (
                                      <option key={target.index} value={String(target.index)}>
                                        {target.label}
                                      </option>
                                    ))}
                                  </select>
                                </label>
                                <label className="flex flex-col gap-0.5">
                                  <span className="text-[length:var(--t-3xs)] font-semibold text-muted-foreground">
                                    {t("bots.workflows.predicate.elseNext")}
                                  </span>
                                  <select
                                    data-testid="workflow-else-next"
                                    value={elseVal}
                                    onChange={(e) => {
                                      if (!e.target.value) return;
                                      updateStepField(idx, "elseNextIndex", Number(e.target.value));
                                    }}
                                    className={AF_INPUT_CLASS}
                                  >
                                    {elseVal === "" ? (
                                      <option value="">
                                        {t("bots.workflows.predicate.selectBranchTarget")}
                                      </option>
                                    ) : null}
                                    {branchTargets.map((target) => (
                                      <option key={target.index} value={String(target.index)}>
                                        {target.label}
                                      </option>
                                    ))}
                                  </select>
                                </label>
                              </>
                            );
                          })()}
                        </div>
                      ) : null}
                      {predicateError ? (
                        <div
                          data-testid="workflow-predicate-error"
                          role="alert"
                          style={toneSurfaceStyle()}
                          className="rounded-[var(--r-md)] px-2 py-1 text-[length:var(--t-3xs)] text-[var(--failed,var(--status-failed))]"
                        >
                          {predicateError}
                        </div>
                      ) : null}
                    </div>
                  ) : null}
                  {step.kind === "ask_owner" ? (
                    <input
                      type="text"
                      value={String(step.question ?? "")}
                      onChange={(e) => updateStepField(idx, "question", e.target.value)}
                      placeholder="사용자에게 물어볼 질문"
                      className={AF_INPUT_CLASS}
                    />
                  ) : step.kind === "ai" || step.kind === "review" ? (
                    <input
                      type="text"
                      value={String(step.goalPrompt ?? "")}
                      onChange={(e) => updateStepField(idx, "goalPrompt", e.target.value)}
                      placeholder="단계 지침"
                      className={AF_INPUT_CLASS}
                    />
                  ) : step.kind === "bot_turn" ? (
                    <div className="flex flex-col gap-[var(--s1_5u)]">
                      <div className="flex flex-col gap-[var(--s0_5u)]">
                        <span className="text-[length:var(--t-3xs)] font-semibold text-muted-foreground">
                          {lang === "ko" ? "담당 봇" : "Assignee bot"}
                        </span>
                        {availableBots.length > 0 ? (
                          <select
                            aria-label={lang === "ko" ? "담당 봇" : "Assignee bot"}
                            data-testid={`workflow-bot-turn-assignee-${idx}`}
                            value={String(step.assigneeBotId ?? botId)}
                            onChange={(e) => updateStepField(idx, "assigneeBotId", e.target.value)}
                            className={`${AF_INPUT_CLASS} font-mono`}
                          >
                            {step.assigneeBotId &&
                            !availableBots.some((b) => b.botId === step.assigneeBotId) ? (
                              <option value={String(step.assigneeBotId)}>
                                {String(step.assigneeBotId)}
                              </option>
                            ) : null}
                            {availableBots.map((candidate) => (
                              <option key={candidate.botId} value={candidate.botId}>
                                {candidate.name} ({candidate.botId})
                              </option>
                            ))}
                          </select>
                        ) : (
                          <input
                            type="text"
                            aria-label={lang === "ko" ? "담당 봇" : "Assignee bot"}
                            data-testid={`workflow-bot-turn-assignee-${idx}`}
                            value={String(step.assigneeBotId ?? botId)}
                            onChange={(e) => updateStepField(idx, "assigneeBotId", e.target.value)}
                            placeholder="assigneeBotId"
                            className={`${AF_INPUT_CLASS} font-mono`}
                          />
                        )}
                      </div>
                      <input
                        type="text"
                        data-testid={`workflow-bot-turn-prompt-${idx}`}
                        value={String(step.goalPrompt ?? "")}
                        onChange={(e) => updateStepField(idx, "goalPrompt", e.target.value)}
                        placeholder={lang === "ko" ? "봇에게 전달할 지시" : "Prompt for bot turn"}
                        className={AF_INPUT_CLASS}
                      />
                      <input
                        type="text"
                        data-testid={`workflow-bot-turn-output-${idx}`}
                        value={String(step.outputKey ?? "")}
                        onChange={(e) => updateStepField(idx, "outputKey", e.target.value)}
                        placeholder={lang === "ko" ? "출력 저장 이름" : "Output key"}
                        className={`${AF_INPUT_CLASS} font-mono`}
                      />
                    </div>
                  ) : step.kind === "code" ? (
                    <div className="grid grid-cols-3 gap-[var(--s1_5u)]">
                      <input
                        type="text"
                        aria-label={lang === "ko" ? "코드 명령" : "Code command"}
                        data-testid={`workflow-code-command-${idx}`}
                        value={String(step.command ?? "links.check")}
                        readOnly
                        className={`${AF_INPUT_CLASS} font-mono`}
                      />
                      <input
                        type="text"
                        aria-label={lang === "ko" ? "입력 상태 키" : "Source state key"}
                        data-testid={`workflow-code-source-key-${idx}`}
                        value={String(step.sourceStateKey ?? "input")}
                        onChange={(e) => updateStepField(idx, "sourceStateKey", e.target.value)}
                        placeholder={lang === "ko" ? "입력 원본 이름" : "Source state key"}
                        className={`${AF_INPUT_CLASS} font-mono`}
                      />
                      <input
                        type="text"
                        aria-label={lang === "ko" ? "출력 저장 이름" : "Output key"}
                        data-testid={`workflow-code-output-key-${idx}`}
                        value={String(step.outputKey ?? "")}
                        onChange={(e) => updateStepField(idx, "outputKey", e.target.value)}
                        placeholder={lang === "ko" ? "출력 저장 이름" : "Output key"}
                        className={`${AF_INPUT_CLASS} font-mono`}
                      />
                    </div>
                  ) : step.kind === "extract" ? (
                    <div className="grid grid-cols-2 gap-[var(--s1_5u)]">
                      <input
                        type="text"
                        value={String(step.sourceStateKey ?? "")}
                        onChange={(e) => updateStepField(idx, "sourceStateKey", e.target.value)}
                        placeholder={lang === "ko" ? "입력 원본 이름" : "Source key"}
                        className={`${AF_INPUT_CLASS} font-mono`}
                      />
                      <input
                        type="text"
                        value={String(step.pointer ?? "")}
                        onChange={(e) => updateStepField(idx, "pointer", e.target.value)}
                        placeholder="/path"
                        className={`${AF_INPUT_CLASS} font-mono`}
                      />
                      <select
                        value={String(step.valueType ?? "string")}
                        onChange={(e) => updateStepField(idx, "valueType", e.target.value)}
                        className={AF_INPUT_CLASS}
                      >
                        <option value="string">string</option>
                        <option value="number">number</option>
                        <option value="boolean">boolean</option>
                        <option value="array">array</option>
                        <option value="object">object</option>
                      </select>
                      <input
                        type="text"
                        value={String(step.outputKey ?? "")}
                        onChange={(e) => updateStepField(idx, "outputKey", e.target.value)}
                        placeholder={lang === "ko" ? "출력 저장 이름" : "Output key"}
                        className={`${AF_INPUT_CLASS} font-mono`}
                      />
                    </div>
                  ) : !KNOWN_STEP_KINDS.has(step.kind) ? (
                    <div
                      data-testid={`workflow-step-unknown-${idx}`}
                      className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-[var(--s2u)] py-[var(--s1_5u)] text-[length:var(--t-3xs)] text-muted-foreground"
                    >
                      {lang === "ko"
                        ? `알 수 없는 단계 형식 (${step.kind})입니다. 기존 설정을 그대로 보존합니다.`
                        : `Unknown step kind (${step.kind}). Preserved without modifying its fields.`}
                    </div>
                  ) : step.kind === "delegate_af" ? (
                    <div className="flex flex-col gap-1.5">
                      <div className="flex flex-col gap-0.5">
                        <span className="text-[length:var(--t-3xs)] font-semibold text-muted-foreground">
                          {t("bots.workflows.delegation.repoLabel")}
                        </span>
                        {projects.length > 0 ? (
                          <select
                            aria-label={t("bots.workflows.delegation.repoLabel")}
                            data-testid="workflow-delegate-repo-select"
                            value={String(step.repoId ?? "")}
                            onChange={(e) => updateStepField(idx, "repoId", e.target.value)}
                            className={`${AF_INPUT_CLASS} font-mono`}
                          >
                            {step.repoId && !projects.some((p) => p.id === step.repoId) ? (
                              <option value={String(step.repoId)}>{String(step.repoId)}</option>
                            ) : null}
                            {projects.map((project) => (
                              <option key={project.id} value={project.id}>
                                {project.name} ({project.id})
                              </option>
                            ))}
                          </select>
                        ) : (
                          <input
                            type="text"
                            aria-label={t("bots.workflows.delegation.repoLabel")}
                            data-testid="workflow-delegate-repo-input"
                            value={String(step.repoId ?? "")}
                            onChange={(e) => updateStepField(idx, "repoId", e.target.value)}
                            placeholder="repoId"
                            className={`${AF_INPUT_CLASS} font-mono`}
                          />
                        )}
                      </div>
                      <input
                        type="text"
                        data-testid="workflow-delegate-task-input"
                        value={String(step.taskSummary ?? "")}
                        onChange={(e) => updateStepField(idx, "taskSummary", e.target.value)}
                        placeholder={t("bots.workflows.delegation.taskPlaceholder")}
                        className={AF_INPUT_CLASS}
                      />
                      {!handoffStepsAvailable ? (
                        <span
                          data-testid="workflow-delegate-disabled-note"
                          className="text-[length:var(--t-2xs)] text-[var(--needs,var(--status-waiting))]"
                        >
                          {DELEGATE_UNAVAILABLE_MESSAGE}
                        </span>
                      ) : null}
                    </div>
                  ) : null}
                </div>
              );
            })}

            <div className="flex items-center gap-1.5">
              <select
                data-testid="workflow-add-step-kind"
                value={activeStepKind}
                onChange={(e) => setNewStepKind(e.target.value as WorkflowStepWeb["kind"])}
                className={`${AF_INPUT_CLASS} flex-1`}
              >
                {visibleStepKindOptions.map((opt) => (
                  <option key={opt.kind} value={opt.kind}>
                    {opt.label}
                  </option>
                ))}
              </select>
              <button
                type="button"
                data-testid="workflow-add-step-btn"
                onClick={() =>
                  setStepsDraft((prev) =>
                    reconcileDecideRuleTargets(prev, [
                      ...prev,
                      createDefaultStepDraft(activeStepKind, prev.length, projects[0]?.id, botId),
                    ]),
                  )
                }
                className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
              >
                단계 추가
              </button>
            </div>
          </div>

          <div className="flex justify-end gap-1.5 pt-1">
            <button
              type="button"
              onClick={() => {
                setCreating(false);
                setEditing(null);
              }}
              className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
            >
              취소
            </button>
            <button
              type="button"
              data-testid="workflow-save-btn"
              disabled={busy}
              onClick={() => void handleSave()}
              className={`${AF_BTN_ACTION} px-2.5 py-1 text-[length:var(--t-2xs)]`}
            >
              저장
            </button>
          </div>
        </div>
      ) : null}

      {definitions.length === 0 && !creating ? (
        <div className="rounded-[var(--r-md)] border border-dashed border-[var(--line,var(--border))] px-3 py-4 text-center text-xs text-muted-foreground">
          저장된 다단계 워크플로우가 없습니다.
        </div>
      ) : (
        definitions.map((def) => {
          const delegateRunBlocked = !handoffStepsAvailable && hasDelegateAfStep(def);
          return (
            <div
              key={def.workflowId}
              data-testid={`workflow-card-${def.workflowId}`}
              className="flex flex-col gap-2 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-[min(100%,11rem)] max-w-full flex-1">
                  <div className="flex min-w-0 items-center gap-2">
                    <span
                      data-testid={`workflow-name-${def.workflowId}`}
                      className="min-w-0 truncate font-semibold text-foreground"
                    >
                      {def.name}
                    </span>
                    <ToneBadge tone={def.enabled ? "done" : "refusal"}>
                      {def.enabled ? "활성" : "멈춤"}
                    </ToneBadge>
                  </div>
                  <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    {def.definition.steps.length}단계 · v{def.version}
                    {triggersSkillsAvailable ? ` · ${def.trigger.type}` : ""}
                  </p>
                  {delegateRunBlocked ? (
                    <p
                      data-testid={`workflow-delegate-blocked-${def.workflowId}`}
                      className="mt-1 text-[length:var(--t-2xs)] text-[var(--needs,var(--status-waiting))]"
                    >
                      {DELEGATE_UNAVAILABLE_MESSAGE}
                    </p>
                  ) : null}
                </div>
                {!isReadOnly ? (
                  <div className="flex flex-wrap gap-1">
                    {workflowTrialsAvailable && canMutateTrials ? (
                      <button
                        type="button"
                        data-testid={`workflow-trial-start-${def.workflowId}`}
                        disabled={busy || trialBusy || blockedByGuard}
                        onClick={() => void handleStartTrial(def)}
                        className={`${AF_BTN_SECONDARY} px-2 py-1 text-[length:var(--t-2xs)]`}
                      >
                        {lang === "ko" ? "시범 실행" : "Run trial"}
                      </button>
                    ) : null}
                    <button
                      type="button"
                      data-testid={`workflow-dry-run-${def.workflowId}`}
                      disabled={busy}
                      onClick={() => void handleDryRun(def.workflowId)}
                      className={`${AF_BTN_SECONDARY} px-2 py-1 text-[length:var(--t-2xs)]`}
                    >
                      안전 테스트
                    </button>
                    <button
                      type="button"
                      data-testid={`workflow-run-${def.workflowId}`}
                      disabled={
                        busy ||
                        blockedByGuard ||
                        delegateRunBlocked ||
                        hasUnsupportedWorkflowStep(def, handoffStepsAvailable)
                      }
                      title={
                        hasUnsupportedWorkflowStep(def, handoffStepsAvailable)
                          ? t("bots.workflows.delegation.unsupportedStepBlocked")
                          : undefined
                      }
                      onClick={() => void handleRun(def.workflowId)}
                      className={`${AF_BTN_ACTION} px-2 py-1 text-[length:var(--t-2xs)]`}
                    >
                      실행하기
                    </button>
                    <button
                      type="button"
                      onClick={() => openEditor(def)}
                      className={`${AF_BTN_SECONDARY} px-2 py-1 text-[length:var(--t-2xs)]`}
                    >
                      편집
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleDelete(def.workflowId)}
                      className={`${AF_BTN_DANGER} px-2 py-1 text-[length:var(--t-2xs)]`}
                    >
                      삭제
                    </button>
                  </div>
                ) : null}
              </div>
            </div>
          );
        })
      )}

      {workflowTrialsAvailable ? (
        <WorkflowTrialPanel
          canMutate={canMutateTrials}
          blockedByGuard={blockedByGuard}
          definitions={definitions}
          trial={activeTrial}
          toolCatalog={trialTools}
          toolsLoading={trialToolsLoading}
          busy={trialBusy}
          cancelling={trialCancelling}
          errorMsg={trialError}
          noticeMsg={trialNotice}
          runImmediately={trialRunImmediately}
          onRunImmediatelyChange={setTrialRunImmediately}
          onLoadTools={() => void handleLoadTrialTools()}
          onStartTrial={(def) => void handleStartTrial(def)}
          onInspectTrialById={(trialId) => void handleInspectTrialById(trialId)}
          onConfirmTrial={() => void handleConfirmTrial()}
          onCancelTrial={() => void handleCancelTrial()}
          onAdoptTrial={() => void handleAdoptTrial()}
          onDeleteTrial={() => void handleDeleteTrial()}
          onClearTrial={() => {
            invalidateTrialSession();
            setActiveTrial(null);
            setTrialError(null);
            setTrialNotice(null);
          }}
        />
      ) : null}

      {runs.length > 0 ? (
        <div className="flex flex-col gap-1.5 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-2.5">
          <div className="text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
            최근 실행
          </div>
          {runs.slice(0, 5).map((run) => {
            const display = resolveWorkflowRunDisplay(
              run,
              definitions,
              inspectedRunId === run.workflowRunId && inspectedRunStatus === run.status
                ? inspectedSteps
                : null,
              t,
            );
            return (
              <div
                key={run.workflowRunId}
                data-testid={`workflow-run-row-${run.workflowRunId}`}
                className="flex flex-wrap items-center justify-between gap-2 text-[length:var(--t-2xs)]"
              >
                <span className="flex min-w-0 items-center gap-[var(--s1u)] truncate font-mono text-foreground">
                  {typeof run.runNumber === "number" && run.runNumber > 0 ? (
                    <span
                      data-testid={`workflow-run-number-${run.workflowRunId}`}
                      className="shrink-0 text-muted-foreground"
                    >
                      #{run.runNumber}
                    </span>
                  ) : null}
                  <span
                    data-testid={`workflow-run-version-${run.workflowRunId}`}
                    className="shrink-0 rounded-[var(--r-sm)] bg-[var(--s2,var(--secondary))] px-[var(--s1u)] text-[length:var(--t-3xs)] text-muted-foreground"
                  >
                    v{run.definitionVersion}
                  </span>
                  <span className="truncate">
                    {run.workflowId} ({run.completedSteps}/{run.stepCount})
                  </span>
                </span>
                <div className="flex items-center gap-1.5">
                  <ToneBadge
                    tone={display.tone}
                    testId={`workflow-run-badge-${run.workflowRunId}`}
                    dataAttr={{ "data-tone": display.tone, "data-status": run.status }}
                  >
                    {display.label}
                  </ToneBadge>
                  <button
                    type="button"
                    data-testid={`workflow-run-inspect-${run.workflowRunId}`}
                    onClick={() => void inspectRun(run.workflowRunId)}
                    className={`${AF_BTN_SECONDARY} px-1.5 py-0.5 text-[length:var(--t-2xs)]`}
                  >
                    단계 보기
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      ) : null}

      {inspectedRunId ? (
        <div
          data-testid="workflow-run-inspector"
          className="flex flex-col gap-2 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-2.5 text-[length:var(--t-2xs)]"
        >
          {(() => {
            const currentRun = runs.find((r) => r.workflowRunId === inspectedRunId) ?? inspectedRun;
            const verifiedSet = new Set(currentRun?.verifiedStepIndexes ?? []);
            const currentDisplay = currentRun
              ? resolveWorkflowRunDisplay(
                  currentRun,
                  definitions,
                  inspectedRunStatus === currentRun.status ? inspectedSteps : null,
                  t,
                )
              : null;
            const currentDef = currentRun
              ? definitions.find((d) => d.workflowId === currentRun.workflowId)
              : undefined;
            const isHistoricalSnapshot = Boolean(
              inspectedSnapshot &&
                currentDef &&
                (currentDef.version !== inspectedSnapshot.version ||
                  currentDef.definitionSha256 !== inspectedSnapshot.definitionSha256),
            );
            const canCancelRun = Boolean(
              !isReadOnly && currentRun && !isTerminalRunStatus(currentRun.status),
            );
            return (
              <>
                <div className="flex flex-wrap items-center justify-between gap-[var(--s1_5u)]">
                  <div className="flex min-w-0 flex-wrap items-center gap-[var(--s1_5u)]">
                    <span className="font-mono font-semibold text-foreground">
                      {inspectedRunId}
                    </span>
                    {typeof currentRun?.runNumber === "number" && currentRun.runNumber > 0 ? (
                      <span
                        data-testid="workflow-inspector-run-number"
                        className="font-mono text-[length:var(--t-3xs)] text-muted-foreground"
                      >
                        #{currentRun.runNumber}
                      </span>
                    ) : null}
                    {currentRun ? (
                      <ToneBadge
                        tone="idle"
                        testId="workflow-inspector-version-badge"
                        dataAttr={{ "data-version": String(currentRun.definitionVersion) }}
                      >
                        v{currentRun.definitionVersion} ·{" "}
                        {lang === "ko" ? "읽기 전용" : "Read-only"}
                      </ToneBadge>
                    ) : null}
                  </div>
                  {canCancelRun ? (
                    <button
                      type="button"
                      onClick={() =>
                        void cancelBotWorkflowRun(inspectedRunId).then(() =>
                          reloadOpenPanels(botId),
                        )
                      }
                      className={`${AF_BTN_DANGER} px-2 py-0.5 text-[length:var(--t-3xs)]`}
                    >
                      실행 중단
                    </button>
                  ) : null}
                </div>
                {inspectedSnapshot ? (
                  <div
                    data-testid="workflow-run-snapshot"
                    data-snapshot-version={inspectedSnapshot.version}
                    data-readonly="true"
                    className="flex flex-col gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-[var(--s2u)]"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-[var(--s1u)]">
                      <span className="font-semibold text-foreground">
                        {lang === "ko"
                          ? `실행 당시 v${inspectedSnapshot.version} 판 기록 (읽기 전용)`
                          : `Immutable v${inspectedSnapshot.version} run replay (read-only)`}
                      </span>
                      <span className="font-mono text-[length:var(--t-3xs)] text-muted-foreground">
                        {inspectedSnapshot.nodes.length}
                        {lang === "ko" ? "단계" : " steps"}
                      </span>
                    </div>
                    {isHistoricalSnapshot && currentDef ? (
                      <p
                        data-testid="workflow-run-snapshot-historical-note"
                        className="text-[length:var(--t-3xs)] text-muted-foreground"
                      >
                        {lang === "ko"
                          ? `현재 정의는 v${currentDef.version}이며, 이 화면은 실행 당시 v${inspectedSnapshot.version} 정의를 읽기 전용으로 유지합니다.`
                          : `Current workflow is v${currentDef.version}; this replay preserves the v${inspectedSnapshot.version} snapshot read-only.`}
                      </p>
                    ) : null}
                    <div className="flex flex-col gap-[var(--s1u)]">
                      {inspectedSnapshot.nodes.map((node) => {
                        const badge = resolveDisplayStateBadge(node.displayState, lang);
                        return (
                          <div
                            key={node.nodeId}
                            data-testid={`workflow-snapshot-node-${node.stepIndex}`}
                            data-display-state={node.displayState}
                            data-step-kind={node.kind}
                            className="flex flex-wrap items-center justify-between gap-[var(--s1_5u)] border-t border-[var(--line,var(--border))] pt-[var(--s1u)]"
                          >
                            <div className="flex min-w-0 flex-wrap items-center gap-[var(--s1_5u)]">
                              <span className="font-mono text-[length:var(--t-3xs)] text-muted-foreground">
                                #{node.stepIndex + 1}
                              </span>
                              <span className="font-semibold text-foreground">
                                {node.stepName || formatWorkflowStepKindLabel(node.kind, lang)}
                              </span>
                              <span className="text-[length:var(--t-3xs)] text-muted-foreground">
                                {formatWorkflowStepKindLabel(node.kind, lang)}
                              </span>
                              {node.kind === "decide_rule" &&
                              typeof node.thenNextIndex === "number" &&
                              typeof node.elseNextIndex === "number" ? (
                                <span className="font-mono text-[length:var(--t-3xs)] text-muted-foreground">
                                  {(() => {
                                    const total = inspectedSnapshot.nodes.length;
                                    const thenLabel =
                                      node.thenNextIndex >= total
                                        ? lang === "ko"
                                          ? "종료"
                                          : "end"
                                        : `#${node.thenNextIndex + 1}`;
                                    const elseLabel =
                                      node.elseNextIndex >= total
                                        ? lang === "ko"
                                          ? "종료"
                                          : "end"
                                        : `#${node.elseNextIndex + 1}`;
                                    return lang === "ko"
                                      ? `참→${thenLabel} / 거짓→${elseLabel}`
                                      : `then→${thenLabel} / else→${elseLabel}`;
                                  })()}
                                </span>
                              ) : null}
                            </div>
                            <ToneBadge
                              tone={badge.tone}
                              testId={`workflow-snapshot-node-state-${node.stepIndex}`}
                              dataAttr={{ "data-display-state": node.displayState }}
                            >
                              {badge.label}
                            </ToneBadge>
                          </div>
                        );
                      })}
                    </div>
                  </div>
                ) : null}
                {currentRun &&
                currentDisplay &&
                (currentRun.delegation ||
                  currentRun.status === "NEEDS_YOU" ||
                  (currentRun.status === "SUCCEEDED" &&
                    inspectedSteps.some((s) => s.kind === "delegate_af"))) ? (
                  <div
                    data-testid="workflow-delegation-status"
                    data-tone={currentDisplay.tone}
                    style={toneSurfaceStyle()}
                    className="flex flex-col gap-0.5 rounded-[var(--r-md)] px-2 py-1.5 text-[length:var(--t-3xs)]"
                  >
                    <span className="font-semibold text-foreground">{currentDisplay.label}</span>
                    {currentDisplay.afRunId ? (
                      <span className="font-mono text-muted-foreground">
                        {currentDisplay.afRunId}
                      </span>
                    ) : null}
                    {currentDisplay.reason ? (
                      <span className="text-muted-foreground">{currentDisplay.reason}</span>
                    ) : null}
                  </div>
                ) : null}
                {inspectedSteps.map((s) => {
                  const stepBadge = resolveStepStatusBadge(s, verifiedSet, t);
                  const output = readStepExecutionOutput(s);
                  const errorCode =
                    s.status === "failed" && typeof output?.errorCode === "string"
                      ? output.errorCode
                      : null;
                  const i18nErrorKey = errorCode
                    ? PREDICATE_ERROR_I18N_KEYS.get(errorCode)
                    : undefined;
                  const failureMessage = i18nErrorKey
                    ? t(i18nErrorKey)
                    : typeof output?.message === "string"
                      ? output.message
                      : null;
                  const failureMeta =
                    typeof output?.stateKey === "string" && typeof output?.op === "string"
                      ? `${output.stateKey} ${output.op}`
                      : null;
                  return (
                    <div
                      key={`${s.stepIndex}-${s.attempt}`}
                      data-testid={`workflow-inspected-step-${s.stepIndex}-${s.attempt}`}
                      className="flex flex-col gap-1 border-t border-[var(--line,var(--border))] pt-1"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-mono">
                          #{s.stepIndex + 1} {s.kind}
                        </span>
                        <ToneBadge
                          tone={stepBadge.tone}
                          testId={`workflow-step-badge-${s.stepIndex}-${s.attempt}`}
                          dataAttr={{
                            "data-tone": stepBadge.tone,
                            ...(stepBadge.verified !== undefined
                              ? { "data-verified": String(stepBadge.verified) }
                              : {}),
                          }}
                        >
                          {stepBadge.label}
                        </ToneBadge>
                      </div>
                      {errorCode ? (
                        <div
                          data-testid="workflow-step-failure"
                          style={toneSurfaceStyle()}
                          className="flex flex-col gap-0.5 rounded-[var(--r-md)] px-2 py-1 text-[length:var(--t-3xs)] text-[var(--failed,var(--status-failed))]"
                        >
                          <span className="font-mono font-semibold">{errorCode}</span>
                          {failureMessage && failureMessage !== errorCode ? (
                            <span>{failureMessage}</span>
                          ) : null}
                          {failureMeta ? (
                            <span className="font-mono text-[length:var(--t-3xs)] opacity-80">
                              {failureMeta}
                            </span>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                  );
                })}
                {inspectedHandoffs
                  .filter((h) => h.state === "dispatched" || h.state === "queued")
                  .map((h) => {
                    const delegateBlocked = !handoffStepsAvailable && h.kind === "delegate_af";
                    return (
                      <div
                        key={h.handoffId}
                        data-testid={`workflow-handoff-row-${h.handoffId}`}
                        className="flex items-center justify-between gap-2 rounded-[var(--r-md)] bg-[var(--sunk,var(--panel))] p-2"
                      >
                        <span>
                          {delegateBlocked
                            ? DELEGATE_UNAVAILABLE_MESSAGE
                            : h.kind === "delegate_af"
                              ? t("bots.workflows.delegation.handoffPrompt")
                              : `확인 대기 (${h.kind})`}
                        </span>
                        <div className="flex gap-1.5">
                          {!delegateBlocked ? (
                            <button
                              type="button"
                              disabled={busy || blockedByGuard}
                              data-testid={`handoff-approve-${h.handoffId}`}
                              onClick={() => void handleHandoffDecision(inspectedRunId, h, true)}
                              className={`${AF_BTN_ACTION} px-2 py-0.5 text-[length:var(--t-2xs)]`}
                            >
                              승인
                            </button>
                          ) : null}
                          <button
                            type="button"
                            disabled={busy || blockedByGuard}
                            data-testid={`handoff-reject-${h.handoffId}`}
                            onClick={() => void handleHandoffDecision(inspectedRunId, h, false)}
                            className={`${AF_BTN_DANGER} px-2 py-0.5 text-[length:var(--t-2xs)]`}
                          >
                            거절
                          </button>
                        </div>
                      </div>
                    );
                  })}
              </>
            );
          })()}
        </div>
      ) : null}
    </div>
  );
}
