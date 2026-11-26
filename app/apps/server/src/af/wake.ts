import type { QueueSender, SendMessageResponse, Session, UserInput } from "@codeden/contracts";
import type { WakeProvenance, WakeProvenanceRecorder, WakeRoleEvent } from "./wake-provenance";

export {
  type AfSnapshotCardTransition,
  DEFAULT_PM_TURN_CAP,
  isTurnCapBypassed,
  type PmStartPermission,
  type TurnProvenanceHandle,
  type WakeProvenance,
  WakeProvenanceRecorder,
  type WakeRoleEvent,
  type WakeTurnContext,
} from "./wake-provenance";

export function formatWorkerReport(text: string): string {
  return `에이전트 보고(미검증): ${text}`;
}

const STEER_FALLBACK_CODES = new Set([
  "no_turn",
  "unsupported",
  "compacting",
  "turn_not_steerable",
]);

function isSteerDeclinedError(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const code = (error as { code?: unknown }).code;
  return typeof code === "string" && STEER_FALLBACK_CODES.has(code);
}

export interface SendRoleInputResult extends SendMessageResponse {
  readonly queuedMessageId?: string;
  readonly deduplicated?: boolean;
}

export interface WakeRoleResult {
  readonly sessionId: string;
  readonly status: SendMessageResponse["status"] | "steered" | "deduped" | "not_running";
  readonly provenance: WakeProvenance;
  readonly userTurnId: string | null;
  readonly turnNo: number;
}

export interface WakeRoleDeps {
  readonly ensureRole: (role: "orchestrator" | "pm", projectId: string | null) => Promise<Session>;
  readonly findLiveRole?: (
    role: "orchestrator" | "pm",
    projectId: string | null,
  ) => Session | undefined;
  readonly sendRoleInput: (
    sessionId: string,
    req: { input: UserInput; whenBusy: "queue" | "steer" | "reject" },
    from: QueueSender,
  ) => Promise<SendRoleInputResult>;
  readonly steerRoleInput?: (sessionId: string, input: UserInput) => Promise<void>;
  readonly recorder: WakeProvenanceRecorder;
}

export async function wakeRole(
  deps: WakeRoleDeps,
  role: "orchestrator" | "pm",
  projectId: string | null,
  event: WakeRoleEvent,
): Promise<WakeRoleResult> {
  const noSpawn = event.kind === "relay" && event.noSpawn === true;
  let existingLive: Session | undefined;
  if (noSpawn) {
    existingLive = deps.findLiveRole?.(role, projectId);
    if (!existingLive) {
      return {
        sessionId: "",
        status: "not_running",
        provenance: event.provenance,
        userTurnId: null,
        turnNo: 0,
      };
    }
  }

  const ctx = deps.recorder.resolveEventContext(event);
  if (event.kind === "card_transition") {
    const accepted = deps.recorder.markTransition(projectId, event.origin, event.cardState);
    if (!accepted) {
      const existing = await deps.ensureRole(role, projectId);
      return {
        sessionId: existing.id,
        status: "deduped",
        provenance: ctx.provenance,
        userTurnId: ctx.userTurnId,
        turnNo: ctx.turnNo,
      };
    }
  }

  const session = existingLive ?? (await deps.ensureRole(role, projectId));
  const whenBusy = event.whenBusy ?? "queue";
  const rawInput: UserInput =
    event.kind === "card_transition"
      ? { text: event.text, attachments: [], from: "codeden" }
      : event.input;
  const input: UserInput =
    event.kind === "relay"
      ? {
          ...rawInput,
          ...(ctx.provenance === "user" ? { relayedForUser: true } : {}),
          ...(ctx.userTurnId ? { user_turn_id: ctx.userTurnId } : {}),
          turn_no: ctx.turnNo,
        }
      : { ...rawInput };
  const from: QueueSender =
    event.kind === "user_message"
      ? (event.from ?? "user")
      : event.kind === "relay"
        ? event.from
        : event.kind === "notice_wake"
          ? (event.from ?? "codeden")
          : "codeden";

  if (whenBusy === "steer" && deps.steerRoleInput) {
    let steered = false;
    try {
      await deps.steerRoleInput(session.id, input);
      steered = true;
    } catch (error) {
      if (!isSteerDeclinedError(error)) throw error;
    }
    if (steered) {
      deps.recorder.recordTurn(session.id, ctx);
      return {
        sessionId: session.id,
        status: "steered",
        provenance: ctx.provenance,
        userTurnId: ctx.userTurnId,
        turnNo: ctx.turnNo,
      };
    }
  }

  deps.recorder.stageDirectSend(input, ctx);
  let res: SendRoleInputResult;
  try {
    res = await deps.sendRoleInput(
      session.id,
      { input, whenBusy: whenBusy === "reject" ? "reject" : "queue" },
      from,
    );
  } finally {
    deps.recorder.clearDirectSend(input);
  }
  if (res.status === "queued") {
    if (!res.deduplicated) {
      deps.recorder.enqueueTurn(session.id, ctx, res.queuedMessageId);
    }
  } else if (!deps.recorder.wasDirectSendConsumed(input)) {
    deps.recorder.recordTurn(session.id, ctx);
  }
  return {
    sessionId: session.id,
    status: res.status,
    provenance: ctx.provenance,
    userTurnId: ctx.userTurnId,
    turnNo: ctx.turnNo,
  };
}

export function createWakeRoleHandler(opts: {
  readonly ensureRole: WakeRoleDeps["ensureRole"];
  readonly findLiveRole?: WakeRoleDeps["findLiveRole"];
  readonly sessions: {
    sendRoleInput: WakeRoleDeps["sendRoleInput"];
    steerRoleInput: NonNullable<WakeRoleDeps["steerRoleInput"]>;
  };
  readonly recorder: WakeProvenanceRecorder;
}): (
  role: "orchestrator" | "pm",
  projectId: string | null,
  event: WakeRoleEvent,
) => Promise<WakeRoleResult> {
  const deps: WakeRoleDeps = {
    ensureRole: opts.ensureRole,
    findLiveRole: opts.findLiveRole,
    sendRoleInput: (sessionId, req, sender) => opts.sessions.sendRoleInput(sessionId, req, sender),
    steerRoleInput: (sessionId, input) => opts.sessions.steerRoleInput(sessionId, input),
    recorder: opts.recorder,
  };
  return (role, projectId, event) => wakeRole(deps, role, projectId, event);
}
