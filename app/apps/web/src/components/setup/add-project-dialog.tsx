import type { ProjectSource } from "@codeden/contracts";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Copy, FolderOpen, GitBranch, Info, SquarePen, TriangleAlert } from "lucide-react";
import { useEffect, useId, useState } from "react";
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
import { copyWithFeedback } from "@/lib/copy";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { snapshotQuery } from "@/lib/snapshot-query";
import { useUiStore } from "@/stores/ui";
import { FolderBrowser } from "./folder-browser";
import { NativeFolderField } from "./native-folder-field";

interface ProjectAddRemediation {
  code: string;
  title: string;
  description: string;
  command?: string;
  envHint?: string;
  lockPath?: string;
  rawMessage: string;
}

const EMPTY_PROJECT_ERRORS: Record<string, MessageKey> = {
  invalid_project_name: "addProject.emptyBadName",
  project_folder_exists: "addProject.emptyExists",
  project_folder_unavailable: "addProject.emptyUnavailable",
  git_not_found: "addProject.emptyNoGit",
  git_init_failed: "addProject.emptyGitFailed",
};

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
          ? "AgentFlow 실행 설정(tools.lock.json)이 없습니다"
          : "AgentFlow tools.lock.json is missing",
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
          ? "AgentFlow 상태 경로(AGENT_FLOW_STATE_ROOT)를 확인하지 못했습니다"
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
          : "Repository belongs to a different AgentFlow state root",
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
  const { lang, t } = useI18n();
  const id = useId();
  const resolvedSubmitLabel = submitLabel ?? t("addProject.submit");
  const [source, setSource] = useState<"folder" | "clone" | "empty">("folder");
  const [folder, setFolder] = useState<string | null>(null);
  const [url, setUrl] = useState("");
  const [name, setName] = useState("");
  const [nameError, setNameError] = useState<{ text: string; detail: string | null } | null>(null);
  const [isRemoteAttach, setIsRemoteAttach] = useState<boolean | null>(() =>
    platform.capabilities.folderPicker ? null : false,
  );
  const [pendingProjectId, setPendingProjectId] = useState<string | null>(null);
  const [remediation, setRemediation] = useState<ProjectAddRemediation | null>(null);

  useEffect(() => {
    if (!platform.capabilities.folderPicker) return;
    let active = true;
    void platform.remoteAttach().then((remote) => {
      if (active) setIsRemoteAttach(remote);
    });
    return () => {
      active = false;
    };
  }, []);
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
      snapshot.af?.projects.some((project) => project.id === pendingProjectId)
        ? pendingProjectId
        : null,
  });
  const create = useMutation({
    mutationFn: async (input: ProjectSource | { type: "empty"; name: string }) => {
      const { registration } =
        input.type === "empty"
          ? await client.createEmptyProject({ name: input.name })
          : await client.afOp("project-add", {
              path:
                input.type === "local"
                  ? input.path
                  : (await client.cloneProject({ url: input.url })).path,
            });
      if (!registration) throw new Error("AgentFlow did not return project registration");
      if (registration.kit.action === "blocked") {
        throw new ApiRequestError(
          409,
          "kit_upgrade_blocked",
          "Kit upgrade is blocked: unresolved runs exist",
        );
      }
      return registration;
    },
    onMutate: () => {
      setRemediation(null);
      setNameError(null);
    },
    onSuccess: ({ project, kit }) => {
      setRemediation(null);
      const name = project.path.split(/[/\\]/).filter(Boolean).at(-1) ?? project.id;
      toast.success(t("addProject.addedToast", { name }));
      toast.info(`Kit: ${kit.action}`);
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
    onError: (e) => {
      onCreatingChange?.(false);
      const classified = classifyProjectAddRemediation(e, lang);
      if (classified) {
        setRemediation(classified);
        return;
      }
      setRemediation(null);
      const code = e instanceof ApiRequestError ? e.code : "";
      const reason = EMPTY_PROJECT_ERRORS[code];
      if (reason && source === "empty") {
        setNameError({
          text: t(reason),
          detail:
            code === "project_folder_unavailable" || code === "git_init_failed" ? e.message : null,
        });
        return;
      }
      toast.error(t("addProject.addError"), { description: e.message });
    },
  });
  useEffect(() => {
    if (!pendingProjectId || refreshDeadline === null) return;
    if (projectedProjectId === pendingProjectId) {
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
  const valid =
    source === "folder"
      ? Boolean(folder)
      : source === "empty"
        ? name.trim() !== ""
        : /^((https:\/\/|git@)github\.com[:/].+\/.+|[\w.-]+\/[\w.-]+)$/.test(url.trim());

  const submit = () => {
    onCreatingChange?.(true);
    create.mutate(
      source === "folder"
        ? { type: "local", path: folder ?? "" }
        : source === "empty"
          ? { type: "empty", name: name.trim() }
          : { type: "clone", url: url.trim() },
    );
  };

  return (
    <div className="min-w-0 space-y-4">
      <div className="grid grid-cols-2 gap-3.5 sm:grid-cols-3">
        {(
          [
            [
              "folder",
              FolderOpen,
              isRemoteAttach ? t("addProject.remoteFolderTitle") : t("addProject.folderTitle"),
              isRemoteAttach ? t("addProject.remoteFolderDesc") : t("addProject.folderDesc"),
            ],
            ["clone", GitBranch, t("addProject.cloneTitle"), t("addProject.cloneDesc")],
            ["empty", SquarePen, t("addProject.emptyTitle"), t("addProject.emptyDesc")],
          ] as const
        ).map(([kind, Icon, title, desc]) => (
          <button
            key={kind}
            type="button"
            aria-pressed={source === kind}
            data-testid={`add-project-source-${kind}`}
            disabled={creating}
            onClick={() => {
              setSource(kind);
              setRemediation(null);
              setNameError(null);
            }}
            className="pick transition-colors last:col-span-2 hover:bg-[var(--s2)] sm:last:col-span-1"
          >
            <Icon className="ic size-5" aria-hidden="true" />
            <div className="t-ui mt-3 font-semibold text-foreground">{title}</div>
            <div className="t-2xs ink3 mt-1 leading-snug">{desc}</div>
          </button>
        ))}
      </div>
      {source === "folder" ? (
        isRemoteAttach ? (
          <div className="space-y-2" data-testid="remote-folder-field">
            <Input
              value={folder ?? ""}
              onChange={(e) => {
                setFolder(e.target.value.trim() || null);
                setRemediation(null);
              }}
              placeholder={t("addProject.remoteFolderPlaceholder")}
              aria-label="Remote folder path"
              data-testid="remote-folder-path-input"
              className="font-mono text-[13px]"
              autoFocus
            />
            <p className="t-2xs ink3 leading-snug">{t("addProject.remoteFolderHint")}</p>
          </div>
        ) : platform.capabilities.folderPicker ? (
          isRemoteAttach === false ? (
            <NativeFolderField
              value={folder}
              onChange={(next) => {
                setFolder(next);
                setRemediation(null);
              }}
            />
          ) : null
        ) : (
          <FolderBrowser
            value={folder}
            onChange={(next) => {
              setFolder(next);
              setRemediation(null);
            }}
          />
        )
      ) : source === "empty" ? (
        <div className="space-y-2">
          <Label htmlFor={`${id}-name`}>{t("addProject.emptyName")}</Label>
          <Input
            id={`${id}-name`}
            value={name}
            onChange={(e) => {
              setName(e.target.value);
              setRemediation(null);
              setNameError(null);
            }}
            onKeyDown={(e) => {
              if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
              e.preventDefault();
              if (valid && !creating && !disabled) submit();
            }}
            placeholder={t("addProject.emptyPlaceholder")}
            aria-invalid={nameError !== null}
            aria-describedby={`${id}-name-note`}
            data-testid="empty-project-name"
            disabled={creating}
            autoFocus
          />
          {nameError ? (
            <p id={`${id}-name-note`} role="alert" className="t-2xs text-[var(--failed)]">
              {nameError.text}
              {nameError.detail && (
                <span className="ink3 mt-1 block break-words">{nameError.detail}</span>
              )}
            </p>
          ) : (
            <p id={`${id}-name-note`} className="t-2xs ink3 leading-snug">
              {t("addProject.emptyHint")}
            </p>
          )}
        </div>
      ) : (
        <Input
          value={url}
          onChange={(e) => {
            setUrl(e.target.value);
            setRemediation(null);
          }}
          placeholder="https://github.com/owner/repo"
          className="font-mono text-[13px]"
          autoFocus
        />
      )}
      {valid && (
        <div className="card flex min-w-0 items-start gap-2.5 p-3.5">
          <Info className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <p className="t-2xs ink3 min-w-0 flex-1 break-words leading-relaxed">
            {t(source === "empty" ? "addProject.emptyInfo" : "addProject.info")}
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
                {lang === "ko" ? "복사" : "Copy"}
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
            <p role="status" className="min-w-0 text-sm text-muted-foreground">
              {t("addProject.refreshDelayed")}
            </p>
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
              <p role="status" className="text-sm text-muted-foreground">
                {t("addProject.waitingRefresh")}
              </p>
            ) : null}
            <Button
              disabled={disabled || !valid || creating}
              data-testid="add-project-submit"
              onClick={submit}
            >
              {create.isPending
                ? source === "clone"
                  ? t("addProject.cloning")
                  : source === "empty"
                    ? t("addProject.creating")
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
