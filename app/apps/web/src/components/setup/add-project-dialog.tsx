import type { EmptyProjectMode, ProjectSource } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Copy, FolderOpen, GitBranch, Info, TriangleAlert } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ApiRequestError, useClient } from "@/lib/api";
import { throwIfAfResultFailed } from "@/lib/api/http";
import { copyWithFeedback } from "@/lib/copy";
import { useI18n } from "@/lib/i18n";
import { offlineActionErrorMessage, useClientDisconnected } from "@/lib/offline-guard";
import { isProjectsModesAvailable } from "@/lib/project-mode";
import { snapshotQuery } from "@/lib/snapshot-query";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";
import { FolderBrowser } from "./folder-browser";

interface ProjectAddRemediation {
  code: string;
  title: string;
  description: string;
  command?: string;
  envHint?: string;
  lockPath?: string;
  rawMessage: string;
}

function resolveProjectAddErrorCode(error: ApiRequestError): string {
  if (
    error.code === "tools_lock_missing" ||
    error.code === "tools_lock_invalid" ||
    error.code === "af_not_executable" ||
    error.code === "state_root_resolution_failed" ||
    error.code === "kit_upgrade_blocked" ||
    error.code === "state_root_mismatch"
  ) {
    return error.code;
  }
  if (error.code === "af_failed") {
    const combined = `${error.stderr ?? ""}\n${error.stdout ?? ""}\n${error.message}`.toLowerCase();
    if (combined.includes("kit_upgrade_blocked")) return "kit_upgrade_blocked";
    if (combined.includes("state_root_mismatch")) return "state_root_mismatch";
    if (combined.includes("tools_lock_missing")) return "tools_lock_missing";
    if (combined.includes("tools_lock_invalid")) return "tools_lock_invalid";
    if (combined.includes("af_not_executable")) return "af_not_executable";
  }
  return error.code;
}

function extractLockPathFromMessage(message: string): string | undefined {
  const lockMatch = message.match(
    /(?:at|in)\s+(.+?tools\.lock\.json)|tools\.lock\.json\s*\(([^)]+)\)/,
  );
  const candidate = (lockMatch?.[1] ?? lockMatch?.[2])?.trim();
  return candidate ? candidate : undefined;
}

function classifyProjectAddRemediation(
  error: unknown,
  lang: "en" | "ko",
): ProjectAddRemediation | null {
  if (!(error instanceof ApiRequestError)) return null;
  const code = resolveProjectAddErrorCode(error);
  const expectedLockPath = extractLockPathFromMessage(error.message);
  const isKo = lang === "ko";

  switch (code) {
    case "tools_lock_missing":
      return {
        code,
        title: isKo
          ? "Nara 실행 설정(tools.lock.json)이 없습니다"
          : "Nara tools.lock.json is missing",
        description: isKo
          ? "터미널에서 아래 명령으로 tools.lock.json을 생성하거나 AF_BIN 환경 변수를 설정한 뒤 다시 시도해 주세요."
          : "Run the command below to generate tools.lock.json, or set AF_BIN and try again.",
        command: "af tools resolve",
        envHint: "AF_BIN",
        lockPath: expectedLockPath ?? "tools.lock.json",
        rawMessage: error.message,
      };
    case "tools_lock_invalid":
      return {
        code,
        title: isKo
          ? "tools.lock.json 또는 AF_BIN 설정이 올바르지 않습니다"
          : "Invalid tools.lock.json or AF_BIN configuration",
        description: isKo
          ? "tools.lock.json 경로와 AF_BIN 설정을 확인한 뒤 아래 명령을 실행해 주세요."
          : "Verify your tools.lock.json file and AF_BIN path, then run the command below.",
        command: "af tools resolve",
        envHint: "AF_BIN",
        lockPath: expectedLockPath ?? "tools.lock.json",
        rawMessage: error.message,
      };
    case "af_not_executable":
      return {
        code,
        title: isKo
          ? "등록된 af 실행 파일을 실행할 수 없습니다"
          : "Locked af executable cannot be run",
        description: isKo
          ? "tools.lock.json에 지정된 실행 파일 권한을 확인하거나 af tools resolve / AF_BIN을 다시 설정해 주세요."
          : "Check executable permissions for the locked binary, or re-run af tools resolve / set AF_BIN.",
        command: "af tools resolve",
        envHint: "AF_BIN",
        lockPath: expectedLockPath ?? "tools.lock.json",
        rawMessage: error.message,
      };
    case "state_root_resolution_failed":
      return {
        code,
        title: isKo
          ? "Nara 상태 경로(AGENT_FLOW_STATE_ROOT)를 확인하지 못했습니다"
          : "Failed to resolve AGENT_FLOW_STATE_ROOT",
        description: isKo
          ? "AGENT_FLOW_STATE_ROOT 환경 변수에 올바른 절대 경로를 지정하거나 비운 뒤 다시 시도해 주세요."
          : "Verify AGENT_FLOW_STATE_ROOT is a valid absolute path (or unset it) and try again.",
        envHint: "AGENT_FLOW_STATE_ROOT",
        rawMessage: error.message,
      };
    case "kit_upgrade_blocked":
      return {
        code,
        title: isKo
          ? "진행 중인 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다"
          : "Project kit upgrade is blocked by active runs",
        description: isKo
          ? "진행 중인 실행을 마치거나 중단한 뒤 다시 시도해 주세요."
          : "Finish or abort active runs for this repository, then try adding the project again.",
        command: "af status --all",
        rawMessage: error.message,
      };
    case "state_root_mismatch":
      return {
        code,
        title: isKo
          ? "이 저장소는 다른 상태 경로에 등록되어 있습니다"
          : "Repository belongs to a different Nara state root",
        description: isKo
          ? "AGENT_FLOW_STATE_ROOT 환경을 맞추거나 아래 명령으로 저장소 연결을 다시 지정해 주세요."
          : "Match AGENT_FLOW_STATE_ROOT or rebind this repository using the command below.",
        command: "af project add --rebind",
        envHint: "AGENT_FLOW_STATE_ROOT",
        rawMessage: error.message,
      };
    default:
      return null;
  }
}

type ProjectAddAttempt =
  | ProjectSource
  | { type: "empty"; name: string; projectMode?: EmptyProjectMode };

interface EmptyProjectErrorState {
  code: string;
  title: string;
  description: string;
  rawMessage?: string;
  existingProject?: { id: string; path: string };
}

function normalizeFolderPath(value: string): string {
  return value.replace(/[\\/]+$/, "");
}

function extractExistingFolderPath(message: string): string | null {
  return message.match(/: ((?:\/|[A-Za-z]:[\\/]).*)$/s)?.[1]?.trim() ?? null;
}

function classifyEmptyProjectError(
  error: unknown,
  t: ReturnType<typeof useI18n>["t"],
  lang: "en" | "ko",
): EmptyProjectErrorState {
  if (!(error instanceof ApiRequestError)) {
    return {
      code: "unknown",
      title: t("addProject.error.unknownTitle"),
      description: t("addProject.error.unknownDesc"),
      rawMessage: error instanceof Error ? error.message : undefined,
    };
  }
  if (error.code === "offline") {
    return {
      code: error.code,
      title: t("addProject.error.unknownTitle"),
      description: offlineActionErrorMessage(lang),
      rawMessage: error.message,
    };
  }
  switch (error.code) {
    case "invalid_project_name":
      return {
        code: error.code,
        title: t("addProject.error.invalidNameTitle"),
        description: t("addProject.error.invalidNameDesc"),
        rawMessage: error.message,
      };
    case "project_folder_unavailable":
      return {
        code: error.code,
        title: t("addProject.error.folderUnavailableTitle"),
        description: t("addProject.error.folderUnavailableDesc"),
        rawMessage: error.message,
      };
    case "project_folder_exists":
      return {
        code: error.code,
        title: t("addProject.error.folderExistsTitle"),
        description: t("addProject.error.folderExistsDesc"),
        rawMessage: error.message,
      };
    case "git_not_found":
      return {
        code: error.code,
        title: t("addProject.error.gitNotFoundTitle"),
        description: t("addProject.error.gitNotFoundDesc"),
        rawMessage: error.message,
      };
    case "git_init_failed":
      return {
        code: error.code,
        title: t("addProject.error.gitInitFailedTitle"),
        description: t("addProject.error.gitInitFailedDesc"),
        rawMessage: error.message,
      };
    case "project_add_restricted":
      return {
        code: error.code,
        title: t("addProject.error.restrictedTitle"),
        description: t("addProject.error.restrictedDesc"),
        rawMessage: error.message,
      };
    case "forbidden":
    case "readonly_forbidden":
    case "owner_approval_required":
      return {
        code: error.code,
        title: t("addProject.error.forbiddenTitle"),
        description: t("addProject.error.forbiddenDesc"),
        rawMessage: error.message,
      };
    default:
      return {
        code: error.code,
        title: t("addProject.error.unknownTitle"),
        description: t("addProject.error.unknownDesc"),
        rawMessage: error.message,
      };
  }
}

/** Pick a local folder (server-side picker) or clone a GitHub repo. Shared by setup and the sidebar. */
export function ProjectSourcePicker({
  onCreated,
  onCreatingChange,
  disabled = false,
  submitLabel,
}: {
  onCreated: (projectId: string) => void;
  onCreatingChange?: (creating: boolean) => void;
  disabled?: boolean;
  submitLabel?: string;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const offline = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const blocked = disabled || offline || viewOnly;
  const { lang, t } = useI18n();
  const resolvedSubmitLabel = submitLabel ?? t("addProject.submit");
  const emptyNameId = useId();
  const { data: capabilities } = useQuery({
    ...snapshotQuery(client),
    enabled: false,
    select: (snapshot) => snapshot.capabilities,
  });
  const modesAvailable = isProjectsModesAvailable(capabilities);
  const [emptyName, setEmptyName] = useState("");
  const [emptyMode, setEmptyMode] = useState<EmptyProjectMode>("coding");
  const [emptyError, setEmptyError] = useState<EmptyProjectErrorState | null>(null);
  const [createdPath, setCreatedPath] = useState<string | null>(null);
  const [activeAction, setActiveAction] = useState<"empty" | "folder" | "clone" | null>(null);
  const [source, setSource] = useState<"folder" | "clone">("folder");
  const [folder, setFolder] = useState<string | null>(null);
  const [url, setUrl] = useState("");
  const [pendingProjectId, setPendingProjectId] = useState<string | null>(null);
  const [pendingRequiresAf, setPendingRequiresAf] = useState(true);
  const [remediation, setRemediation] = useState<ProjectAddRemediation | null>(null);
  const submitLockRef = useRef(false);
  const attemptSeqRef = useRef(0);
  const rootRef = useRef<HTMLDivElement>(null);

  const refreshWaitMs = 5000;
  const [refreshDeadline, setRefreshDeadline] = useState<number | null>(null);
  const refreshPaused = pendingProjectId !== null && refreshDeadline === null;
  const waitingForProject = pendingProjectId !== null && !refreshPaused;
  const { data: projectedProjectId } = useQuery({
    ...snapshotQuery(client),
    enabled: waitingForProject,
    refetchInterval: waitingForProject ? 500 : false,
    select: (snapshot) =>
      pendingProjectId &&
      snapshot.projects.some((project) => project.id === pendingProjectId) &&
      (!pendingRequiresAf ||
        snapshot.af?.projects.some((project) => project.id === pendingProjectId))
        ? pendingProjectId
        : null,
  });
  const create = useMutation({
    mutationFn: async (input: ProjectAddAttempt) => {
      if (input.type === "empty") {
        const result = await client.createEmptyProject({
          name: input.name,
          ...(input.projectMode !== undefined ? { projectMode: input.projectMode } : {}),
        });
        if (!("code" in result)) {
          return { generalProject: result.project, kind: "empty_general" as const };
        }
        throwIfAfResultFailed("project-add", result);
        const { registration } = result;
        if (!registration) throw new Error("Nara did not return project registration");
        if (registration.kit.action === "blocked") {
          throw new ApiRequestError(
            409,
            "kit_upgrade_blocked",
            "Kit upgrade is blocked: unresolved runs exist",
          );
        }
        return { registration, kind: "empty" as const };
      }
      const path =
        input.type === "local" ? input.path : (await client.cloneProject({ url: input.url })).path;
      const { registration } = await client.afOp("project-add", { path });
      if (!registration) throw new Error("Nara did not return project registration");
      if (registration.kit.action === "blocked") {
        throw new ApiRequestError(
          409,
          "kit_upgrade_blocked",
          "Kit upgrade is blocked: unresolved runs exist",
        );
      }
      return { registration, kind: input.type };
    },
    onMutate: () => {
      setRemediation(null);
      setEmptyError(null);
      setCreatedPath(null);
    },
    onSuccess: (outcome) => {
      setRemediation(null);
      setEmptyError(null);
      if (outcome.kind === "empty_general") {
        const project = outcome.generalProject;
        const name = project.path.split(/[/\\]/).filter(Boolean).at(-1) ?? project.id;
        setCreatedPath(project.path);
        toast.success(t("addProject.emptyCreatedToast", { name }), {
          description: project.path,
        });
        setPendingRequiresAf(false);
        setRefreshDeadline(Date.now() + refreshWaitMs);
        setPendingProjectId(project.id);
        return;
      }
      const {
        registration: { project, kit },
        kind,
      } = outcome;
      const name = project.path.split(/[/\\]/).filter(Boolean).at(-1) ?? project.id;
      if (kind === "empty") {
        setCreatedPath(project.path);
        toast.success(t("addProject.emptyCreatedToast", { name }), {
          description: project.path,
        });
      } else {
        toast.success(t("addProject.addedToast", { name }));
      }
      toast.info(`Kit: ${kit.action}`);
      setPendingRequiresAf(true);
      setRefreshDeadline(Date.now() + refreshWaitMs);
      setPendingProjectId(project.id);
      try {
        void client.orchestration.ensure("pm", project.id).catch((error: unknown) => {
          console.warn("Failed to ensure PM for added project", project.id, error);
        });
      } catch (error) {
        console.warn("Failed to ensure PM for added project", project.id, error);
      }
    },
    onError: (e, input) => {
      submitLockRef.current = false;
      setActiveAction(null);
      onCreatingChange?.(false);
      const classified = classifyProjectAddRemediation(e, lang);
      if (!rootRef.current) {
        const reason =
          classified ?? (input.type === "empty" ? classifyEmptyProjectError(e, t, lang) : null);
        const known = reason !== null && reason.title !== t("addProject.error.unknownTitle");
        const description = known
          ? [reason.title, reason.description, classified?.command].filter(Boolean).join(" — ")
          : e.message;
        toast.error(t("addProject.addError"), { description });
        return;
      }
      if (classified) {
        setRemediation(classified);
        return;
      }
      setRemediation(null);
      if (input.type === "empty") {
        const parsed = classifyEmptyProjectError(e, t, lang);
        setEmptyError(parsed);
        if (parsed.code === "project_folder_exists") {
          const attemptSeq = attemptSeqRef.current;
          const existingPath = extractExistingFolderPath(parsed.rawMessage ?? "");
          void queryClient
            .fetchQuery({ ...snapshotQuery(client), staleTime: 0 })
            .then((snapshot) => {
              if (attemptSeqRef.current !== attemptSeq) return;
              if (!existingPath) return;
              const target = normalizeFolderPath(existingPath);
              const found = snapshot.projects.find(
                (project) => !project.archivedAt && normalizeFolderPath(project.path) === target,
              );
              if (!found) return;
              setEmptyError((prev) =>
                prev && prev.code === "project_folder_exists"
                  ? { ...prev, existingProject: { id: found.id, path: found.path } }
                  : prev,
              );
            })
            .catch(() => undefined);
        }
        return;
      }
      toast.error(t("addProject.addError"), { description: e.message });
    },
  });
  useEffect(() => {
    if (!pendingProjectId || refreshDeadline === null) return;
    if (projectedProjectId === pendingProjectId) {
      submitLockRef.current = false;
      setActiveAction(null);
      setPendingProjectId(null);
      onCreatingChange?.(false);
      onCreated(projectedProjectId);
      return;
    }
    if (!onCreatingChange) return;
    const timer = window.setTimeout(
      () => {
        setRefreshDeadline(null);
        onCreatingChange(false);
      },
      Math.max(0, refreshDeadline - Date.now()),
    );
    return () => window.clearTimeout(timer);
  }, [refreshDeadline, pendingProjectId, projectedProjectId, onCreated, onCreatingChange]);
  const creating = create.isPending || pendingProjectId !== null;
  const emptyValid = emptyName.trim().length > 0;
  const valid =
    source === "folder"
      ? Boolean(folder)
      : /^((https:\/\/|git@)github\.com[:/].+\/.+|[\w.-]+\/[\w.-]+)$/.test(url.trim());
  const startAttempt = (input: ProjectAddAttempt) => {
    if (blocked || creating || submitLockRef.current) return;
    if (input.type === "empty" && !input.name.trim()) return;
    submitLockRef.current = true;
    attemptSeqRef.current += 1;
    setActiveAction(input.type === "empty" ? "empty" : input.type === "local" ? "folder" : "clone");
    onCreatingChange?.(true);
    create.mutate(input);
  };

  return (
    <div ref={rootRef} className="min-w-0 space-y-4">
      {offline ? (
        <p data-testid="add-project-offline" className="t-2xs ink3 leading-snug">
          {offlineActionErrorMessage(lang)}
        </p>
      ) : viewOnly ? (
        <p data-testid="add-project-view-only" className="t-2xs ink3 leading-snug">
          {t("addProject.viewOnly")}
        </p>
      ) : null}
      <form
        className="min-w-0 space-y-3"
        onSubmit={(e) => {
          e.preventDefault();
          startAttempt({
            type: "empty",
            name: emptyName.trim(),
            ...(modesAvailable ? { projectMode: emptyMode } : {}),
          });
        }}
      >
        {modesAvailable && (
          <div className="space-y-1.5">
            <span className="text-sm leading-none font-medium">{t("addProject.modeLabel")}</span>
            <div
              role="radiogroup"
              aria-label={t("addProject.modeLabel")}
              data-testid="empty-project-mode-group"
              className="grid grid-cols-2 gap-2"
            >
              {(["coding", "general"] as const).map((mode) => (
                <label
                  key={mode}
                  data-testid={`empty-project-mode-${mode}`}
                  className={
                    emptyMode === mode
                      ? "relative flex cursor-pointer items-center justify-center rounded-[var(--r-md)] border border-[var(--fg3)] bg-[var(--sel)] px-3 py-2 text-xs font-semibold text-[var(--fg)] has-[:focus-visible]:outline-[length:var(--border-focus)] has-[:focus-visible]:outline-solid has-[:focus-visible]:outline-[var(--fg3)] has-[:disabled]:cursor-not-allowed has-[:disabled]:opacity-50"
                      : "relative flex cursor-pointer items-center justify-center rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] px-3 py-2 text-xs font-medium text-[var(--fg3)] hover:bg-[var(--hov)] has-[:focus-visible]:outline-[length:var(--border-focus)] has-[:focus-visible]:outline-solid has-[:focus-visible]:outline-[var(--fg3)] has-[:disabled]:cursor-not-allowed has-[:disabled]:opacity-50"
                  }
                >
                  <input
                    type="radio"
                    name={`${emptyNameId}-mode`}
                    checked={emptyMode === mode}
                    disabled={creating}
                    onChange={() => setEmptyMode(mode)}
                    className="sr-only"
                  />
                  {t(`addProject.mode.${mode}`)}
                </label>
              ))}
            </div>
          </div>
        )}
        <div className="space-y-1.5">
          <Label htmlFor={emptyNameId}>{t("addProject.emptyNameLabel")}</Label>
          <Input
            id={emptyNameId}
            data-testid="empty-project-name-input"
            value={emptyName}
            disabled={creating}
            onChange={(e) => {
              attemptSeqRef.current += 1;
              setEmptyName(e.target.value);
              setEmptyError(null);
              setRemediation(null);
            }}
            placeholder={t("addProject.emptyNamePlaceholder")}
          />
        </div>
        {emptyError ? (
          <div
            role="alert"
            data-testid="empty-project-error"
            data-error-code={emptyError.code}
            className="card min-w-0 space-y-2 overflow-hidden p-3.5 shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed)_28%,transparent)]"
          >
            <div className="flex min-w-0 items-start gap-2.5">
              <TriangleAlert
                className="mt-0.5 size-4 shrink-0 text-[var(--failed)]"
                aria-hidden="true"
              />
              <div className="min-w-0 flex-1 space-y-1">
                <div className="t-ui break-words font-semibold text-foreground">
                  {emptyError.title}
                </div>
                <p className="t-2xs ink3 break-words leading-relaxed">{emptyError.description}</p>
                {emptyError.existingProject ? (
                  <div className="space-y-2 pt-1">
                    <p className="t-2xs break-all font-mono text-foreground">
                      {t("addProject.existingInList", { path: emptyError.existingProject.path })}
                    </p>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid="empty-project-open-existing"
                      onClick={() => {
                        if (emptyError.existingProject) {
                          onCreated(emptyError.existingProject.id);
                        }
                      }}
                    >
                      {t("addProject.openExisting")}
                    </Button>
                  </div>
                ) : null}
              </div>
            </div>
            {emptyError.rawMessage ? (
              <details className="min-w-0 t-2xs text-muted-foreground">
                <summary className="cursor-pointer select-none">
                  {t("addProject.error.details")}
                </summary>
                <pre className="mt-1 max-h-24 max-w-full overflow-auto whitespace-pre-wrap break-all rounded bg-muted/50 p-2 font-mono">
                  {emptyError.rawMessage}
                </pre>
              </details>
            ) : null}
          </div>
        ) : null}
        <Button
          type="submit"
          className="w-full"
          disabled={blocked || !emptyValid || creating}
          data-testid="create-empty-project-submit"
        >
          {create.isPending && activeAction === "empty"
            ? t("addProject.emptyCreating")
            : t("addProject.emptySubmit")}
        </Button>
      </form>
      <div className="min-w-0 space-y-3 border-t border-border pt-4">
        <h3 className="t-2xs ink3 font-medium">{t("addProject.existingSourcesHeading")}</h3>
        <div className="grid grid-cols-2 gap-3.5">
          {(
            [
              ["clone", GitBranch, t("addProject.cloneTitle"), t("addProject.cloneDesc")],
              ["folder", FolderOpen, t("addProject.folderTitle"), t("addProject.folderDesc")],
            ] as const
          ).map(([id, Icon, title, desc]) => (
            <button
              key={id}
              type="button"
              disabled={creating}
              aria-pressed={source === id}
              onClick={() => {
                setSource(id);
                setRemediation(null);
              }}
              className="pick transition-colors hover:bg-[var(--s2)] disabled:pointer-events-none disabled:opacity-[var(--op-disabled)]"
            >
              <Icon className="ic size-5" aria-hidden="true" />
              <div className="t-ui mt-3 font-semibold text-foreground">{title}</div>
              <div className="t-2xs ink3 mt-1 leading-snug">{desc}</div>
            </button>
          ))}
        </div>
      </div>
      {source === "folder" ? (
        <FolderBrowser
          value={folder}
          onChange={(next) => {
            setFolder(next);
            setRemediation(null);
          }}
        />
      ) : (
        <Input
          value={url}
          onChange={(e) => {
            setUrl(e.target.value);
            setRemediation(null);
          }}
          placeholder="https://github.com/owner/repo"
          className="font-mono text-[length:var(--t-ui)]"
          autoFocus
        />
      )}
      {valid && (
        <div className="card flex min-w-0 items-start gap-2.5 p-3.5">
          <Info className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <p className="t-2xs ink3 min-w-0 flex-1 break-words leading-relaxed">
            {t("addProject.info")}
          </p>
        </div>
      )}
      {remediation ? (
        <div
          role="alert"
          data-testid="project-add-remediation-alert"
          data-remediation-code={remediation.code}
          className="card min-w-0 space-y-2.5 overflow-hidden p-3.5 shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed)_28%,transparent)]"
        >
          <div className="flex min-w-0 items-start gap-2.5">
            <TriangleAlert
              className="mt-0.5 size-4 shrink-0 text-[var(--failed)]"
              aria-hidden="true"
            />
            <div className="min-w-0 flex-1 space-y-1">
              <div className="t-ui break-words font-semibold text-foreground">
                {remediation.title}
              </div>
              <p className="t-2xs ink3 break-words leading-relaxed">{remediation.description}</p>
            </div>
          </div>
          {remediation.command ? (
            <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-muted/40 px-2.5 py-1.5">
              <code className="min-w-0 break-all font-mono text-xs text-foreground">
                {remediation.command}
              </code>
              <Button
                type="button"
                size="xs"
                variant="outline"
                aria-label={lang === "ko" ? "복구 명령 복사" : "Copy remediation command"}
                onClick={() =>
                  void copyWithFeedback(
                    remediation.command ?? "",
                    lang === "ko" ? "복구 명령을 복사했습니다" : "Copied remediation command",
                  )
                }
              >
                <Copy className="size-3" aria-hidden="true" />
                {t("setup.copy")}
              </Button>
            </div>
          ) : null}
          {(remediation.lockPath || remediation.envHint) && (
            <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 t-2xs ink3">
              {remediation.lockPath ? (
                <span className="min-w-0 max-w-full break-all">
                  Lock: <code className="font-mono break-all">{remediation.lockPath}</code>
                </span>
              ) : null}
              {remediation.envHint ? (
                <span className="min-w-0 max-w-full break-all">
                  Env: <code className="font-mono break-all">{remediation.envHint}</code>
                </span>
              ) : null}
            </div>
          )}
          <details
            data-testid="project-add-remediation-details"
            className="min-w-0 t-2xs text-muted-foreground"
          >
            <summary className="cursor-pointer select-none">
              {lang === "ko" ? "상세 오류 보기" : "Details"}
            </summary>
            <pre className="mt-1 max-h-24 max-w-full overflow-auto whitespace-pre-wrap break-all rounded bg-muted/50 p-2 font-mono">
              {remediation.rawMessage}
            </pre>
          </details>
        </div>
      ) : null}
      <div className="flex items-center justify-end gap-3 pb-1">
        {refreshPaused ? (
          <>
            <div role="status" className="min-w-0 space-y-1 text-sm text-muted-foreground">
              <p>{t("addProject.refreshDelayed")}</p>
              {createdPath ? (
                <p
                  data-testid="empty-project-created-path"
                  className="t-2xs ink3 break-all font-mono"
                >
                  {t("addProject.emptyCreatedPath", { path: createdPath })}
                </p>
              ) : null}
            </div>
            <Button
              variant="outline"
              disabled={disabled}
              onClick={() => {
                onCreatingChange?.(true);
                setRefreshDeadline(Date.now() + refreshWaitMs);
              }}
            >
              {t("addProject.refreshList")}
            </Button>
          </>
        ) : (
          <>
            {pendingProjectId ? (
              <div role="status" className="min-w-0 space-y-1 text-sm text-muted-foreground">
                <p>{t("addProject.waitingRefresh")}</p>
                {createdPath ? (
                  <p
                    data-testid="empty-project-created-path"
                    className="t-2xs ink3 break-all font-mono"
                  >
                    {t("addProject.emptyCreatedPath", { path: createdPath })}
                  </p>
                ) : null}
              </div>
            ) : null}
            <Button
              disabled={blocked || !valid || creating}
              data-testid="add-project-submit"
              onClick={() => {
                startAttempt(
                  source === "folder"
                    ? { type: "local", path: folder ?? "" }
                    : { type: "clone", url: url.trim() },
                );
              }}
            >
              {create.isPending && activeAction !== "empty"
                ? source === "clone"
                  ? t("addProject.cloning")
                  : t("addProject.adding")
                : resolvedSubmitLabel}
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

export function AddProjectDialog() {
  const open = useUiStore((s) => s.addProjectOpen);
  const setOpen = useUiStore((s) => s.setAddProjectOpen);
  const navigate = useNavigate();
  const { t } = useI18n();
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{t("addProject.title")}</DialogTitle>
          <DialogDescription>{t("addProject.description")}</DialogDescription>
        </DialogHeader>
        {open ? (
          <ProjectSourcePicker
            onCreated={(projectId) => {
              if (!useUiStore.getState().addProjectOpen) return;
              setOpen(false);
              // A new project's next step is a session: open its New session view.
              void navigate({ to: "/projects/$projectId/new", params: { projectId } });
            }}
          />
        ) : null}
        <DialogFooter className="hidden" />
      </DialogContent>
    </Dialog>
  );
}
