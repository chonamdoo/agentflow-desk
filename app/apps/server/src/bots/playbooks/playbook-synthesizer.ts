import {
  P45_WORKFLOW_LIMITS,
  type PlaybookParameter,
  type PlaybookRecord,
  type PlaybookStep,
  type PlaybookStructuralTarget,
  type RawTeachEvent,
  RawTeachEventSchema,
} from "../../../../../packages/contracts/src/p45-workflows.js";
import type { PlaybookStore } from "./playbook-store.js";

const SECRET_PATTERNS: ReadonlyArray<{ readonly category: string; readonly pattern: RegExp }> = [
  { category: "openai_key", pattern: /\bsk-[A-Za-z0-9_-]{16,}\b/g },
  { category: "anthropic_key", pattern: /\bsk-ant-[A-Za-z0-9_-]{12,}\b/g },
  { category: "github_token", pattern: /\bgh[pousr]_[A-Za-z0-9]{20,}\b/g },
  { category: "aws_access_key", pattern: /\bAKIA[0-9A-Z]{16}\b/g },
  { category: "slack_token", pattern: /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/g },
  { category: "google_api_key", pattern: /\bAIza[0-9A-Za-z_-]{30,}\b/g },
  { category: "af_broker_token", pattern: /\baf_(?:tok|cap)_[A-Za-z0-9_-]{12,}\b/g },
  {
    category: "jwt_token",
    pattern: /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/g,
  },
  {
    category: "pem_private_key",
    pattern: /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----/g,
  },
  { category: "bearer_header", pattern: /\bBearer\s+[A-Za-z0-9._~+/-]{12,}=*/gi },
  { category: "email_pii", pattern: /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g },
  {
    category: "phone_pii",
    pattern: /(?<!\w)(?:\+?\d{1,3}[-.\s]?)?(?:\(?\d{2,4}\)?[-.\s]?)\d{3,4}[-.\s]?\d{4}(?!\w)/g,
  },
  { category: "card_pii", pattern: /\b(?:\d[ -]*?){13,19}\b/g },
];

const SENSITIVE_FIELD_NAME_RE =
  /(password|passwd|secret|token|api[_-]?key|otp|pin|cvv|cvc|ssn|card|auth)/i;

export const PLAYBOOK_TEST_GUARD_SYMBOL: unique symbol = Symbol("p45.playbook.testGuard");

export interface PlaybookTestGuardOverrides {
  disableSecretScrub?: boolean;
}

const vitestPlaybookGuards = new WeakMap<PlaybookSynthesizer, PlaybookTestGuardOverrides>();

export function setPlaybookGuardOverrideForVitest(
  synthesizer: PlaybookSynthesizer,
  overrides: PlaybookTestGuardOverrides | null,
): void {
  if (process.env.VITEST !== "true") {
    throw new Error("test_guard_forbidden_outside_vitest");
  }
  if (overrides === null) {
    vitestPlaybookGuards.delete(synthesizer);
    return;
  }
  vitestPlaybookGuards.set(synthesizer, overrides);
}

function getPlaybookGuardOverrides(
  synthesizer: PlaybookSynthesizer,
): PlaybookTestGuardOverrides | undefined {
  if (process.env.VITEST !== "true") {
    return undefined;
  }
  return vitestPlaybookGuards.get(synthesizer);
}

export function scrubSecretsAndPii(raw: string): {
  readonly scrubbed: string;
  readonly detectedCategories: string[];
} {
  let scrubbed = raw;
  const categories = new Set<string>();
  for (const rule of SECRET_PATTERNS) {
    const cloned = new RegExp(rule.pattern.source, rule.pattern.flags);
    if (cloned.test(scrubbed)) {
      categories.add(rule.category);
      scrubbed = scrubbed.replace(cloned, `[REDACTED_${rule.category.toUpperCase()}]`);
    }
  }
  return {
    scrubbed,
    detectedCategories: Array.from(categories).sort(),
  };
}

function toUrlPattern(rawUrl: string): string {
  try {
    const parsed = new URL(rawUrl);
    const sanitizedPath = parsed.pathname.replace(/\/[0-9a-f-]{8,}(?=\/|$)/gi, "/:id");
    return `${parsed.origin}${sanitizedPath}`;
  } catch {
    return rawUrl.split("?")[0]?.split("#")[0] ?? rawUrl;
  }
}

function normalizeParamName(seed: string, existingNames: Set<string>): string {
  const base = seed
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  const safeBase = /^[a-z]/.test(base)
    ? base.slice(0, 40)
    : `param_${base.slice(0, 34) || "input"}`;
  if (!existingNames.has(safeBase)) {
    existingNames.add(safeBase);
    return safeBase;
  }
  let idx = 2;
  while (existingNames.has(`${safeBase}_${idx}`)) {
    idx += 1;
  }
  const unique = `${safeBase}_${idx}`;
  existingNames.add(unique);
  return unique;
}

function inferParameterKind(value: string): PlaybookParameter["kind"] {
  if (/^\d{4}-\d{2}-\d{2}$/.test(value.trim())) return "date";
  if (/^-?\d+(\.\d+)?$/.test(value.trim())) return "number";
  if (/^https?:\/\//i.test(value.trim())) return "url";
  return "string";
}

function sameStructuralTarget(a: PlaybookStructuralTarget, b: PlaybookStructuralTarget): boolean {
  return (
    a.surface === b.surface &&
    a.role === b.role &&
    a.ariaName === b.ariaName &&
    a.testId === b.testId &&
    a.urlPattern === b.urlPattern
  );
}

export interface PlaybookDryRunStepExecutor {
  executeStep: (
    step: PlaybookStep,
    params: Readonly<Record<string, string>>,
  ) =>
    | Promise<{ readonly matchedPostcondition: boolean; readonly observed: string }>
    | {
        readonly matchedPostcondition: boolean;
        readonly observed: string;
      };
}

export interface PlaybookSynthesisResult {
  readonly record: PlaybookRecord;
  readonly scrubbedCategories: string[];
  readonly coalescedEventCount: number;
}

export interface PlaybookDryRunOutcome {
  readonly record: PlaybookRecord;
  readonly passed: boolean;
  readonly failedStepIndex: number | null;
  readonly observed: string | null;
}

export class PlaybookSynthesizer {
  readonly [PLAYBOOK_TEST_GUARD_SYMBOL] = true;
  private readonly store: PlaybookStore;

  constructor(store: PlaybookStore) {
    this.store = store;
  }

  synthesizeAndSaveDraft(input: {
    readonly playbookId: string;
    readonly botId: string;
    readonly name: string;
    readonly rawEvents: ReadonlyArray<RawTeachEvent>;
    readonly nowMs: number;
  }): PlaybookSynthesisResult {
    if (input.rawEvents.length === 0) {
      throw new Error("E_PLAYBOOK_EMPTY_EVENTS");
    }
    const guards = getPlaybookGuardOverrides(this);
    const parsedEvents = input.rawEvents.map((ev) => RawTeachEventSchema.parse(ev));
    const scrubbedCategories = new Set<string>();
    const parameters: PlaybookParameter[] = [];
    const paramNames = new Set<string>();

    interface CoalescedEntry {
      action: RawTeachEvent["action"];
      target: PlaybookStructuralTarget;
      rawValue: string | undefined;
      fieldName: string | undefined;
      sensitiveField: boolean;
      expectedPostcondition: string;
      coalescedCount: number;
    }

    const coalesced: CoalescedEntry[] = [];

    for (const ev of parsedEvents) {
      const target: PlaybookStructuralTarget = {
        surface: ev.surface,
        role: ev.role,
        ...(ev.ariaName ? { ariaName: ev.ariaName } : {}),
        ...(ev.testId ? { testId: ev.testId } : {}),
        urlPattern: toUrlPattern(ev.url),
      };
      const isSensitive =
        ev.sensitiveField === true ||
        (ev.fieldName !== undefined && SENSITIVE_FIELD_NAME_RE.test(ev.fieldName)) ||
        (ev.ariaName !== undefined && SENSITIVE_FIELD_NAME_RE.test(ev.ariaName));
      const postcondition =
        ev.expectedPostcondition ?? `${ev.action}:${ev.role}@${target.urlPattern}`;
      const prev = coalesced[coalesced.length - 1];

      if (
        prev &&
        (ev.action === "type" || ev.action === "scroll") &&
        prev.action === ev.action &&
        sameStructuralTarget(prev.target, target)
      ) {
        prev.rawValue = ev.action === "type" ? (ev.value ?? prev.rawValue) : prev.rawValue;
        prev.sensitiveField = prev.sensitiveField || isSensitive;
        prev.expectedPostcondition = postcondition;
        prev.coalescedCount += 1;
        continue;
      }

      coalesced.push({
        action: ev.action,
        target,
        rawValue: ev.value,
        fieldName: ev.fieldName,
        sensitiveField: isSensitive,
        expectedPostcondition: postcondition,
        coalescedCount: 1,
      });
    }

    if (coalesced.length > P45_WORKFLOW_LIMITS.maxPlaybookSteps) {
      throw new Error("E_PLAYBOOK_MAX_STEPS_EXCEEDED");
    }

    const steps: PlaybookStep[] = [];
    for (let i = 0; i < coalesced.length; i += 1) {
      const entry = coalesced[i];
      if (!entry) {
        continue;
      }
      let valueTemplate: string | undefined;
      let parameterName: string | undefined;

      if (entry.rawValue !== undefined) {
        if (entry.sensitiveField && !guards?.disableSecretScrub) {
          scrubbedCategories.add("sensitive_field");
          valueTemplate = "[REDACTED_CREDENTIAL_USE_VAULT_FILL]";
        } else if (guards?.disableSecretScrub) {
          valueTemplate = entry.rawValue;
        } else {
          const scrubbedRes = scrubSecretsAndPii(entry.rawValue);
          for (const cat of scrubbedRes.detectedCategories) {
            scrubbedCategories.add(cat);
          }
          if (entry.action === "type" || entry.action === "select") {
            const seed = entry.fieldName ?? entry.target.ariaName ?? entry.target.testId ?? "input";
            parameterName = normalizeParamName(seed, paramNames);
            if (parameters.length < P45_WORKFLOW_LIMITS.maxPlaybookParameters) {
              parameters.push({
                name: parameterName,
                kind: inferParameterKind(entry.rawValue),
                required: true,
                description: `Input for ${entry.target.ariaName ?? entry.target.role}`,
                redactedExample:
                  scrubbedRes.detectedCategories.length > 0
                    ? scrubbedRes.scrubbed.slice(0, 128)
                    : scrubbedRes.scrubbed.slice(0, 32),
              });
            }
            valueTemplate = `{{${parameterName}}}`;
          } else {
            valueTemplate = scrubbedRes.scrubbed;
          }
        }
      }

      const safePost = guards?.disableSecretScrub
        ? entry.expectedPostcondition
        : scrubSecretsAndPii(entry.expectedPostcondition).scrubbed;

      steps.push({
        stepIndex: i,
        action: entry.action,
        target: entry.target,
        ...(valueTemplate !== undefined ? { valueTemplate } : {}),
        ...(parameterName !== undefined ? { parameterName } : {}),
        expectedPostcondition: safePost,
        coalescedCount: entry.coalescedCount,
      });
    }

    const record = this.store.saveDraft({
      playbookId: input.playbookId,
      botId: input.botId,
      name: input.name,
      parameters,
      steps,
      nowMs: input.nowMs,
    });

    return {
      record,
      scrubbedCategories: Array.from(scrubbedCategories).sort(),
      coalescedEventCount: parsedEvents.length - steps.length,
    };
  }

  async runDryRun(input: {
    readonly playbookId: string;
    readonly params: Readonly<Record<string, string>>;
    readonly executor: PlaybookDryRunStepExecutor;
    readonly nowMs: number;
  }): Promise<PlaybookDryRunOutcome> {
    const playbook = this.store.getPlaybook(input.playbookId);
    if (!playbook) {
      throw new Error("E_PLAYBOOK_NOT_FOUND");
    }
    for (const param of playbook.parameters) {
      if (param.required && !Object.hasOwn(input.params, param.name)) {
        throw new Error(`E_PLAYBOOK_MISSING_PARAM:${param.name}`);
      }
    }

    for (const step of playbook.steps) {
      const stepRes = await input.executor.executeStep(step, input.params);
      if (!stepRes.matchedPostcondition) {
        const updated = this.store.recordDryRunOutcome({
          playbookId: playbook.playbookId,
          revision: playbook.revision,
          passed: false,
          needsReteach: true,
          nowMs: input.nowMs,
        });
        return {
          record: updated,
          passed: false,
          failedStepIndex: step.stepIndex,
          observed: stepRes.observed,
        };
      }
    }

    const passedRecord = this.store.recordDryRunOutcome({
      playbookId: playbook.playbookId,
      revision: playbook.revision,
      passed: true,
      needsReteach: false,
      nowMs: input.nowMs,
    });
    return {
      record: passedRecord,
      passed: true,
      failedStepIndex: null,
      observed: "all_postconditions_matched",
    };
  }
}
