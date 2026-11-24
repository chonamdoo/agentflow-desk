import {
  type AfHoldState,
  type AfState,
  type AfUnregisteredScope,
  AfUnregisteredScopeSchema,
} from "@codeden/contracts";
import type { DoctorScopeSnapshot } from "./containment";
import type { AfInboxState } from "./inbox";
import { canonicalPath } from "./legacy-guard";
import { listPresetSummaries } from "./presets";
import type { ProjectionDb } from "./projection-db";

function enrichAfCard(
  card: ReturnType<ProjectionDb["dumpSnapshot"]>["cards"][number],
  boardMeta: ReturnType<ProjectionDb["getBoardMeta"]>,
  inboxState?: AfInboxState,
) {
  const req = card.request_id
    ? boardMeta?.requests?.find((r) => (r.request_id ?? r.id) === card.request_id)
    : undefined;
  const abortingSince =
    card.card_state === "ABORTING"
      ? inboxState?.abortingSince.get(`${card.project}:${card.key}`)?.firstSeenAt
      : undefined;
  return {
    ...card,
    cleanup: req?.cleanup ?? undefined,
    refused: req?.refused,
    ...(abortingSince !== undefined ? { aborting_since: abortingSince } : {}),
  };
}

function parseUnregisteredScopes(raw: unknown): AfUnregisteredScope[] {
  if (!Array.isArray(raw)) return [];
  const items: AfUnregisteredScope[] = [];
  for (const entry of raw) {
    const parsed = AfUnregisteredScopeSchema.safeParse(entry);
    if (parsed.success) {
      items.push(parsed.data);
      continue;
    }
    if (entry && typeof entry === "object" && !Array.isArray(entry)) {
      const rec = entry as { run?: unknown; scope?: unknown; populated?: unknown };
      if (typeof rec.run === "string" && rec.run.length > 0) {
        const leaf =
          typeof rec.scope === "string" && rec.scope.length > 0 ? rec.scope : `run-${rec.run}`;
        items.push({
          leaf,
          path: null,
          run: rec.run,
          supervisor_alive: rec.populated === true,
        });
      }
    }
  }
  return items;
}

function mergeUnregisteredScopes(
  fromGlobal: readonly AfUnregisteredScope[],
  fromDoctor?: readonly AfUnregisteredScope[],
): AfUnregisteredScope[] {
  const seen = new Set<string>();
  const merged: AfUnregisteredScope[] = [];
  for (const list of [fromGlobal, fromDoctor ?? []]) {
    for (const item of list) {
      if (seen.has(item.leaf)) continue;
      seen.add(item.leaf);
      merged.push(item);
    }
  }
  return merged;
}

export function buildAfState(
  projectionDb: ProjectionDb | null | undefined,
  machineStateRoot: string | null,
  containment: string | undefined,
  log?: (message: string) => void,
  doctorScope?: DoctorScopeSnapshot,
  inboxState?: AfInboxState,
  homeDir?: string,
): AfState {
  const presets = listPresetSummaries(homeDir);
  if (!projectionDb?.isInitialized()) {
    const doctorUnregistered = doctorScope?.unregistered_scopes ?? [];
    return {
      state_root: null,
      host_state_root: machineStateRoot,
      state_root_mismatch: false,
      state_root_warning: null,
      hold: null,
      ...(presets.length > 0 ? { presets } : {}),
      ...(doctorUnregistered.length > 0 ? { unregistered_scopes: doctorUnregistered } : {}),
      projects: [],
      cards: [],
      runs: [],
    };
  }
  const dump = projectionDb.dumpSnapshot();
  const globalMetaRaw = projectionDb.getMeta("global_json");
  let globalHold: AfHoldState | null = null;
  let globalUnregistered: AfUnregisteredScope[] = [];
  if (globalMetaRaw) {
    try {
      const parsed = JSON.parse(globalMetaRaw);
      globalHold = parsed?.hold ?? null;
      globalUnregistered = parseUnregisteredScopes(
        parsed?.unregistered_scopes ?? parsed?.unregistered ?? parsed?.unregistered_live_scopes,
      );
    } catch (err) {
      log?.(`Failed to parse global_json: ${err instanceof Error ? err.message : String(err)}`);
    }
  }
  const unregisteredScopes = mergeUnregisteredScopes(
    globalUnregistered,
    doctorScope?.unregistered_scopes,
  );
  const stateRootFromMeta = projectionDb.getMeta("state_root") || null;
  const canonMachineRoot = machineStateRoot ? canonicalPath(machineStateRoot) : null;
  const resolvedContainment = containment ?? doctorScope?.containment;
  const doctorRecovery =
    doctorScope?.timer !== undefined ? { timer: doctorScope.timer } : undefined;
  const hasDoctorScopeFields =
    doctorScope !== undefined &&
    (doctorScope.grade !== undefined ||
      doctorScope.containment !== undefined ||
      doctorScope.root !== undefined);
  const doctorTopScope = hasDoctorScopeFields
    ? {
        ...(doctorScope.grade !== undefined ? { grade: doctorScope.grade } : {}),
        ...(doctorScope.containment !== undefined ? { containment: doctorScope.containment } : {}),
        ...(doctorScope.root !== undefined ? { root: doctorScope.root } : {}),
      }
    : resolvedContainment !== undefined
      ? { containment: resolvedContainment }
      : undefined;

  let anyProjectMismatch = false;
  const projects = dump.projects.map((p) => {
    const boardMeta = projectionDb.getBoardMeta(p.id);
    const hold = boardMeta?.control?.hold ?? null;
    const scope =
      boardMeta?.scope || resolvedContainment !== undefined
        ? {
            grade: boardMeta?.scope?.grade,
            containment: resolvedContainment,
            root: boardMeta?.scope?.root ?? null,
          }
        : null;
    const projectStateRoot = boardMeta?.project?.state_root;
    const projectMismatch = Boolean(
      canonMachineRoot && projectStateRoot && canonicalPath(projectStateRoot) !== canonMachineRoot,
    );
    if (projectMismatch) {
      anyProjectMismatch = true;
    }
    const cards = dump.cards
      .filter((c) => c.project === p.id)
      .map((c) => enrichAfCard(c, boardMeta, inboxState));
    const runs = dump.runs.filter((r) => r.project === p.id).map((r) => r.row);
    const prs = boardMeta?.prs ?? [];
    const capacity = boardMeta?.capacity ?? null;
    return {
      id: p.id,
      path: p.path,
      kit: p.kit,
      cards,
      runs,
      ...(prs.length > 0 ? { prs } : {}),
      ...(capacity !== null ? { capacity } : {}),
      hold,
      scope,
      ...(doctorRecovery ? { recovery: doctorRecovery } : {}),
      state_root: projectStateRoot ?? stateRootFromMeta ?? undefined,
      state_root_mismatch: projectMismatch,
    };
  });

  let mismatchedPath: string | null = null;
  const globalMismatch = Boolean(
    canonMachineRoot && stateRootFromMeta && canonicalPath(stateRootFromMeta) !== canonMachineRoot,
  );
  if (globalMismatch) {
    mismatchedPath = stateRootFromMeta;
  } else if (anyProjectMismatch) {
    const projMismatch = dump.projects.find((p) => {
      const bm = projectionDb.getBoardMeta(p.id);
      const sr = bm?.project?.state_root;
      return canonMachineRoot && sr && canonicalPath(sr) !== canonMachineRoot;
    });
    if (projMismatch) {
      const bm = projectionDb.getBoardMeta(projMismatch.id);
      mismatchedPath = bm?.project?.state_root ?? stateRootFromMeta;
    }
  }
  const stateRootMismatch = globalMismatch || anyProjectMismatch;
  const stateRootWarning = stateRootMismatch
    ? `Host state root (${machineStateRoot}) differs from af state root (${mismatchedPath ?? stateRootFromMeta}). Run \`af doctor\` to resolve.`
    : null;

  const allCards = dump.cards.map((c) =>
    enrichAfCard(c, projectionDb.getBoardMeta(c.project), inboxState),
  );
  const allRuns = dump.runs.map((r) => ({ ...r.row, project: r.project }));

  return {
    state_root: stateRootFromMeta,
    host_state_root: machineStateRoot,
    state_root_mismatch: stateRootMismatch,
    state_root_warning: stateRootWarning,
    hold: globalHold,
    ...(doctorTopScope ? { scope: doctorTopScope } : {}),
    ...(doctorRecovery ? { recovery: doctorRecovery } : {}),
    ...(presets.length > 0 ? { presets } : {}),
    ...(unregisteredScopes.length > 0 ? { unregistered_scopes: unregisteredScopes } : {}),
    projects,
    cards: allCards,
    runs: allRuns,
  };
}
