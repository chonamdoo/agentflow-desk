import type { FactoryWorkerRefusal } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { AlertTriangle } from "lucide-react";

const WORKER_REFUSAL_TITLE = "새 작업을 시작하지 않아요";

export function WorkerRefusalNotice({
  refusal,
  projectId,
  testId,
}: {
  refusal: FactoryWorkerRefusal;
  projectId: string;
  testId: string;
}) {
  return (
    <div
      role="status"
      data-testid={testId}
      data-code={refusal.code}
      className="flex items-start gap-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2 text-2xs text-[var(--fg2)]"
    >
      <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--needs)]" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="font-medium text-[var(--fg)]">{WORKER_REFUSAL_TITLE}</p>
        <p className="break-words">{refusal.message}</p>
        <Link
          to="/projects/$projectId"
          params={{ projectId }}
          search={{ tab: "settings" }}
          className="inline-block text-[var(--fg)] underline underline-offset-2"
        >
          프로젝트 설정 열기
        </Link>
      </div>
    </div>
  );
}
