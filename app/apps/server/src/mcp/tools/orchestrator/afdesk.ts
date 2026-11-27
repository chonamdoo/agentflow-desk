import { messageFrom, type Project, type Role } from "@codeden/contracts";
import { z } from "zod";
import { resolveAfProjectId } from "../../../af/pm-af";
import { parseBoardSnapshot } from "../../../af/projection-db";
import type { AfBoardAllSnapshot, AfBoardProjectEntry } from "../../../af/projection-types";
import { invokeAf } from "../../../af/routes-table";
import { isAfdeskOrchestratorEnabled } from "../../../afdesk-flags";
import type { AppServices } from "../../../services/container";
import { afProjectView } from "../../../services/projects/af-projects";
import {
  defineTool,
  type ServerToolContext,
  type ToolAvailabilityContext,
  ToolError,
} from "../../define";
import { projectFor } from "../shared/helpers";

const DEFAULT_STATUS_MAX_BYTES = 4096;

export function availableUnlessAfdeskOrchestrator(
  services: AppServices,
  _caller?: ToolAvailabilityContext,
  role?: Role,
): boolean {
  return role !== "orchestrator" || !isAfdeskOrchestratorEnabled(services.roleFlags);
}

function truncateUtf8(text: string, maxBytes: number): string {
  if (maxBytes <= 0) return "";
  if (Buffer.byteLength(text, "utf8") <= maxBytes) return text;
  let end = text.length;
  while (end > 0 && Buffer.byteLength(text.slice(0, end), "utf8") > maxBytes) {
    end -= 1;
  }
  return text.slice(0, end);
}

function fitBudgetLines(lines: string[], maxBytes: number): string {
  const output: string[] = [];
  let usedBytes = 0;
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i] as string;
    const prefix = output.length === 0 ? "" : "\n";
    const remaining = lines.length - i;
    const marker = remaining > 0 ? `${prefix}... (+${remaining} more)` : "";
    const markerBytes = Buffer.byteLength(marker, "utf8");
    const candidate = `${prefix}${line}`;
    const candidateBytes = Buffer.byteLength(candidate, "utf8");
    const reserve =
      i < lines.length - 1 ? Buffer.byteLength(`\n... (+${remaining - 1} more)`, "utf8") : 0;
    if (usedBytes + candidateBytes + reserve <= maxBytes) {
      output.push(candidate);
      usedBytes += candidateBytes;
      continue;
    }
    if (markerBytes <= maxBytes - usedBytes) {
      output.push(marker);
    } else if (output.length === 0) {
      return truncateUtf8(line, maxBytes);
    }
    return output.join("");
  }
  return output.join("");
}

function formatProjectSummary(entry: AfBoardProjectEntry): string {
  const counts = new Map<string, number>();
  const runById = new Map(entry.board.runs.map((run) => [run.run, run]));
  const waitingTitles: string[] = [];
  for (const card of entry.board.cards) {
    counts.set(card.card_state, (counts.get(card.card_state) ?? 0) + 1);
    const linkedRun = card.run ? runById.get(card.run) : undefined;
    const waitingHuman =
      card.card_state === "NEEDS_YOU" ||
      linkedRun?.waiting?.kind === "human" ||
      (linkedRun?.actions?.length ?? 0) > 0;
    if (waitingHuman) {
      const label = (card.title?.trim() || card.key).slice(0, 48);
      waitingTitles.push(label);
    }
  }
  const stateParts = [...counts.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([state, count]) => `${state}=${count}`);
  const hold = entry.board.control?.hold;
  const holdTag = hold ? ` [hold:${hold.mode}]` : "";
  const countsText = stateParts.length > 0 ? stateParts.join(" ") : "cards=0";
  const humanText =
    waitingTitles.length > 0
      ? ` | waiting_human=${waitingTitles.length} (${waitingTitles.slice(0, 3).join("; ")}${waitingTitles.length > 3 ? "; ..." : ""})`
      : "";
  return `- ${entry.id}${holdTag}: total=${entry.board.cards.length} (${countsText})${humanText}`;
}

export function summarizeAllBoards(
  snapshot: AfBoardAllSnapshot,
  maxBytes = DEFAULT_STATUS_MAX_BYTES,
): string {
  const lines: string[] = [];
  const globalHold = snapshot.global?.hold;
  if (globalHold) {
    lines.push(`global_hold=${globalHold.mode} gen=${globalHold.gen}`);
  }
  if (snapshot.projects.length === 0) {
    lines.push("projects=0");
    return fitBudgetLines(lines, maxBytes);
  }
  lines.push(`projects=${snapshot.projects.length}`);
  for (const project of snapshot.projects) {
    lines.push(formatProjectSummary(project));
  }
  return fitBudgetLines(lines, maxBytes);
}

function resolveTargetProject(services: AppServices, projectId: string): Project {
  try {
    return projectFor(services, projectId);
  } catch (error) {
    if (error instanceof ToolError && error.message.endsWith(" is archived")) {
      throw error;
    }
    if (services.projectionDb.isInitialized()) {
      const afEntry = services.projectionDb.getProjects().find((entry) => entry.id === projectId);
      if (afEntry) {
        const mappedId = resolveAfProjectId(
          services.projectionDb,
          afEntry.id,
          afEntry.path,
          services.projects.list(),
        );
        if (mappedId) {
          return projectFor(services, mappedId);
        }
        const projected = afProjectView(
          services.projects.list({ includeArchived: true }),
          services.projectionDb,
          services.db,
          services.store,
        ).get(afEntry.id);
        if (projected) return projected;
      }
    }
    throw error;
  }
}

export const getAllStatus = defineTool({
  name: "get_all_status",
  description:
    "Read card counts and human-waiting items across every registered project via af status --all --board.",
  roles: ["orchestrator"],
  scope: "global",
  alwaysLoad: true,
  isAvailable: (services, _caller, role) =>
    role === "orchestrator" && isAfdeskOrchestratorEnabled(services.roleFlags),
  input: z.object({}),
  handler: async (_input, { services }) => {
    const result = await invokeAf(services.afInvoker, {
      argv: ["status", "--all", "--board"],
      cwd: services.userHome,
      kind: "read",
      human: false,
    });
    if (result.timedOut || result.code !== 0) {
      throw new ToolError(result.stderr.trim() || "af status --all --board failed");
    }
    const snapshot = parseBoardSnapshot(result.stdout);
    return summarizeAllBoards(snapshot, DEFAULT_STATUS_MAX_BYTES);
  },
});

export async function handleAfdeskMessagePm(
  projectId: string,
  text: string,
  ctx: Pick<ServerToolContext<"global">, "services" | "sessionId">,
): Promise<string> {
  const project = resolveTargetProject(ctx.services, projectId);
  const senderTurn = ctx.sessionId
    ? ctx.services.orchestration.wakeRecorder.getTurn(ctx.sessionId)
    : undefined;
  const provenance = senderTurn?.provenance ?? "ledger";
  const result = await ctx.services.orchestration.wakeRole("pm", project.id, {
    kind: "relay",
    provenance,
    input: messageFrom("orchestrator", text),
    whenBusy: "queue",
    from: "orchestrator",
    fromSessionId: ctx.sessionId,
    userTurnId: senderTurn?.userTurnId ?? null,
    turnNo: senderTurn ? senderTurn.turnNo + 1 : 0,
    noSpawn: true,
  });
  if (result.status === "not_running") {
    return "그 프로젝트의 PM이 없다";
  }
  return `Message ${result.status} to the PM of ${project.name} (session ${result.sessionId}).`;
}
