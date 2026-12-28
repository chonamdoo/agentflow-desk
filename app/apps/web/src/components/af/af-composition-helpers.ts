import { AF_BUILTIN_COMPOSITION_SEEDS, type AfCompositionItem } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { useClient } from "@/lib/api";
import { snapshotKey } from "@/lib/queries";

export interface BuiltinCompositionBuildOptions {
  readonly sha256Fn?: (yaml: string) => string;
  readonly hasActiveRun?: boolean;
}

export function buildBuiltinCompositionItems(
  options: BuiltinCompositionBuildOptions = {},
): AfCompositionItem[] {
  const { sha256Fn, hasActiveRun = false } = options;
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
    ...(seed.cloneYaml ? { cloneYaml: seed.cloneYaml } : {}),
    sha256: sha256Fn ? sha256Fn(seed.yaml) : null,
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

export function useAfKitUpgrade(projectId: string) {
  const client = useClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => client.afOp("install", { project: projectId }),
    onSuccess: async () => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["af-compositions", projectId] }),
        queryClient.invalidateQueries({ queryKey: snapshotKey }),
      ]);
      toast.success("프로젝트 엔진 업데이트가 완료되었습니다.");
    },
    onError: (err) => {
      toast.error("프로젝트 엔진 업데이트 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });
}
