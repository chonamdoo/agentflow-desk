import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  AF_COMPOSITION_MAX_BYTES,
  type AfCheckCompositionResponse,
  type AfCompositionDetailResponse,
  type AfCompositionExpandedEdge,
  type AfCompositionExpandedNode,
  type AfCompositionFinding,
  type AfCompositionItem,
  type AfCompositionListResponse,
  AfCustomCompositionId,
  type AfDeleteCompositionResponse,
  type AfSaveCompositionResponse,
  isBuiltinAfCompositionId,
  utf8ByteLength,
} from "@codeden/contracts";
import { formatDispositionLabel, parseAfWorkflowYaml } from "@/components/af/af-workflow-codec";
import type { AfCompositionsApi } from "../feature-apis";
import { ApiRequestError } from "../http";
import type { MockWorld } from "./world";

interface StoredCustomComposition {
  yaml: string;
  sha256: string;
}

function deterministicHex64(input: string): string {
  const seeds = [
    0x811c9dc5, 0x9e3779b1, 0x85ebca6b, 0xc2b2ae35, 0x27d4eb2f, 0x165667b1, 0x45d9f3b, 0x119de1f3,
  ];
  const out = new Array<number>(8);
  for (let lane = 0; lane < 8; lane += 1) {
    let h = (seeds[lane] ?? 0x811c9dc5) >>> 0;
    for (let i = 0; i < input.length; i += 1) {
      h ^= input.charCodeAt(i) + (lane + 1) * 31;
      h = Math.imul(h, 0x01000193) >>> 0;
    }
    out[lane] = h >>> 0;
  }
  return out.map((n) => n.toString(16).padStart(8, "0")).join("");
}

function validateDraftInMock(yaml: string): AfCheckCompositionResponse {
  const digest = deterministicHex64(yaml);
  const parsed = parseAfWorkflowYaml(yaml);
  if (!parsed.ok) {
    return {
      ok: false,
      digest,
      errors: [{ code: "V01", message: parsed.error }],
    };
  }
  const { doc } = parsed;
  const errors: AfCompositionFinding[] = [];
  const stageNames = new Set(doc.stages.map((s) => s.name));
  const stageIndex = new Map(doc.stages.map((s, idx) => [s.name, idx]));

  if (!doc.entry || !stageNames.has(doc.entry)) {
    errors.push({
      code: "V01",
      path: "entry",
      message: `Entry node "${doc.entry}" does not exist`,
    });
  }

  for (const stage of doc.stages) {
    if (stage.collector) {
      const rm = stage.roundsMax;
      const validPolicy = typeof rm === "string" && rm.startsWith("policy.");
      const validNum = typeof rm === "number" && Number.isInteger(rm) && rm >= 1 && rm <= 10;
      if (!validPolicy && !validNum) {
        errors.push({
          code: "V14",
          path: `nodes.${stage.name}.rounds_max`,
          message: "collector node requires rounds_max in 1..10 or policy.*",
        });
      }
    }
    for (const [key, target] of Object.entries(stage.routes)) {
      if (target === "@blocked") continue;
      if (!stageNames.has(target)) {
        errors.push({
          code: "V01",
          path: `routes.${stage.name}.${key}`,
          message: `Route target "${target}" does not exist`,
        });
        continue;
      }
      const fromIdx = stageIndex.get(stage.name) ?? 0;
      const toIdx = stageIndex.get(target) ?? 0;
      const targetStage = doc.stages[toIdx];
      if (toIdx <= fromIdx && targetStage && !targetStage.collector) {
        errors.push({
          code: "V07",
          path: `routes.${stage.name}.${key}`,
          message: `Forward edge cycle to non-collector node "${target}"`,
          cycle: [target, stage.name],
        });
      }
    }
  }

  const nodes: AfCompositionExpandedNode[] = doc.stages.map((stage) => ({
    name: stage.name,
    kind: stage.kind,
    phase: stage.phase,
    scope: stage.scope,
    collector: stage.collector,
    roundsMax: stage.roundsMax,
    params: {
      ...stage.extraParams,
      ...(stage.promptRef ? { prompt_ref: stage.promptRef } : {}),
      ...(stage.minApprovals !== null ? { min_approvals: stage.minApprovals } : {}),
      ...(stage.disposition ? { disposition: stage.disposition } : {}),
    },
  }));

  const edges: AfCompositionExpandedEdge[] = [];
  for (const stage of doc.stages) {
    const fromIdx = stageIndex.get(stage.name) ?? 0;
    for (const [key, target] of Object.entries(stage.routes)) {
      const toIdx = stageIndex.get(target);
      const isRework = toIdx !== undefined && toIdx <= fromIdx;
      edges.push({
        from: stage.name,
        key,
        to: target,
        edgeClass: isRework ? "rework" : "forward",
        collector: isRework ? target : null,
        generated: false,
      });
    }
  }

  const doneStage = doc.stages.find((s) => s.kind === "done");
  const disposition = doneStage?.disposition ?? "pr";

  return {
    ok: errors.length === 0,
    digest,
    digestExpanded: deterministicHex64(`expanded:${yaml}`),
    fuelBound: 110,
    entry: doc.entry,
    graphId: doc.id,
    version: doc.version,
    disposition,
    errors,
    nodes,
    edges,
  };
}

function toBuiltinItems(hasActiveRun: boolean): AfCompositionItem[] {
  return AF_BUILTIN_COMPOSITION_SEEDS.map((seed) => ({
    id: seed.id,
    selector: seed.id,
    source: "builtin",
    readOnly: true,
    cloneable: seed.cloneable,
    label: seed.label,
    summary: seed.summary,
    disposition: seed.disposition,
    relPath: null,
    yaml: seed.yaml,
    sha256: deterministicHex64(seed.yaml),
    valid: true,
    errors: [],
    nodes: [...seed.nodes],
    edges: [...seed.edges],
    nodesSummary: seed.nodes.map((node) => ({
      name: node.name,
      kind: node.kind,
      collector: node.collector,
    })),
    hasActiveRun,
  }));
}

function toCustomItem(
  id: string,
  entry: StoredCustomComposition,
  hasActiveRun: boolean,
): AfCompositionItem {
  const relPath = `.agent-flow/compositions/${id}.yaml`;
  const check = validateDraftInMock(entry.yaml);
  const count = check.nodes?.length ?? 0;
  const suffix = formatDispositionLabel(check.disposition);
  return {
    id,
    selector: relPath,
    source: "custom",
    readOnly: false,
    cloneable: check.ok,
    label: id,
    summary:
      count > 0
        ? `${count}단계 사용자 정의 작업 흐름 (${suffix})`
        : "이 저장소에 저장된 사용자 정의 작업 흐름",
    ...(check.disposition ? { disposition: check.disposition } : {}),
    relPath,
    yaml: entry.yaml,
    sha256: entry.sha256,
    valid: check.ok,
    ...(check.digestExpanded ? { digestExpanded: check.digestExpanded } : {}),
    ...(check.fuelBound !== undefined ? { fuelBound: check.fuelBound } : {}),
    errors: check.errors,
    ...(check.nodes ? { nodes: check.nodes } : {}),
    ...(check.edges ? { edges: check.edges } : {}),
    ...(check.nodes
      ? {
          nodesSummary: check.nodes.map((node) => ({
            name: node.name,
            kind: node.kind,
            collector: node.collector,
          })),
        }
      : {}),
    hasActiveRun,
  };
}

export function mockAfCompositionsApi(world: MockWorld): AfCompositionsApi {
  const customStore = new Map<string, Map<string, StoredCustomComposition>>();

  const getProjectMap = (projectId: string) => {
    let map = customStore.get(projectId);
    if (!map) {
      map = new Map();
      customStore.set(projectId, map);
    }
    return map;
  };

  const resolveProjectStatus = (projectId: string) => {
    const afProj = world.snapshot.af?.projects.find((p) => p.id === projectId);
    const activeRunCount =
      afProj?.runs.filter((r) => r.desired !== "done" && r.desired !== "aborted").length ?? 0;
    const capabilities = afProj?.kit?.capabilities ?? ["afdesk/5"];
    return {
      kit: {
        version: afProj?.kit?.version ?? "2.0.0-alpha.2",
        capabilities,
        supportsCustomWorkflows: capabilities.includes("afdesk/5"),
        differsFromMachine: afProj?.kit?.differs_from_machine ?? false,
      },
      hasLiveRuns: activeRunCount > 0,
      activeRunCount,
    };
  };

  return {
    async listAfCompositions(projectId): Promise<AfCompositionListResponse> {
      const status = resolveProjectStatus(projectId);
      const map = getProjectMap(projectId);
      const customs = [...map.entries()]
        .sort(([a], [b]) => a.localeCompare(b))
        .map(([id, entry]) => toCustomItem(id, entry, status.hasLiveRuns));
      return {
        project: projectId,
        kit: status.kit,
        hasLiveRuns: status.hasLiveRuns,
        activeRunCount: status.activeRunCount,
        builtins: toBuiltinItems(status.hasLiveRuns),
        customs,
      };
    },

    async getAfComposition(projectId, id): Promise<AfCompositionDetailResponse> {
      const status = resolveProjectStatus(projectId);
      const builtin = toBuiltinItems(status.hasLiveRuns).find((item) => item.id === id);
      if (builtin) {
        return {
          project: projectId,
          kit: status.kit,
          hasLiveRuns: status.hasLiveRuns,
          activeRunCount: status.activeRunCount,
          item: builtin,
        };
      }
      const entry = getProjectMap(projectId).get(id);
      if (!entry) {
        throw new ApiRequestError(404, "composition_not_found", `Composition not found: ${id}`);
      }
      return {
        project: projectId,
        kit: status.kit,
        hasLiveRuns: status.hasLiveRuns,
        activeRunCount: status.activeRunCount,
        item: toCustomItem(id, entry, status.hasLiveRuns),
      };
    },

    async checkAfComposition(_projectId, yaml): Promise<AfCheckCompositionResponse> {
      if (utf8ByteLength(yaml) > AF_COMPOSITION_MAX_BYTES) {
        throw new ApiRequestError(
          413,
          "composition_too_large",
          "Composition YAML exceeds size limit",
        );
      }
      return validateDraftInMock(yaml);
    },

    async saveAfComposition(projectId, id, body): Promise<AfSaveCompositionResponse> {
      if (isBuiltinAfCompositionId(id)) {
        throw new ApiRequestError(
          403,
          "builtin_composition_readonly",
          `Built-in composition "${id}" is read-only`,
        );
      }
      if (!AfCustomCompositionId.safeParse(id).success) {
        throw new ApiRequestError(
          400,
          "invalid_composition_id",
          `Invalid custom composition ID: ${id}`,
        );
      }
      if (utf8ByteLength(body.yaml) > AF_COMPOSITION_MAX_BYTES) {
        throw new ApiRequestError(
          413,
          "composition_too_large",
          "Composition YAML exceeds size limit",
        );
      }
      const map = getProjectMap(projectId);
      const existing = map.get(id);
      const currentSha256 = existing?.sha256 ?? null;
      if (body.expectedSha256 !== undefined) {
        if (body.expectedSha256 === null && currentSha256 !== null) {
          throw new ApiRequestError(
            409,
            "composition_conflict",
            `Composition "${id}" already exists`,
            {
              currentSha256,
            },
          );
        }
        if (typeof body.expectedSha256 === "string" && currentSha256 !== body.expectedSha256) {
          throw new ApiRequestError(
            409,
            "composition_conflict",
            `Composition "${id}" changed externally`,
            {
              currentSha256,
            },
          );
        }
      }
      const sha256 = deterministicHex64(body.yaml);
      map.set(id, { yaml: body.yaml, sha256 });
      const check = validateDraftInMock(body.yaml);
      const relPath = `.agent-flow/compositions/${id}.yaml`;
      return {
        id,
        selector: relPath,
        relPath,
        sha256,
        check,
      };
    },

    async deleteAfComposition(projectId, id): Promise<AfDeleteCompositionResponse> {
      if (isBuiltinAfCompositionId(id)) {
        throw new ApiRequestError(
          403,
          "builtin_composition_readonly",
          `Built-in composition "${id}" is read-only`,
        );
      }
      const map = getProjectMap(projectId);
      if (!map.has(id)) {
        throw new ApiRequestError(404, "composition_not_found", `Composition not found: ${id}`);
      }
      map.delete(id);
      return {
        deleted: true,
        id,
        relPath: `.agent-flow/compositions/${id}.yaml`,
      };
    },
  };
}
