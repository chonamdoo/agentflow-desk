import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import {
  type HandoffKind,
  P45_WORKFLOW_LIMITS,
  type P45ActionClass,
  type WorkflowDefinition,
  WorkflowDefinitionSchema,
  type WorkflowPredicate,
  type WorkflowRunRecord,
  type WorkflowStepSpec,
} from "../../../../../packages/contracts/src/p45-workflows.js";
import type { HandoffDispatch } from "./handoff-dispatch.js";
import type { WorkflowStore } from "./workflow-store.js";

const FORBIDDEN_PATH_SEGMENTS = new Set([".git", ".agent-flow", "agent-flow", ".."]);

const FORBIDDEN_SQL_TOKENS_RE =
  /\b(insert|update|delete|drop|create|alter|attach|detach|pragma|vacuum|reindex|replace|trigger|load_extension)\b/i;

export const WORKFLOW_TEST_GUARD_SYMBOL: unique symbol = Symbol("p45.workflow.testGuard");

export interface WorkflowTestGuardOverrides {
  disableTabularCaps?: boolean;
}

const vitestWorkflowGuards = new WeakMap<WorkflowRunner, WorkflowTestGuardOverrides>();

export function setWorkflowGuardOverrideForVitest(
  runner: WorkflowRunner,
  overrides: WorkflowTestGuardOverrides | null,
): void {
  if (process.env.VITEST !== "true") {
    throw new Error("test_guard_forbidden_outside_vitest");
  }
  if (overrides === null) {
    vitestWorkflowGuards.delete(runner);
    return;
  }
  vitestWorkflowGuards.set(runner, overrides);
}

function getWorkflowGuardOverrides(runner: WorkflowRunner): WorkflowTestGuardOverrides | undefined {
  if (process.env.VITEST !== "true") {
    return undefined;
  }
  return vitestWorkflowGuards.get(runner);
}

export interface WorkflowPolicyPort {
  decide: (input: {
    readonly botId: string;
    readonly runId: string;
    readonly tool: string;
    readonly actionClass: P45ActionClass;
    readonly reversible: boolean;
    readonly target: string;
    readonly payloadSha256: string;
    readonly taint: 0 | 1;
    readonly policyEpoch: number;
  }) => { readonly kind: "allow" | "ask" | "deny"; readonly rule: string };
}

export interface JailedScratchFilePort {
  readFile: (botId: string, relPath: string) => Promise<string> | string;
  writeFile: (botId: string, relPath: string, content: string) => Promise<void> | void;
}

export interface ConnectorReadPort {
  read: (input: {
    readonly botId: string;
    readonly connectorId: string;
    readonly operation: string;
    readonly params: Record<string, unknown>;
  }) =>
    | Promise<{ readonly data: unknown; readonly untrusted?: boolean }>
    | {
        readonly data: unknown;
        readonly untrusted?: boolean;
      };
}

export interface JailCodeExecPort {
  run: (input: {
    readonly botId: string;
    readonly scratchSubdir: string;
    readonly command: string;
    readonly args: ReadonlyArray<string>;
    readonly shell: false;
  }) =>
    | Promise<{ readonly exitCode: number; readonly stdout: string }>
    | {
        readonly exitCode: number;
        readonly stdout: string;
      };
}

export interface WorkflowRunnerOptions {
  readonly store: WorkflowStore;
  readonly handoffs: HandoffDispatch;
  readonly policy: WorkflowPolicyPort;
  readonly files: JailedScratchFilePort;
  readonly connectors: ConnectorReadPort;
  readonly codeExec: JailCodeExecPort;
}

export interface WorkflowExecutionOutcome {
  readonly run: WorkflowRunRecord;
  readonly totalLlmCalls: number;
  readonly pendingHandoff?: {
    readonly handoffId: string;
    readonly generation: number;
    readonly kind: HandoffKind;
    readonly rawToken: string;
  };
  readonly failureCode?: string;
}

function assertSafeScratchRelativePath(relPath: string): void {
  if (relPath.startsWith("/") || relPath.includes("\\") || relPath.includes("\0")) {
    throw new Error("E_WF_UNSAFE_PATH");
  }
  const segments = relPath.split("/").filter((s) => s.length > 0);
  if (segments.length === 0) {
    throw new Error("E_WF_UNSAFE_PATH");
  }
  for (const segment of segments) {
    if (FORBIDDEN_PATH_SEGMENTS.has(segment)) {
      throw new Error("E_WF_CODE_IN_REPO");
    }
  }
}

function evaluatePredicate(state: Record<string, unknown>, predicate: WorkflowPredicate): boolean {
  const actual = Object.hasOwn(state, predicate.stateKey) ? state[predicate.stateKey] : undefined;
  switch (predicate.op) {
    case "exists":
      return actual !== undefined && actual !== null;
    case "non_empty":
      if (typeof actual === "string") return actual.trim().length > 0;
      if (Array.isArray(actual)) return actual.length > 0;
      if (actual && typeof actual === "object") return Object.keys(actual).length > 0;
      return false;
    case "equals":
      return actual === predicate.expected;
    case "not_equals":
      return actual !== predicate.expected;
    case "gt":
      return (
        typeof actual === "number" &&
        typeof predicate.expected === "number" &&
        actual > predicate.expected
      );
    case "gte":
      return (
        typeof actual === "number" &&
        typeof predicate.expected === "number" &&
        actual >= predicate.expected
      );
    case "lt":
      return (
        typeof actual === "number" &&
        typeof predicate.expected === "number" &&
        actual < predicate.expected
      );
    case "lte":
      return (
        typeof actual === "number" &&
        typeof predicate.expected === "number" &&
        actual <= predicate.expected
      );
  }
}

export function parseCsvRfc4180(csvText: string): Array<Record<string, string | number>> {
  const rows: string[][] = [];
  let currentRow: string[] = [];
  let field = "";
  let inQuotes = false;

  for (let i = 0; i < csvText.length; i += 1) {
    const ch = csvText[i];
    if (inQuotes) {
      if (ch === '"') {
        if (csvText[i + 1] === '"') {
          field += '"';
          i += 1;
        } else {
          inQuotes = false;
        }
      } else {
        field += ch;
      }
      continue;
    }
    if (ch === '"') {
      inQuotes = true;
    } else if (ch === ",") {
      currentRow.push(field);
      field = "";
    } else if (ch === "\r") {
      if (csvText[i + 1] === "\n") {
        i += 1;
      }
      currentRow.push(field);
      rows.push(currentRow);
      currentRow = [];
      field = "";
    } else if (ch === "\n") {
      currentRow.push(field);
      rows.push(currentRow);
      currentRow = [];
      field = "";
    } else {
      field += ch;
    }
  }
  if (field.length > 0 || currentRow.length > 0) {
    currentRow.push(field);
    rows.push(currentRow);
  }

  const headerRow = rows[0];
  if (!headerRow || headerRow.length === 0) {
    return [];
  }
  const headers = headerRow.map((h) => h.trim().replace(/[^a-zA-Z0-9_]/g, "_"));
  const parsed: Array<Record<string, string | number>> = [];
  for (let r = 1; r < rows.length; r += 1) {
    const dataRow = rows[r];
    if (!dataRow || (dataRow.length === 1 && dataRow[0]?.trim() === "")) {
      continue;
    }
    const obj: Record<string, string | number> = {};
    for (let c = 0; c < headers.length; c += 1) {
      const colName = headers[c];
      if (!colName) {
        continue;
      }
      const rawCell = (dataRow[c] ?? "").trim();
      if (/^-?(0|[1-9][0-9]*)(\.[0-9]+)?$/.test(rawCell)) {
        const asNum = Number(rawCell);
        obj[colName] = Number.isFinite(asNum) ? asNum : rawCell;
      } else {
        obj[colName] = rawCell;
      }
    }
    parsed.push(obj);
  }
  return parsed;
}

function assertReadOnlyTabularSql(sql: string): string {
  const trimmed = sql.trim();
  if (trimmed.includes(";")) {
    throw new Error("E_TABULAR_SQL_MULTI_STATEMENT");
  }
  if (!/^(select|with)\b/i.test(trimmed)) {
    throw new Error("E_TABULAR_SQL_READ_ONLY_REQUIRED");
  }
  if (FORBIDDEN_SQL_TOKENS_RE.test(trimmed)) {
    throw new Error("E_TABULAR_SQL_FORBIDDEN_KEYWORD");
  }
  return trimmed;
}

export function executeBoundedTabularQuery(input: {
  readonly format: "csv" | "json";
  readonly source: unknown;
  readonly sql: string;
  readonly maxRows: number;
  readonly maxOutputBytes: number;
  readonly disableCaps?: boolean;
}): {
  readonly rows: Array<Record<string, unknown>>;
  readonly rowCount: number;
  readonly truncated: boolean;
  readonly outputBytes: number;
} {
  const safeSql = assertReadOnlyTabularSql(input.sql);
  let records: Array<Record<string, unknown>>;
  if (input.format === "csv") {
    if (typeof input.source !== "string") {
      throw new Error("E_TABULAR_CSV_STRING_REQUIRED");
    }
    records = parseCsvRfc4180(input.source);
  } else {
    const raw = typeof input.source === "string" ? JSON.parse(input.source) : input.source;
    if (!Array.isArray(raw)) {
      throw new Error("E_TABULAR_JSON_ARRAY_REQUIRED");
    }
    records = raw.filter(
      (item): item is Record<string, unknown> =>
        item !== null && typeof item === "object" && !Array.isArray(item),
    );
  }

  const colSet = new Set<string>();
  for (const rec of records) {
    for (const key of Object.keys(rec)) {
      const sanitized = key.replace(/[^a-zA-Z0-9_]/g, "_");
      if (/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(sanitized)) {
        colSet.add(sanitized);
      }
    }
  }

  const columns = Array.from(colSet);
  const memDb = new DatabaseSync(":memory:");
  try {
    if (columns.length === 0) {
      memDb.exec("CREATE TABLE rows (__empty TEXT)");
    } else {
      const colDefs = columns.map((c) => `"${c}"`).join(", ");
      memDb.exec(`CREATE TABLE rows (${colDefs})`);
      const placeholders = columns.map(() => "?").join(", ");
      const insertStmt = memDb.prepare(`INSERT INTO rows (${colDefs}) VALUES (${placeholders})`);
      for (const rec of records) {
        const vals = columns.map((c) => {
          const val = rec[c];
          if (val === undefined || val === null) return null;
          if (typeof val === "string" || typeof val === "number") return val;
          if (typeof val === "boolean") return val ? 1 : 0;
          return JSON.stringify(val);
        });
        insertStmt.run(...vals);
      }
    }

    const rawRows = memDb.prepare(safeSql).all() as Array<Record<string, unknown>>;
    const effectiveMaxRows = input.disableCaps
      ? rawRows.length
      : Math.min(input.maxRows, P45_WORKFLOW_LIMITS.maxTabularRows);
    const effectiveMaxBytes = input.disableCaps
      ? Number.MAX_SAFE_INTEGER
      : Math.min(input.maxOutputBytes, P45_WORKFLOW_LIMITS.handedInputMaxBytes);

    const boundedRows: Array<Record<string, unknown>> = [];
    let truncated = rawRows.length > effectiveMaxRows;

    for (let i = 0; i < Math.min(rawRows.length, effectiveMaxRows); i += 1) {
      const row = rawRows[i];
      if (!row) {
        continue;
      }
      boundedRows.push(row);
      const bytes = Buffer.byteLength(JSON.stringify(boundedRows), "utf8");
      if (bytes > effectiveMaxBytes) {
        boundedRows.pop();
        truncated = true;
        break;
      }
    }

    const finalBytes = Buffer.byteLength(JSON.stringify(boundedRows), "utf8");
    return {
      rows: boundedRows,
      rowCount: boundedRows.length,
      truncated,
      outputBytes: finalBytes,
    };
  } finally {
    memDb.close();
  }
}

function capValueForHandoff(
  value: unknown,
  maxBytes: number,
): {
  readonly capped: unknown;
  readonly bytes: number;
  readonly truncated: boolean;
} {
  const serialized = JSON.stringify(value ?? null);
  const bytes = Buffer.byteLength(serialized, "utf8");
  if (bytes <= maxBytes) {
    return { capped: value, bytes, truncated: false };
  }
  const truncatedStr = serialized.slice(0, Math.max(0, maxBytes - 64));
  const envelope = { truncated: true, preview: truncatedStr };
  const envBytes = Buffer.byteLength(JSON.stringify(envelope), "utf8");
  return { capped: envelope, bytes: envBytes, truncated: true };
}

function sha256Hex(value: unknown): string {
  return createHash("sha256")
    .update(JSON.stringify(value ?? null), "utf8")
    .digest("hex");
}

function isHandoffStep(
  step: WorkflowStepSpec,
): step is Extract<WorkflowStepSpec, { kind: HandoffKind }> {
  return (
    step.kind === "ai" ||
    step.kind === "review" ||
    step.kind === "ask_owner" ||
    step.kind === "delegate_af"
  );
}

export class WorkflowRunner {
  readonly [WORKFLOW_TEST_GUARD_SYMBOL] = true;
  private readonly store: WorkflowStore;
  private readonly handoffs: HandoffDispatch;
  private readonly policy: WorkflowPolicyPort;
  private readonly files: JailedScratchFilePort;
  private readonly connectors: ConnectorReadPort;
  private readonly codeExec: JailCodeExecPort;

  constructor(options: WorkflowRunnerOptions) {
    this.store = options.store;
    this.handoffs = options.handoffs;
    this.policy = options.policy;
    this.files = options.files;
    this.connectors = options.connectors;
    this.codeExec = options.codeExec;
  }

  async startRun(input: {
    readonly workflowRunId: string;
    readonly definition: WorkflowDefinition;
    readonly initialState: Record<string, unknown>;
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly policyEpoch: number;
    readonly nowMs: number;
  }): Promise<WorkflowExecutionOutcome> {
    const def = WorkflowDefinitionSchema.parse(input.definition);
    this.store.createRun({
      workflowRunId: input.workflowRunId,
      workflowId: def.workflowId,
      botId: def.botId,
      stepCount: def.steps.length,
      initialState: input.initialState,
      taint: input.taint,
      authorityCeiling: input.authorityCeiling,
      policyEpoch: input.policyEpoch,
      nowMs: input.nowMs,
    });
    return this.executeFromCurrentStep(input.workflowRunId, def, input.nowMs);
  }

  async resumeAfterHandoff(input: {
    readonly workflowRunId: string;
    readonly definition: WorkflowDefinition;
    readonly handoffId: string;
    readonly generation: number;
    readonly rawToken: string;
    readonly output: unknown;
    readonly nowMs: number;
  }): Promise<WorkflowExecutionOutcome> {
    const def = WorkflowDefinitionSchema.parse(input.definition);
    const run = this.store.getRun(input.workflowRunId);
    if (!run) {
      throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
    }
    if (run.status !== "WAITING_HANDOFF") {
      return {
        run,
        totalLlmCalls: this.store.getTotalLlmCalls(run.workflowRunId),
        failureCode: "E_WORKFLOW_NOT_WAITING_HANDOFF",
      };
    }

    const consumed = this.handoffs.consumeHandoff({
      handoffId: input.handoffId,
      generation: input.generation,
      rawToken: input.rawToken,
      result: input.output,
      nowMs: input.nowMs,
    });

    if (!consumed.ok) {
      return {
        run,
        totalLlmCalls: this.store.getTotalLlmCalls(run.workflowRunId),
        failureCode: `E_HANDOFF_${consumed.reason.toUpperCase()}`,
      };
    }

    if (
      consumed.record.workflowRunId !== run.workflowRunId ||
      consumed.record.stepIndex !== run.currentStepIndex
    ) {
      return {
        run,
        totalLlmCalls: this.store.getTotalLlmCalls(run.workflowRunId),
        failureCode: "E_HANDOFF_STEP_MISMATCH",
      };
    }

    const step = def.steps[run.currentStepIndex];
    if (!step || !isHandoffStep(step)) {
      return {
        run,
        totalLlmCalls: this.store.getTotalLlmCalls(run.workflowRunId),
        failureCode: "E_WORKFLOW_STEP_INVALID",
      };
    }

    const state = JSON.parse(run.stateJson) as Record<string, unknown>;
    state[step.outputKey] = input.output;
    const llmCalls = step.kind === "ai" || step.kind === "review" ? 1 : 0;

    this.store.recordStepExecution({
      workflowRunId: run.workflowRunId,
      stepIndex: run.currentStepIndex,
      kind: step.kind,
      status: "succeeded",
      inputPayload: { handoffId: input.handoffId, generation: input.generation },
      outputPayload: input.output,
      llmCalls,
      startedAt: consumed.record.createdAt,
      endedAt: input.nowMs,
    });

    const nextIndex = run.currentStepIndex + 1;
    const nextCompleted = run.completedSteps + 1;
    const finished = nextIndex >= def.steps.length;

    const updated = this.store.updateRunProgress({
      workflowRunId: run.workflowRunId,
      status: finished ? "SUCCEEDED" : "RUNNING",
      completedSteps: finished ? def.steps.length : nextCompleted,
      currentStepIndex: nextIndex,
      state,
      taint: run.taint,
      authorityCeiling: run.authorityCeiling,
      nowMs: input.nowMs,
    });

    if (finished) {
      return {
        run: updated,
        totalLlmCalls: this.store.getTotalLlmCalls(run.workflowRunId),
      };
    }
    return this.executeFromCurrentStep(run.workflowRunId, def, input.nowMs);
  }

  private async executeFromCurrentStep(
    workflowRunId: string,
    def: WorkflowDefinition,
    nowMs: number,
  ): Promise<WorkflowExecutionOutcome> {
    const guards = getWorkflowGuardOverrides(this);
    let iterations = 0;
    const maxIterations = def.steps.length * 2;

    while (iterations < maxIterations) {
      iterations += 1;
      const run = this.store.getRun(workflowRunId);
      if (!run) {
        throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
      }
      if (run.currentStepIndex >= def.steps.length) {
        const done = this.store.updateRunProgress({
          workflowRunId,
          status: "SUCCEEDED",
          completedSteps: def.steps.length,
          currentStepIndex: def.steps.length,
          state: JSON.parse(run.stateJson) as Record<string, unknown>,
          taint: run.taint,
          authorityCeiling: run.authorityCeiling,
          nowMs,
        });
        return { run: done, totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId) };
      }

      const step = def.steps[run.currentStepIndex];
      if (!step) {
        throw new Error("E_WORKFLOW_STEP_OUT_OF_RANGE");
      }

      const state = JSON.parse(run.stateJson) as Record<string, unknown>;
      let nextTaint: 0 | 1 = run.taint;
      let nextCeiling = run.authorityCeiling;

      if (isHandoffStep(step)) {
        const pickedInputs: Record<string, unknown> = {};
        for (const key of step.inputStateKeys) {
          if (Object.hasOwn(state, key)) {
            pickedInputs[key] = state[key];
          }
        }
        const boundedInput = capValueForHandoff(
          pickedInputs,
          P45_WORKFLOW_LIMITS.handedInputMaxBytes,
        );
        const goal: Record<string, unknown> = {
          stepName: step.stepName,
          kind: step.kind,
          inputs: boundedInput.capped,
          truncated: boundedInput.truncated,
          taint: nextTaint,
          authorityCeiling: nextCeiling,
        };
        if (step.kind === "ai" || step.kind === "review") {
          goal.goalPrompt = step.goalPrompt;
        } else if (step.kind === "ask_owner") {
          goal.question = step.question;
        } else {
          goal.repoId = step.repoId;
          goal.taskSummary = step.taskSummary;
        }

        const issued = this.handoffs.issueHandoff({
          workflowRunId,
          stepIndex: run.currentStepIndex,
          kind: step.kind,
          goal,
          deadlineAt: nowMs + step.deadlineMs,
          nowMs,
          dispatchImmediately: true,
        });

        this.store.recordStepExecution({
          workflowRunId,
          stepIndex: run.currentStepIndex,
          kind: step.kind,
          status: "waiting_handoff",
          inputPayload: goal,
          outputPayload: {
            handoffId: issued.record.handoffId,
            generation: issued.record.generation,
          },
          llmCalls: 0,
          startedAt: nowMs,
          endedAt: nowMs,
        });

        const waiting = this.store.updateRunProgress({
          workflowRunId,
          status: "WAITING_HANDOFF",
          completedSteps: run.completedSteps,
          currentStepIndex: run.currentStepIndex,
          state,
          taint: nextTaint,
          authorityCeiling: nextCeiling,
          nowMs,
        });

        return {
          run: waiting,
          totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
          pendingHandoff: {
            handoffId: issued.record.handoffId,
            generation: issued.record.generation,
            kind: step.kind,
            rawToken: issued.rawToken,
          },
        };
      }

      let nextStepIndex = run.currentStepIndex + 1;
      let stepOutput: unknown = null;

      try {
        if (step.kind === "check") {
          const passed = evaluatePredicate(state, step.predicate);
          stepOutput = { passed };
          if (step.outputKey) {
            state[step.outputKey] = passed;
          }
          if (!passed) {
            this.store.recordStepExecution({
              workflowRunId,
              stepIndex: run.currentStepIndex,
              kind: step.kind,
              status: "failed",
              inputPayload: step.predicate,
              outputPayload: stepOutput,
              llmCalls: 0,
              startedAt: nowMs,
              endedAt: nowMs,
            });
            const failed = this.store.updateRunProgress({
              workflowRunId,
              status: "FAILED",
              completedSteps: run.completedSteps,
              currentStepIndex: run.currentStepIndex,
              state,
              taint: nextTaint,
              authorityCeiling: nextCeiling,
              nowMs,
            });
            return {
              run: failed,
              totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
              failureCode: "E_WORKFLOW_CHECK_FAILED",
            };
          }
        } else if (step.kind === "file") {
          assertSafeScratchRelativePath(step.relPath);
          const actionClass: P45ActionClass = step.mode === "read" ? "read_local" : "write_scoped";
          const decision = this.policy.decide({
            botId: def.botId,
            runId: workflowRunId,
            tool: `workflow.file.${step.mode}`,
            actionClass,
            reversible: true,
            target: step.relPath,
            payloadSha256: sha256Hex({ relPath: step.relPath, mode: step.mode }),
            taint: nextTaint,
            policyEpoch: run.policyEpoch,
          });
          if (decision.kind !== "allow") {
            throw new Error(`E_POLICY_${decision.kind.toUpperCase()}`);
          }
          if (step.mode === "read") {
            const rawContent = await this.files.readFile(def.botId, step.relPath);
            const bounded = capValueForHandoff(rawContent, P45_WORKFLOW_LIMITS.handedInputMaxBytes);
            state[step.outputKey] = bounded.capped;
            stepOutput = { bytes: bounded.bytes, truncated: bounded.truncated };
          } else {
            const val = step.contentFromStateKey ? state[step.contentFromStateKey] : "";
            const content = typeof val === "string" ? val : JSON.stringify(val ?? "");
            await this.files.writeFile(def.botId, step.relPath, content);
            state[step.outputKey] = { written: true, bytes: Buffer.byteLength(content, "utf8") };
            stepOutput = state[step.outputKey];
          }
        } else if (step.kind === "tabular_query") {
          const source = state[step.sourceStateKey];
          const queryResult = executeBoundedTabularQuery({
            format: step.inputFormat,
            source,
            sql: step.sql,
            maxRows: step.maxRows,
            maxOutputBytes: step.maxOutputBytes,
            disableCaps: guards?.disableTabularCaps,
          });
          state[step.outputKey] = queryResult;
          stepOutput = {
            rowCount: queryResult.rowCount,
            outputBytes: queryResult.outputBytes,
            truncated: queryResult.truncated,
          };
        } else if (step.kind === "connector_read") {
          const actionClass: P45ActionClass = step.verifiedReadOnly
            ? "read_remote_verified"
            : "read_remote";
          const decision = this.policy.decide({
            botId: def.botId,
            runId: workflowRunId,
            tool: `connector.${step.connectorId}.${step.operation}`,
            actionClass,
            reversible: true,
            target: step.connectorId,
            payloadSha256: sha256Hex(step.params),
            taint: nextTaint,
            policyEpoch: run.policyEpoch,
          });
          if (decision.kind !== "allow") {
            throw new Error(`E_POLICY_${decision.kind.toUpperCase()}`);
          }
          const readResult = await this.connectors.read({
            botId: def.botId,
            connectorId: step.connectorId,
            operation: step.operation,
            params: step.params,
          });
          if (readResult.untrusted) {
            nextTaint = 1;
            nextCeiling = Math.min(nextCeiling, 1);
          }
          const bounded = capValueForHandoff(
            readResult.data,
            P45_WORKFLOW_LIMITS.handedInputMaxBytes,
          );
          state[step.outputKey] = bounded.capped;
          stepOutput = {
            bytes: bounded.bytes,
            truncated: bounded.truncated,
            taint: nextTaint,
          };
        } else if (step.kind === "decide_rule") {
          const matched = evaluatePredicate(state, step.predicate);
          nextStepIndex = matched ? step.thenNextIndex : step.elseNextIndex;
          stepOutput = { matched, nextStepIndex };
        } else if (step.kind === "code") {
          assertSafeScratchRelativePath(step.scratchSubdir);
          const decision = this.policy.decide({
            botId: def.botId,
            runId: workflowRunId,
            tool: `workflow.code.${step.command}`,
            actionClass: "write_scoped",
            reversible: true,
            target: step.scratchSubdir,
            payloadSha256: sha256Hex({ command: step.command, args: step.args }),
            taint: nextTaint,
            policyEpoch: run.policyEpoch,
          });
          if (decision.kind !== "allow") {
            throw new Error(`E_POLICY_${decision.kind.toUpperCase()}`);
          }
          const execResult = await this.codeExec.run({
            botId: def.botId,
            scratchSubdir: step.scratchSubdir,
            command: step.command,
            args: step.args,
            shell: false,
          });
          if (execResult.exitCode !== 0) {
            throw new Error(`E_WF_CODE_EXIT_${execResult.exitCode}`);
          }
          const bounded = capValueForHandoff(
            execResult.stdout,
            P45_WORKFLOW_LIMITS.handedInputMaxBytes,
          );
          state[step.outputKey] = bounded.capped;
          stepOutput = { exitCode: execResult.exitCode, bytes: bounded.bytes };
        }
      } catch (error) {
        const code = error instanceof Error ? error.message : "E_WORKFLOW_STEP_FAILED";
        this.store.recordStepExecution({
          workflowRunId,
          stepIndex: run.currentStepIndex,
          kind: step.kind,
          status: "failed",
          inputPayload: { stepName: step.stepName },
          outputPayload: { error: code },
          llmCalls: 0,
          startedAt: nowMs,
          endedAt: nowMs,
        });
        const failed = this.store.updateRunProgress({
          workflowRunId,
          status: code.startsWith("E_POLICY_ASK") ? "NEEDS_YOU" : "FAILED",
          completedSteps: run.completedSteps,
          currentStepIndex: run.currentStepIndex,
          state,
          taint: nextTaint,
          authorityCeiling: nextCeiling,
          nowMs,
        });
        return {
          run: failed,
          totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
          failureCode: code,
        };
      }

      this.store.recordStepExecution({
        workflowRunId,
        stepIndex: run.currentStepIndex,
        kind: step.kind,
        status: "succeeded",
        inputPayload: { stepName: step.stepName },
        outputPayload: stepOutput,
        llmCalls: 0,
        startedAt: nowMs,
        endedAt: nowMs,
      });

      const reachedEnd = nextStepIndex >= def.steps.length;
      const nextCompleted = reachedEnd
        ? def.steps.length
        : Math.min(def.steps.length, Math.max(run.completedSteps + 1, nextStepIndex));

      const progressed = this.store.updateRunProgress({
        workflowRunId,
        status: reachedEnd ? "SUCCEEDED" : "RUNNING",
        completedSteps: nextCompleted,
        currentStepIndex: nextStepIndex,
        state,
        taint: nextTaint,
        authorityCeiling: nextCeiling,
        nowMs,
      });

      if (reachedEnd) {
        return {
          run: progressed,
          totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
        };
      }
    }

    const stalled = this.store.getRun(workflowRunId);
    if (!stalled) {
      throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
    }
    const failedLoop = this.store.updateRunProgress({
      workflowRunId,
      status: "FAILED",
      completedSteps: stalled.completedSteps,
      currentStepIndex: stalled.currentStepIndex,
      state: JSON.parse(stalled.stateJson) as Record<string, unknown>,
      taint: stalled.taint,
      authorityCeiling: stalled.authorityCeiling,
      nowMs,
    });
    return {
      run: failedLoop,
      totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
      failureCode: "E_WORKFLOW_MAX_ITERATIONS",
    };
  }
}
