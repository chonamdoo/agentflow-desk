import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowUpCircle } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { snapshotKey } from "@/lib/queries";

export function AfKitInstallButton({ projectId, testId }: { projectId: string; testId: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const install = useMutation({
    mutationFn: () => client.afOp("install", { project: projectId }),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      toast.success("프로젝트 엔진 업데이트가 완료되었습니다.");
    },
    onError: (error) => toast.error("프로젝트 엔진 업데이트 실패", { description: error.message }),
  });

  return (
    <Button
      size="sm"
      variant="ghost"
      disabled={install.isPending}
      onPointerDown={(event) => event.stopPropagation()}
      onClick={() => install.mutate()}
      data-testid={testId}
      className="h-6 shrink-0 px-1.5 text-2xs whitespace-nowrap"
    >
      <ArrowUpCircle className="size-3 shrink-0" />
      업데이트
    </Button>
  );
}
