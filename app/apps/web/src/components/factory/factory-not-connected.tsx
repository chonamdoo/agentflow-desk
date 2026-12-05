import { Factory } from "lucide-react";
import { EmptyState } from "@/components/common/bits";
import { cn } from "@/lib/utils";

export const FACTORY_NOT_CONNECTED_TITLE = "이 서버에서는 공장이 아직 연결되지 않았어요";

export function FactoryNotConnectedNotice({ className }: { className?: string }) {
  return (
    <div
      className={cn("rounded-xl border border-line bg-s1", className)}
      data-testid="factory-not-connected"
      role="status"
    >
      <EmptyState icon={<Factory />} title={FACTORY_NOT_CONNECTED_TITLE} />
    </div>
  );
}
