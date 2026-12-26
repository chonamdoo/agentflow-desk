import type {
  FactoryLimits,
  FactoryWorkItem,
  PostMergeState,
  PostMergeWatch,
} from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ExternalLink, GitPullRequest } from "lucide-react";
import { type CSSProperties, useId, useState } from "react";
import { Field } from "@/components/automations/form-bits";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { cn } from "@/lib/utils";

const HUMAN_REASON_KO: Record<string, string> = {
  repo_changed: "프로젝트의 GitHub 저장소가 바뀌어 이 병합은 더 확인하지 않습니다.",
  previous_not_green:
    "되돌리기 PR을 만들지 않았습니다. 바로 전 커밋이 통과였는지 확인되지 않았습니다.",
  later_merge:
    "되돌리기 PR을 만들지 않았습니다. 이 병합 뒤 다른 커밋이 들어왔거나 없다고 확인하지 못했습니다.",
  migration_changed:
    "되돌리기 PR을 만들지 않았습니다. DB 마이그레이션을 바꿨거나 안 바꿨다고 확인하지 못했습니다.",
  protected_path:
    "되돌리기 PR을 만들지 않았습니다. 보호 경로를 바꿨거나 안 바꿨다고 확인하지 못했습니다.",
  is_revert:
    "되돌리기 PR을 만들지 않았습니다. 이 병합이 이미 되돌리기이거나 아니라고 확인하지 못했습니다.",
  multi_commit_rebase:
    "되돌리기 PR을 만들지 않았습니다. 여러 커밋을 옮긴 rebase 병합일 수 있습니다.",
  gh_unavailable:
    "되돌리기 PR을 만들지 못했습니다. GitHub CLI(gh)가 없거나 되돌리기 명령을 지원하지 않습니다.",
  gh_permission: "되돌리기 PR을 만들지 못했습니다. gh 로그인과 저장소 쓰기 권한을 확인하세요.",
  conflict: "되돌리기 PR을 만들지 못했습니다. 되돌리면 충돌이 납니다.",
  create_failed: "되돌리기 PR이 만들어졌는지 확인하지 못했습니다. GitHub에서 직접 확인하세요.",
  revert_closed: "되돌리기 PR이 닫혔습니다. 다시 열면 이어서 확인합니다.",
};

const HUMAN_REASON_EN: Record<string, string> = {
  repo_changed: "The project's GitHub repository changed, so this merge is no longer watched.",
  previous_not_green:
    "No revert PR was opened because the previous commit could not be confirmed green.",
  later_merge: "No revert PR was opened because later commits may have landed after this merge.",
  migration_changed: "No revert PR was opened because database migrations may have changed.",
  protected_path: "No revert PR was opened because protected paths may have changed.",
  is_revert: "No revert PR was opened because this merge may already be a revert.",
  multi_commit_rebase: "No revert PR was opened because this may be a multi-commit rebase merge.",
  gh_unavailable:
    "Could not open a revert PR because GitHub CLI (gh) is unavailable or lacks revert support.",
  gh_permission: "Could not open a revert PR. Check gh sign-in and repository write permission.",
  conflict: "Could not open a revert PR because reverting causes a merge conflict.",
  create_failed: "Could not confirm whether a revert PR was created. Check GitHub directly.",
  revert_closed: "The revert PR was closed. Reopen it to continue watching.",
};

function safeExternalUrl(raw: string): string | null {
  try {
    const parsed = new URL(raw);
    return parsed.protocol === "https:" || parsed.protocol === "http:" ? parsed.toString() : null;
  } catch {
    return null;
  }
}

export function pausedReasonLabel(
  reason: string,
  isKo: boolean,
  prefix: "Paused" | "paused" = "Paused",
): string {
  if (reason === "regression") {
    return isKo
      ? "병합 뒤 실패가 확인돼 공장을 멈췄어요. 원인과 되돌리기 PR을 확인한 뒤 재개하세요."
      : "Paused after a confirmed post-merge failure. Review the cause and any revert PR before resuming.";
  }
  return `${prefix}: ${reason}`;
}

function postMergeResultInfo(result: string, isKo: boolean): { label: string; tone: string } {
  switch (result) {
    case "watching":
      return { label: isKo ? "감시 중" : "Watching", tone: "var(--running)" };
    case "passed":
      return { label: isKo ? "통과" : "Passed", tone: "var(--done)" };
    case "failed":
      return { label: isKo ? "실패" : "Failed", tone: "var(--failed)" };
    default:
      return { label: isKo ? "확인 못 함" : "Unknown", tone: "var(--needs)" };
  }
}

function postMergeSourceLabel(source: string | null, isKo: boolean): string {
  if (source === null) return "";
  switch (source) {
    case "ci":
      return isKo ? "CI" : "CI";
    case "deployment":
      return isKo ? "배포" : "Deployment";
    case "health":
      return isKo ? "서비스 응답" : "Health";
    default:
      return isKo ? "확인 못 함" : "Unknown";
  }
}

function revertCheckLabel(check: string, isKo: boolean): string {
  switch (check) {
    case "exact":
      return isKo ? "이 병합을 그대로 되돌리는 내용입니다" : "Exact revert of this merge";
    case "pending":
      return isKo ? "비교 확인 중" : "Comparison pending";
    case "different":
      return isKo ? "이 병합만 되돌리는 내용과 다릅니다" : "Differs from this merge";
    case "conflict":
      return isKo ? "기본 브랜치와 충돌" : "Conflicts with base branch";
    default:
      return isKo ? "확인 못 함" : "Unknown";
  }
}

function humanReasonLabel(reason: string, isKo: boolean): string {
  const table = isKo ? HUMAN_REASON_KO : HUMAN_REASON_EN;
  const label = Object.hasOwn(table, reason) ? table[reason] : undefined;
  return label ?? (isKo ? "확인 못 함" : "Unknown");
}

function formatWatchTime(raw: string | null, isKo: boolean): string | null {
  if (!raw) return null;
  const parsed = new Date(raw);
  if (Number.isNaN(parsed.getTime())) return null;
  return parsed.toLocaleString(isKo ? "ko-KR" : "en-US", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function normalizePostMergeWatch(watch: PostMergeWatch | undefined): PostMergeWatch {
  return {
    enabled: watch?.enabled ?? false,
    environments: watch?.environments ?? [],
    healthUrl: watch?.healthUrl ?? null,
    migrationPaths: watch?.migrationPaths ?? null,
  };
}

export function postMergeWatchEqual(
  a: PostMergeWatch | undefined,
  b: PostMergeWatch | undefined,
): boolean {
  const left = normalizePostMergeWatch(a);
  const right = normalizePostMergeWatch(b);
  if (left.enabled !== right.enabled) return false;
  if (left.healthUrl !== right.healthUrl) return false;
  if (left.environments.length !== right.environments.length) return false;
  if (left.environments.some((v, i) => v !== right.environments[i])) return false;
  if (left.migrationPaths === null || right.migrationPaths === null) {
    return left.migrationPaths === right.migrationPaths;
  }
  if (left.migrationPaths.length !== right.migrationPaths.length) return false;
  return left.migrationPaths.every((v, i) => v === right.migrationPaths?.[i]);
}

function parseLines(text: string): string[] {
  return [
    ...new Set(
      text
        .split(/[\n,]+/)
        .map((s) => s.trim())
        .filter(Boolean),
    ),
  ];
}

export function PostMergeWatchBadge({ postMerge }: { postMerge: PostMergeState }) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const info = postMergeResultInfo(postMerge.result, isKo);
  return (
    <span
      className="chip shrink-0 py-0.5 text-3xs"
      data-tone=""
      style={{ "--tone": info.tone } as CSSProperties}
      data-testid="factory-post-merge-badge"
    >
      {info.label}
    </span>
  );
}

export function PostMergeWatchCard({
  postMerge,
  itemTitle,
  className,
}: {
  postMerge: PostMergeState;
  itemTitle?: string;
  className?: string;
}) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const info = postMergeResultInfo(postMerge.result, isKo);
  const sourceLabel = postMergeSourceLabel(postMerge.source, isKo);
  const since = formatWatchTime(postMerge.since, isKo);
  const until = formatWatchTime(postMerge.until, isKo);
  const revertUrl = postMerge.revert ? safeExternalUrl(postMerge.revert.url) : null;
  return (
    <section
      className={cn(
        "space-y-2 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3.5 text-2xs",
        className,
      )}
      data-testid="factory-post-merge-card"
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-medium text-fg">
          {isKo ? "병합 뒤 배포 감시" : "Post-merge watch"}
        </span>
        {itemTitle && <span className="min-w-0 truncate text-fg3">{itemTitle}</span>}
        <span
          className="chip ml-auto shrink-0 py-0.5 text-3xs"
          data-tone=""
          style={{ "--tone": info.tone } as CSSProperties}
          data-testid="factory-post-merge-status"
        >
          {info.label}
        </span>
      </div>
      {sourceLabel && (
        <p className="text-fg2 [overflow-wrap:anywhere]">
          {isKo ? `실패 신호: ${sourceLabel}` : `Failed signal: ${sourceLabel}`}
        </p>
      )}
      {(since || until) && (
        <p className="text-3xs text-fg3 [overflow-wrap:anywhere]">
          {since && `${isKo ? "시작" : "Started"} ${since}`}
          {since && until && " · "}
          {until && `${isKo ? "기한" : "Until"} ${until}`}
        </p>
      )}
      {postMerge.deploymentRecord === "none" && (
        <p className="text-fg3 [overflow-wrap:anywhere]">
          {isKo
            ? "지정한 환경의 배포 기록이 없습니다."
            : "No deployment record was found for the configured environments."}
        </p>
      )}
      {postMerge.humanReason && (
        <p className="text-fg2 [overflow-wrap:anywhere]" data-testid="factory-post-merge-reason">
          {humanReasonLabel(postMerge.humanReason, isKo)}
        </p>
      )}
      {postMerge.revert && (
        <div
          className="flex flex-wrap items-center gap-2 rounded-md border border-[var(--line)] bg-[var(--sunk)] px-2.5 py-2"
          data-testid="factory-post-merge-revert"
        >
          {revertUrl ? (
            <button
              type="button"
              className="inline-flex items-center gap-1 font-medium text-fg underline decoration-[var(--line-2)] underline-offset-2 hover:decoration-current"
              data-testid="factory-post-merge-revert-link"
              onClick={() => platform.openExternal(revertUrl)}
            >
              <GitPullRequest className="size-3.5 shrink-0" aria-hidden />
              {isKo
                ? `되돌리기 PR #${postMerge.revert.number}`
                : `Revert PR #${postMerge.revert.number}`}
              <ExternalLink className="size-3 shrink-0 text-fg3" aria-hidden />
            </button>
          ) : (
            <span
              className="inline-flex items-center gap-1 font-medium text-fg"
              data-testid="factory-post-merge-revert-link"
            >
              <GitPullRequest className="size-3.5 shrink-0" aria-hidden />
              {isKo
                ? `되돌리기 PR #${postMerge.revert.number}`
                : `Revert PR #${postMerge.revert.number}`}
            </span>
          )}
          <span
            className="text-3xs text-fg2 [overflow-wrap:anywhere]"
            data-testid="factory-post-merge-revert-check"
          >
            {revertCheckLabel(postMerge.revert.check, isKo)}
          </span>
        </div>
      )}
    </section>
  );
}

export function PostMergeWatchSection({
  projectId,
  items,
}: {
  projectId: string;
  items: FactoryWorkItem[];
}) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  if (items.length === 0) return null;
  return (
    <div className="space-y-2" data-testid="factory-post-merge-section">
      <div className="text-2xs font-medium text-muted-foreground">
        {isKo ? "병합 뒤 배포 감시" : "Post-merge watch"}
      </div>
      <div className="space-y-2">
        {items.map((item) =>
          item.postMerge ? (
            <div key={item.id} className="space-y-1">
              <PostMergeWatchCard postMerge={item.postMerge} itemTitle={item.title} />
              <div className="flex justify-end">
                <Link
                  to="/projects/$projectId/factory/$itemId"
                  params={{ projectId, itemId: item.id }}
                  className="text-3xs text-fg3 underline decoration-[var(--line-2)] underline-offset-2 hover:text-fg"
                >
                  {isKo ? "항목 상세 보기" : "View item"}
                </Link>
              </div>
            </div>
          ) : null,
        )}
      </div>
    </div>
  );
}

export function PostMergeWatchEditor({
  limits,
  onChange,
}: {
  limits: FactoryLimits;
  onChange: (l: FactoryLimits) => void;
}) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const id = useId();
  const watch = normalizePostMergeWatch(limits.postMergeWatch);
  const [envText, setEnvText] = useState(() => watch.environments.join(", "));
  const [migrationText, setMigrationText] = useState(() => (watch.migrationPaths ?? []).join("\n"));
  const noMigrations = Array.isArray(watch.migrationPaths) && watch.migrationPaths.length === 0;

  const updateWatch = (patch: Partial<PostMergeWatch>) => {
    onChange({
      ...limits,
      postMergeWatch: { ...watch, ...patch },
    });
  };

  return (
    <div
      className="space-y-3 border-t border-border pt-4"
      data-testid="factory-post-merge-settings"
    >
      <div className="flex items-start gap-2.5 text-xs">
        <Switch
          checked={watch.enabled}
          aria-label={isKo ? "병합 뒤 배포 감시 켜기" : "Enable post-merge watch"}
          data-testid="factory-post-merge-toggle"
          onCheckedChange={(enabled) => updateWatch({ enabled })}
          className="mt-0.5"
        />
        <span>
          {isKo ? "병합 뒤 배포 감시" : "Watch after merge"}
          <span className="block text-3xs text-muted-foreground">
            {isKo
              ? "실패가 확인되면 공장을 멈추고 조건이 맞을 때 되돌리기 PR 초안을 만듭니다. 병합은 사람이 합니다."
              : "Confirmed failures pause the factory and prepare a draft revert PR when conditions pass. A person merges it."}
          </span>
        </span>
      </div>
      <Field
        label={isKo ? "배포 환경" : "Deploy environments"}
        htmlFor={`${id}-envs`}
        help={isKo ? "쉼표나 줄바꿈으로 구분합니다." : "Separate names with commas or newlines."}
      >
        <Input
          id={`${id}-envs`}
          value={envText}
          placeholder="production, staging"
          onChange={(e) => {
            setEnvText(e.target.value);
            updateWatch({ environments: parseLines(e.target.value) });
          }}
          data-testid="factory-post-merge-environments"
          className="text-[length:var(--t-ui)]"
        />
      </Field>
      <Field
        label={isKo ? "서비스 응답 주소 (선택, https)" : "Health check URL (optional, https)"}
        htmlFor={`${id}-health`}
      >
        <Input
          id={`${id}-health`}
          type="url"
          value={watch.healthUrl ?? ""}
          placeholder="https://example.com/health"
          onChange={(e) => updateWatch({ healthUrl: e.target.value.trim() || null })}
          data-testid="factory-post-merge-health-url"
          className="font-mono text-[length:var(--t-ui)]"
        />
      </Field>
      <Field
        label={isKo ? "마이그레이션 경로 (선택)" : "Migration paths (optional)"}
        htmlFor={`${id}-migrations`}
        help={
          isKo
            ? "비워 두면 알 수 없음(null)으로 두고 자동 되돌리기 초안을 만들지 않습니다. DB 마이그레이션이 없으면 위 체크박스를 켜세요([])."
            : "Leave empty when unknown (null) so no automatic revert draft is created. Check above if this repository has no DB migrations ([])."
        }
      >
        <div className="space-y-2">
          <label className="flex items-center gap-2 text-2xs text-fg2">
            <input
              type="checkbox"
              checked={noMigrations}
              data-testid="factory-post-merge-no-migrations"
              onChange={(e) => {
                if (e.target.checked) {
                  setMigrationText("");
                  updateWatch({ migrationPaths: [] });
                } else {
                  updateWatch({ migrationPaths: null });
                }
              }}
            />
            {isKo ? "DB 마이그레이션 없음" : "No database migrations"}
          </label>
          <Textarea
            id={`${id}-migrations`}
            value={migrationText}
            disabled={noMigrations}
            placeholder={"migrations/**\ndb/migrate/**"}
            onChange={(e) => {
              setMigrationText(e.target.value);
              const parsed = parseLines(e.target.value);
              updateWatch({ migrationPaths: parsed.length > 0 ? parsed : null });
            }}
            data-testid="factory-post-merge-migration-paths"
            className="min-h-16 font-mono text-[length:var(--t-ui)]"
          />
        </div>
      </Field>
    </div>
  );
}
