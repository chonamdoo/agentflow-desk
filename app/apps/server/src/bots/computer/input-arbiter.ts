export type InputOwner = "bot" | "human" | "system" | "none";

export type BotOperation = "input" | "eval_script" | "screenshot" | "dom_read" | "network_log";

export type ObservationChannel = "frame" | "dom" | "key_event" | "network_body";

export interface BoundingBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface MaskedFieldRule {
  fieldId?: string;
  selector?: string;
  name?: string;
  type?: string;
  autocomplete?: string;
  boundingBox?: BoundingBox;
}

export interface HumanControlAuditEvent {
  kind: "human_control";
  startedAt: number;
  endedAt: number;
  site: string;
}

export interface ArbiterSnapshotField {
  id?: string;
  name?: string;
  type?: string;
  autocomplete?: string;
  value?: string;
  humanEdited?: boolean;
  boundingBox?: BoundingBox;
}

export interface InputArbiterOptions {
  initialOwner?: InputOwner;
  clock?: () => number;
  bypassGuardForTest?: boolean;
}

const SENSITIVE_AUTOCOMPLETE = new Set(["one-time-code", "current-password", "new-password"]);

export const FORBIDDEN_BOT_CONTROL_TOOLS = [
  "computer.control.take",
  "computer.control.release",
  "botComputer.control.take",
  "botComputer.control.handback",
  "take_control",
  "release_control",
] as const;

export class ControlNotHeldError extends Error {
  readonly code = "E_CONTROL_NOT_HELD" as const;
  readonly currentOwner: InputOwner;
  readonly operation: BotOperation;

  constructor(currentOwner: InputOwner, operation: BotOperation) {
    super(`Bot operation "${operation}" blocked while input_owner is "${currentOwner}"`);
    this.name = "ControlNotHeldError";
    this.currentOwner = currentOwner;
    this.operation = operation;
  }
}

export function isSensitiveInputField(
  field: Pick<ArbiterSnapshotField, "type" | "autocomplete">,
): boolean {
  const inputType = field.type?.trim().toLowerCase();
  if (inputType === "password") {
    return true;
  }
  const ac = field.autocomplete?.trim().toLowerCase();
  if (!ac) {
    return false;
  }
  return ac.split(/\s+/).some((token) => SENSITIVE_AUTOCOMPLETE.has(token));
}

export function assertBotToolsExcludeControlTransfer(toolNames: readonly string[]): void {
  const forbidden = new Set<string>(FORBIDDEN_BOT_CONTROL_TOOLS.map((t) => t.toLowerCase()));
  for (const raw of toolNames) {
    const normalized = raw.trim().toLowerCase();
    if (forbidden.has(normalized)) {
      throw new Error(`Bot tool surface must not expose human-only control tool "${raw}"`);
    }
  }
}

function sanitizeSiteLabel(site: string | undefined): string {
  const raw = site?.trim();
  if (!raw) {
    return "unknown";
  }
  try {
    const parsed = raw.includes("://") ? new URL(raw) : new URL(`https://${raw}`);
    return parsed.hostname.toLowerCase() || "unknown";
  } catch {
    return raw.replace(/[^a-zA-Z0-9.-]/g, "").slice(0, 128) || "unknown";
  }
}

export class InputArbiter {
  private owner: InputOwner;
  private readonly clock: () => number;
  private readonly bypassGuardForTest: boolean;
  private activeHumanSession: { startedAt: number; site: string } | null = null;
  private readonly auditLog: HumanControlAuditEvent[] = [];
  private readonly maskedFields: MaskedFieldRule[] = [];
  private readonly humanEditedFieldKeys = new Set<string>();
  private lastHumanInputAt: number | null = null;

  constructor(options: InputArbiterOptions = {}) {
    this.owner = options.initialOwner ?? "bot";
    this.clock = options.clock ?? (() => Date.now());
    this.bypassGuardForTest = options.bypassGuardForTest === true;
  }

  getOwner(): InputOwner {
    return this.owner;
  }

  setOwner(next: InputOwner, context?: { site?: string }): void {
    const prev = this.owner;
    if (prev === next) {
      return;
    }
    const now = this.clock();
    if (prev === "human" && this.activeHumanSession) {
      this.auditLog.push({
        kind: "human_control",
        startedAt: this.activeHumanSession.startedAt,
        endedAt: now,
        site: this.activeHumanSession.site,
      });
      this.activeHumanSession = null;
    }
    this.owner = next;
    if (next === "human") {
      this.activeHumanSession = {
        startedAt: now,
        site: sanitizeSiteLabel(context?.site),
      };
    }
  }

  assertBotControl(operation: BotOperation): void {
    if (this.bypassGuardForTest) {
      return;
    }
    if (this.owner !== "bot") {
      throw new ControlNotHeldError(this.owner, operation);
    }
  }

  canDeliverObservationToBot(_channel: ObservationChannel): boolean {
    if (this.bypassGuardForTest) {
      return true;
    }
    return this.owner === "bot";
  }

  recordHumanInput(fieldKey?: string): void {
    if (this.owner !== "human") {
      throw new Error(`Human input rejected while input_owner is "${this.owner}"`);
    }
    this.lastHumanInputAt = this.clock();
    const trimmed = fieldKey?.trim();
    if (trimmed) {
      this.humanEditedFieldKeys.add(trimmed);
    }
  }

  getLastHumanInputAt(): number | null {
    return this.lastHumanInputAt;
  }

  registerMaskedField(rule: MaskedFieldRule): void {
    this.maskedFields.push({ ...rule });
  }

  getMaskedFields(): readonly MaskedFieldRule[] {
    return this.maskedFields;
  }

  getAuditLog(): readonly HumanControlAuditEvent[] {
    return this.auditLog;
  }

  private matchesMaskedRule(field: ArbiterSnapshotField): boolean {
    for (const rule of this.maskedFields) {
      if (rule.fieldId && field.id === rule.fieldId) {
        return true;
      }
      if (rule.name && field.name === rule.name) {
        return true;
      }
      if (rule.type && field.type?.toLowerCase() === rule.type.toLowerCase()) {
        return true;
      }
      if (
        rule.autocomplete &&
        field.autocomplete?.toLowerCase() === rule.autocomplete.toLowerCase()
      ) {
        return true;
      }
    }
    return false;
  }

  maskSnapshotFields(fields: readonly ArbiterSnapshotField[]): ArbiterSnapshotField[] {
    return fields.map((field) => {
      const keyHit =
        (field.id !== undefined && this.humanEditedFieldKeys.has(field.id)) ||
        (field.name !== undefined && this.humanEditedFieldKeys.has(field.name));
      const shouldMask =
        field.humanEdited === true ||
        keyHit ||
        isSensitiveInputField(field) ||
        this.matchesMaskedRule(field);
      if (!shouldMask) {
        return { ...field };
      }
      return {
        ...field,
        value: "[REDACTED]",
      };
    });
  }
}
