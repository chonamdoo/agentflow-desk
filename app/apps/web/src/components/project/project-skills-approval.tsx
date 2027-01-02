import type {
  AgentSkillListResponse,
  ProjectSkillApproval,
  ProjectSkillSource,
  ProjectSkillTrustIssue,
} from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Check, RefreshCw, ShieldCheck } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { SettingsSection } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { ApiRequestError, useClient } from "@/lib/api";
import { isClientDisconnected, useClientDisconnected } from "@/lib/offline-guard";
import { snapshotKey } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

function projectSkillIdKey(approval: Pick<ProjectSkillApproval, "source" | "slug">): string {
  return `${approval.source}::${approval.slug}`;
}

function projectSkillApprovalKey(
  approval: Pick<ProjectSkillApproval, "source" | "slug" | "sha256">,
): string {
  return `${approval.source}::${approval.slug}::${approval.sha256}`;
}

function sourceLabelKo(source: ProjectSkillSource): string {
  return `프로젝트 (${source})`;
}

function trustIssueMessageKo(issue: ProjectSkillTrustIssue): string {
  switch (issue.code) {
    case "directory_limit":
      return `${issue.source} 폴더의 스킬 수가 한도(${issue.limit}개)를 넘었어요. 항목을 줄인 뒤 새로고침하세요.`;
    case "collision":
      return `${issue.source} 폴더에 이름이 겹치는 스킬이 있어요. 중복을 정리한 뒤 새로고침하세요.`;
    case "reserved":
      return `${issue.source} 폴더에 예약된 이름과 겹치는 스킬이 있어요. 이름을 바꾼 뒤 새로고침하세요.`;
    case "unavailable":
      return issue.source
        ? `${issue.source} 폴더의 프로젝트 스킬 승인 상태를 확인하지 못했어요.`
        : "프로젝트 스킬 승인 상태를 확인하지 못했어요.";
  }
}

export interface ProjectSkillTrustEvaluation {
  readonly trustUnavailable: boolean;
  readonly issues: readonly ProjectSkillTrustIssue[];
  readonly approvedProjectSlugs: ReadonlySet<string>;
  readonly unapprovedProjectSlugs: ReadonlySet<string>;
  readonly projectCandidateSlugs: ReadonlySet<string>;
  readonly userSkillSlugs: ReadonlySet<string>;
}

export function evaluateProjectSkillTrust(
  data: AgentSkillListResponse | undefined,
  isError: boolean,
): ProjectSkillTrustEvaluation {
  const trust = data?.projectTrust;
  const userSkillSlugs = new Set<string>(
    (data?.skills ?? []).filter((skill) => skill.scope === "user").map((skill) => skill.name),
  );
  if (isError || !trust) {
    return {
      trustUnavailable: true,
      issues: [],
      approvedProjectSlugs: new Set<string>(),
      unapprovedProjectSlugs: new Set<string>(),
      projectCandidateSlugs: new Set<string>(),
      userSkillSlugs,
    };
  }
  const projectCandidateSlugs = new Set<string>();
  const unapprovedProjectSlugs = new Set<string>();
  const rawApprovedSlugs = new Set<string>();
  for (const candidate of trust.candidates ?? []) {
    const slug = candidate.approval.slug;
    projectCandidateSlugs.add(slug);
    if (candidate.approved) {
      rawApprovedSlugs.add(slug);
    } else {
      unapprovedProjectSlugs.add(slug);
    }
  }
  const approvedProjectSlugs = new Set<string>();
  for (const slug of rawApprovedSlugs) {
    if (!unapprovedProjectSlugs.has(slug)) {
      approvedProjectSlugs.add(slug);
    }
  }
  return {
    trustUnavailable: false,
    issues: trust.issues ?? [],
    approvedProjectSlugs,
    unapprovedProjectSlugs,
    projectCandidateSlugs,
    userSkillSlugs,
  };
}

export function isSlashSkillAllowedForProject(
  slug: string,
  trustEval: ProjectSkillTrustEvaluation,
): boolean {
  if (!slug) return false;
  if (trustEval.trustUnavailable) return false;
  if (trustEval.unapprovedProjectSlugs.has(slug)) return false;
  if (trustEval.issues.length > 0) {
    return trustEval.approvedProjectSlugs.has(slug);
  }
  return true;
}

function isConflictError(error: unknown): boolean {
  if (!(error instanceof ApiRequestError)) return false;
  return error.status === 409 || error.code === "project_skill_approval_version_conflict";
}

export function ProjectSkillsApproval({ projectId }: { readonly projectId: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const disconnected = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const locked = disconnected || viewOnly || hostMode !== "normal";

  const skillsQuery = useQuery({
    queryKey: ["agent-config-skills", projectId, "project-trust"],
    queryFn: () => client.agentConfig.listSkills(projectId),
    retry: false,
  });

  const trust = skillsQuery.data?.projectTrust;
  const candidates = trust?.candidates ?? [];
  const approvedCandidateKeys = candidates
    .filter((candidate) => candidate.approved)
    .map((candidate) => projectSkillApprovalKey(candidate.approval));
  const savedKeys = (trust?.saved ?? []).map((entry) => projectSkillApprovalKey(entry));
  const candidateKeysSignature = candidates
    .map(
      (candidate) =>
        `${projectSkillApprovalKey(candidate.approval)}:${candidate.approved ? "1" : "0"}`,
    )
    .sort()
    .join(",");
  const savedSignature = `${projectId}:${trust?.version ?? -1}:${[...savedKeys].sort().join(",")}:${candidateKeysSignature}`;

  const [syncedSignature, setSyncedSignature] = useState(savedSignature);
  const [draftSelected, setDraftSelected] = useState<ReadonlySet<string>>(
    () => new Set(approvedCandidateKeys),
  );
  const [saving, setSaving] = useState(false);
  const [statusMessage, setStatusMessage] = useState<{
    readonly projectId: string;
    readonly tone: "ok" | "error" | "conflict";
    readonly text: string;
  } | null>(null);

  const activeProjectRef = useRef(projectId);
  activeProjectRef.current = projectId;
  const opGenRef = useRef(0);

  if (syncedSignature !== savedSignature) {
    setSyncedSignature(savedSignature);
    setDraftSelected(new Set(approvedCandidateKeys));
    if (statusMessage && statusMessage.projectId !== projectId) {
      setStatusMessage(null);
    }
  }

  const visibleStatus = statusMessage?.projectId === projectId ? statusMessage : null;
  const savedByIdKey = new Map(
    (trust?.saved ?? []).map((entry) => [projectSkillIdKey(entry), entry] as const),
  );
  const limit = trust?.limit ?? 0;

  const isDirty = (() => {
    if (!trust) return false;
    const baselineSet = new Set(approvedCandidateKeys);
    if (baselineSet.size !== draftSelected.size) return true;
    for (const key of draftSelected) {
      if (!baselineSet.has(key)) return true;
    }
    return false;
  })();

  const toggleCandidate = (approvalKey: string) => {
    if (locked || saving) return;
    setDraftSelected((prev) => {
      const next = new Set(prev);
      if (next.has(approvalKey)) {
        next.delete(approvalKey);
      } else {
        if (limit > 0 && next.size >= limit) return prev;
        next.add(approvalKey);
      }
      return next;
    });
    setStatusMessage(null);
  };

  const handleCancel = () => {
    opGenRef.current += 1;
    setDraftSelected(new Set(approvedCandidateKeys));
    setStatusMessage(null);
  };

  const handleRefresh = async () => {
    const capturedProjectId = projectId;
    const gen = ++opGenRef.current;
    setStatusMessage(null);
    await skillsQuery.refetch();
    if (activeProjectRef.current !== capturedProjectId || opGenRef.current !== gen) return;
  };

  const handleSave = async () => {
    if (!trust || locked || saving || isClientDisconnected()) return;
    const capturedProjectId = projectId;
    const gen = ++opGenRef.current;
    const selectedApprovals: ProjectSkillApproval[] = [];
    for (const candidate of candidates) {
      const approvalKey = projectSkillApprovalKey(candidate.approval);
      if (draftSelected.has(approvalKey)) {
        selectedApprovals.push(candidate.approval);
      }
    }
    setSaving(true);
    setStatusMessage(null);
    try {
      await client.updateSettings({
        projects: {
          [capturedProjectId]: {
            approvedSkills: selectedApprovals,
            approvedSkillsVersion: trust.version ?? 0,
          },
        },
      });
      if (activeProjectRef.current !== capturedProjectId || opGenRef.current !== gen) return;
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: snapshotKey }),
        queryClient.invalidateQueries({ queryKey: ["agent-config-skills"] }),
        queryClient.invalidateQueries({ queryKey: ["commands"] }),
      ]);
      if (activeProjectRef.current !== capturedProjectId || opGenRef.current !== gen) return;
      setStatusMessage({
        projectId: capturedProjectId,
        tone: "ok",
        text: `프로젝트 스킬 ${selectedApprovals.length}개 승인을 저장했어요. 실제 작업 전달 여부는 작업 상세 근거에서 따로 확인합니다.`,
      });
    } catch (error) {
      if (activeProjectRef.current !== capturedProjectId || opGenRef.current !== gen) return;
      if (isConflictError(error)) {
        await skillsQuery.refetch();
        if (activeProjectRef.current !== capturedProjectId || opGenRef.current !== gen) return;
        setStatusMessage({
          projectId: capturedProjectId,
          tone: "conflict",
          text: "다른 곳에서 프로젝트 스킬 승인이 먼저 바뀌었어요. 최신 승인 목록을 다시 불러왔으니 확인한 뒤 다시 저장해 주세요.",
        });
      } else {
        setDraftSelected(new Set(approvedCandidateKeys));
        setStatusMessage({
          projectId: capturedProjectId,
          tone: "error",
          text: error instanceof Error ? error.message : "프로젝트 스킬 승인을 저장하지 못했어요.",
        });
      }
    } finally {
      if (activeProjectRef.current === capturedProjectId && opGenRef.current === gen) {
        setSaving(false);
      }
    }
  };

  if (skillsQuery.isPending) {
    return (
      <SettingsSection
        title="프로젝트 스킬 승인"
        description="저장소 폴더에서 발견한 스킬을 승인해야 이 프로젝트에서 사용할 수 있어요."
      >
        <p className="py-1 text-2xs text-muted-foreground">
          프로젝트 스킬 승인 상태를 불러오는 중…
        </p>
      </SettingsSection>
    );
  }

  if (skillsQuery.isError) {
    return (
      <SettingsSection
        title="프로젝트 스킬 승인"
        description="저장소 폴더에서 발견한 스킬을 승인해야 이 프로젝트에서 사용할 수 있어요."
      >
        <div
          role="alert"
          data-testid="project-skills-load-error"
          className="my-1 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-3 py-2.5 text-2xs text-[var(--failed)]"
        >
          <span>프로젝트 스킬 승인 상태를 불러오지 못했어요.</span>
          <Button
            type="button"
            size="xs"
            variant="ghost"
            data-testid="project-skills-refresh-btn"
            disabled={skillsQuery.isFetching}
            onClick={() => void handleRefresh()}
          >
            <RefreshCw className={cn("size-3", skillsQuery.isFetching && "animate-spin")} />
            다시 확인
          </Button>
        </div>
      </SettingsSection>
    );
  }

  if (!trust) return null;

  return (
    <SettingsSection
      title="프로젝트 스킬 승인"
      description="승인(프로젝트 허용), 목록 노출(/ 메뉴), 실제 전달(작업 근거)은 서로 구분됩니다. 파일 내용이 바뀌면 다시 승인해야 해요."
    >
      <div
        data-testid="project-skills-approval-section"
        data-project-id={projectId}
        className="space-y-3.5 py-1"
      >
        <div className="flex flex-wrap items-center justify-between gap-2 text-2xs text-muted-foreground">
          <span className="tabular-nums">
            승인 {draftSelected.size} / {limit} · 버전 v{trust.version ?? 0}
          </span>
          <Button
            type="button"
            size="xs"
            variant="ghost"
            data-testid="project-skills-refresh-btn"
            disabled={skillsQuery.isFetching || saving}
            onClick={() => void handleRefresh()}
          >
            <RefreshCw className={cn("size-3", skillsQuery.isFetching && "animate-spin")} />
            다시 확인
          </Button>
        </div>

        {(trust.issues ?? []).length > 0 ? (
          <div
            role="alert"
            data-testid="project-skills-trust-issues"
            className="space-y-1.5 rounded-lg border border-[var(--needs)]/40 bg-[var(--needs)]/10 px-3 py-2.5 text-2xs text-[var(--fg)]"
          >
            {(trust.issues ?? []).map((issue, idx) => (
              <p key={`${issue.code}-${issue.source ?? idx}`} className="flex items-start gap-1.5">
                <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--needs)]" />
                <span>{trustIssueMessageKo(issue)}</span>
              </p>
            ))}
          </div>
        ) : null}

        {visibleStatus ? (
          <div
            role={visibleStatus.tone === "ok" ? "status" : "alert"}
            data-testid={
              visibleStatus.tone === "conflict"
                ? "project-skills-conflict-alert"
                : "project-skills-status-alert"
            }
            className={cn(
              "rounded-lg border px-3 py-2.5 text-2xs",
              visibleStatus.tone === "ok"
                ? "border-[var(--done)]/40 bg-[var(--done)]/10 text-[var(--fg)]"
                : "border-[var(--failed)]/40 bg-[var(--failed)]/10 text-[var(--failed)]",
            )}
          >
            {visibleStatus.text}
          </div>
        ) : null}

        {candidates.length === 0 ? (
          <p data-testid="project-skills-empty" className="py-1 text-2xs text-muted-foreground">
            이 프로젝트 폴더(.agent-flow/skills · .agents/skills · .claude/skills)에 승인 대상
            스킬이 없어요.
          </p>
        ) : (
          <ul
            data-testid="project-skills-candidate-list"
            className="divide-y divide-[var(--line)] rounded-lg border border-[var(--line)] bg-[var(--s1)]"
          >
            {candidates.map((candidate) => {
              const idKey = projectSkillIdKey(candidate.approval);
              const approvalKey = projectSkillApprovalKey(candidate.approval);
              const checked = draftSelected.has(approvalKey);
              const savedEntry = savedByIdKey.get(idKey);
              const needsReconfirm =
                Boolean(savedEntry) &&
                !candidate.approved &&
                savedEntry?.sha256 !== candidate.approval.sha256;
              return (
                <li
                  key={approvalKey}
                  data-testid={`project-skill-row-${candidate.approval.source}-${candidate.approval.slug}`}
                  className="flex items-start gap-2.5 px-3.5 py-3 text-2xs"
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    disabled={
                      locked || saving || (!checked && limit > 0 && draftSelected.size >= limit)
                    }
                    aria-label={`${candidate.approval.slug} (${candidate.approval.source}) 승인`}
                    data-testid={`project-skill-toggle-${candidate.approval.source}-${candidate.approval.slug}`}
                    onChange={() => toggleCandidate(approvalKey)}
                    className="mt-0.5 size-4 shrink-0"
                  />
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="break-all font-mono font-semibold text-[var(--fg)]">
                        {candidate.approval.slug}
                      </span>
                      <span className="rounded-[var(--r-pill)] border border-[var(--line)] bg-[var(--s2)] px-1.5 py-0.5 font-mono text-3xs text-[var(--fg2)]">
                        {sourceLabelKo(candidate.approval.source)}
                      </span>
                      {candidate.approved ? (
                        <span className="inline-flex items-center gap-0.5 rounded-[var(--r-pill)] border border-[var(--done)]/40 bg-[var(--done)]/10 px-1.5 py-0.5 text-3xs font-medium text-[var(--done)]">
                          <ShieldCheck className="size-3" />
                          승인됨
                        </span>
                      ) : needsReconfirm ? (
                        <span
                          data-testid={`project-skill-reconfirm-${candidate.approval.slug}`}
                          className="rounded-[var(--r-pill)] border border-[var(--needs)]/40 bg-[var(--needs)]/10 px-1.5 py-0.5 text-3xs font-medium text-[var(--needs)]"
                        >
                          변경 후 재확인 필요
                        </span>
                      ) : (
                        <span className="rounded-[var(--r-pill)] border border-[var(--line)] bg-[var(--s2)] px-1.5 py-0.5 text-3xs text-[var(--fg3)]">
                          미승인
                        </span>
                      )}
                    </div>
                    {candidate.description ? (
                      <p className="break-words text-3xs text-muted-foreground">
                        {candidate.description}
                      </p>
                    ) : null}
                    <p className="font-mono text-3xs text-[var(--fg4)]">
                      {candidate.approval.sha256.slice(0, 19)}
                    </p>
                  </div>
                </li>
              );
            })}
          </ul>
        )}

        {candidates.length > 0 ? (
          <div className="flex flex-wrap items-center gap-2 pt-1">
            <Button
              type="button"
              size="sm"
              data-testid="project-skills-save-btn"
              disabled={locked || saving || !isDirty}
              onClick={() => void handleSave()}
            >
              <Check className="size-3.5" />
              {saving ? "저장 중…" : "승인 저장"}
            </Button>
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="project-skills-cancel-btn"
              disabled={saving || !isDirty}
              onClick={handleCancel}
            >
              취소
            </Button>
          </div>
        ) : null}
      </div>
    </SettingsSection>
  );
}

interface ComposerSkillEntry {
  readonly key: string;
  readonly slug: string;
  readonly originLabel: string;
  readonly approvalLabel: string;
  readonly description: string;
  readonly selectable: boolean;
}

export function NewSessionSkillPicker({
  projectId,
  provider,
  selectedSkills,
  disabled,
  onToggleSkill,
  onPruneBlockedSkills,
}: {
  readonly projectId: string;
  readonly provider: string | null;
  readonly selectedSkills: readonly string[];
  readonly disabled?: boolean;
  readonly onToggleSkill: (skillId: string) => void;
  readonly onPruneBlockedSkills?: (nextSelectedSkills: readonly string[]) => void;
}) {
  const client = useClient();
  const commandsQuery = useQuery({
    queryKey: ["commands", "project-skill-picker", projectId, provider],
    queryFn: ({ signal }) =>
      provider ? client.listProjectSlashCommands(projectId, provider, signal) : Promise.resolve([]),
    enabled: Boolean(provider),
    staleTime: 30_000,
  });
  const onPruneRef = useRef(onPruneBlockedSkills);
  onPruneRef.current = onPruneBlockedSkills;
  const selectedSkillsRef = useRef(selectedSkills);
  selectedSkillsRef.current = selectedSkills;
  const lastPrunedKeyRef = useRef<string>("");

  const skillsQuery = useQuery({
    queryKey: ["agent-config-skills", projectId, "project-trust"],
    queryFn: async () => {
      const data = await client.agentConfig.listSkills(projectId);
      const nextEval = evaluateProjectSkillTrust(data, false);
      const currentSelected = selectedSkillsRef.current;
      if (currentSelected.length > 0) {
        const allowed = currentSelected.filter((slug) =>
          isSlashSkillAllowedForProject(slug, nextEval),
        );
        if (allowed.length !== currentSelected.length) {
          onPruneRef.current?.(allowed);
        }
      }
      return data;
    },
    retry: false,
    staleTime: 30_000,
  });

  const trustEval = useMemo(
    () => evaluateProjectSkillTrust(skillsQuery.data, skillsQuery.isError),
    [skillsQuery.data, skillsQuery.isError],
  );

  if (skillsQuery.isSuccess && selectedSkills.length > 0) {
    const allowed = selectedSkills.filter((slug) => isSlashSkillAllowedForProject(slug, trustEval));
    if (allowed.length !== selectedSkills.length) {
      const pruneKey = `${projectId}:${skillsQuery.dataUpdatedAt}:${selectedSkills.join(",")}`;
      if (lastPrunedKeyRef.current !== pruneKey) {
        lastPrunedKeyRef.current = pruneKey;
        queueMicrotask(() => {
          onPruneRef.current?.(allowed);
        });
      }
    }
  }

  if (skillsQuery.isPending) return null;

  if (trustEval.trustUnavailable) {
    return (
      <section
        data-testid="new-session-skill-picker"
        data-project-id={projectId}
        aria-label="이번 대화 스킬 선택"
        className="mt-[var(--s3u)] w-full rounded-[var(--r-xl)] border border-[var(--failed)]/40 bg-[var(--failed)]/10 p-[var(--s3u)] text-left"
      >
        <div
          role="alert"
          data-testid="new-session-skill-picker-error"
          className="flex flex-wrap items-center justify-between gap-2 text-2xs text-[var(--failed)]"
        >
          <span>
            프로젝트 스킬 승인 상태를 확인하지 못해 스킬 선택을 잠갔어요. 다시 확인해 주세요.
          </span>
          <Button
            type="button"
            size="xs"
            variant="ghost"
            data-testid="new-session-skill-picker-refresh-btn"
            disabled={skillsQuery.isFetching}
            onClick={() => void skillsQuery.refetch()}
          >
            <RefreshCw className={cn("size-3", skillsQuery.isFetching && "animate-spin")} />
            다시 확인
          </Button>
        </div>
      </section>
    );
  }

  const trust = skillsQuery.data?.projectTrust;
  const entries: ComposerSkillEntry[] = [];
  const savedByIdKey = new Map(
    (trust?.saved ?? []).map((entry) => [projectSkillIdKey(entry), entry] as const),
  );

  for (const candidate of trust?.candidates ?? []) {
    const idKey = projectSkillIdKey(candidate.approval);
    const key = `project:${idKey}`;
    const savedEntry = savedByIdKey.get(idKey);
    const needsReconfirm =
      Boolean(savedEntry) &&
      !candidate.approved &&
      savedEntry?.sha256 !== candidate.approval.sha256;
    const selectable =
      candidate.approved && !trustEval.unapprovedProjectSlugs.has(candidate.approval.slug);
    entries.push({
      key,
      slug: candidate.approval.slug,
      originLabel: sourceLabelKo(candidate.approval.source),
      approvalLabel: selectable ? "승인됨" : needsReconfirm ? "변경 후 재확인 필요" : "미승인",
      description: candidate.description,
      selectable,
    });
  }

  if (trustEval.issues.length === 0) {
    for (const cmd of commandsQuery.data ?? []) {
      if (cmd.kind !== "skill") continue;
      const slug = cmd.name.toLowerCase().startsWith("skill:")
        ? cmd.name.slice("skill:".length)
        : cmd.name;
      if (!slug) continue;
      if (trustEval.projectCandidateSlugs.has(slug)) continue;
      const key = `catalog:${slug}`;
      entries.push({
        key,
        slug,
        originLabel: trustEval.userSkillSlugs.has(slug) ? "사용자 목록" : "기본·사용자 목록",
        approvalLabel: "목록 노출",
        description: cmd.description,
        selectable: true,
      });
    }
  }

  if (entries.length === 0 && trustEval.issues.length === 0) return null;

  return (
    <section
      data-testid="new-session-skill-picker"
      data-project-id={projectId}
      aria-label="이번 대화 스킬 선택"
      className="mt-[var(--s3u)] w-full space-y-2 rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] text-left"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-2xs font-semibold text-[var(--fg)]">
          직접 지정 스킬 선택 ({selectedSkills.length}개 선택)
        </span>
        <span className="text-3xs text-[var(--fg3)]">
          여러 개를 고르면 각 ID가 한 번씩 전달돼요 · 실제 전달 근거는 별도 확인
        </span>
      </div>
      {trustEval.issues.length > 0 ? (
        <div
          role="alert"
          data-testid="new-session-skill-picker-trust-issues"
          className="space-y-1 rounded-lg border border-[var(--needs)]/40 bg-[var(--needs)]/10 px-2.5 py-2 text-2xs text-[var(--fg)]"
        >
          {trustEval.issues.map((issue, idx) => (
            <p key={`${issue.code}-${issue.source ?? idx}`} className="flex items-start gap-1.5">
              <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--needs)]" />
              <span>{trustIssueMessageKo(issue)}</span>
            </p>
          ))}
        </div>
      ) : null}
      {entries.length > 0 ? (
        <div className="flex flex-wrap gap-1.5">
          {entries.map((entry) => {
            const active = selectedSkills.includes(entry.slug);
            return (
              <button
                key={entry.key}
                type="button"
                aria-pressed={active}
                disabled={disabled || !entry.selectable}
                data-testid={`composer-skill-option-${entry.key}`}
                onClick={() => onToggleSkill(entry.slug)}
                className={cn(
                  "nara-focus-inset inline-flex min-h-8 items-center gap-1.5 rounded-[var(--r-md)] border px-2.5 py-1 text-2xs transition-colors",
                  active
                    ? "border-[var(--action)] bg-[var(--sel)] font-semibold text-[var(--fg)]"
                    : "border-[var(--line)] bg-[var(--s2)] text-[var(--fg2)] hover:bg-[var(--hov)]",
                  !entry.selectable && "cursor-not-allowed opacity-55",
                )}
                title={entry.description || undefined}
              >
                <span className="max-w-44 truncate font-mono">{entry.slug}</span>
                <span className="rounded-[var(--r-sm)] bg-[var(--s1)] px-1 py-0.5 text-3xs text-[var(--fg3)]">
                  {entry.originLabel}
                </span>
                <span className="text-3xs text-[var(--fg3)]">{entry.approvalLabel}</span>
              </button>
            );
          })}
        </div>
      ) : null}
    </section>
  );
}
