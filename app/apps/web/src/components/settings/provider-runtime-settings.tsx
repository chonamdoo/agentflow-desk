import type { Project } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Plus, RotateCcw, Trash2 } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ApiRequestError } from "@/lib/api/http";
import { providerAccountsKey } from "@/lib/api/provider-accounts-api";
import {
  providerRuntimeSettingsKey,
  type RuntimeProviderEntry,
  type RuntimeSettingsMutationPayload,
  type RuntimeValidationIssue,
  useProviderRuntimeSettings,
  useResetProviderRuntimeSettings,
  useSaveProviderRuntimeSettings,
  useValidateProviderRuntimeSettings,
} from "@/lib/api/provider-runtime-settings-api";
import { useOptionalSnapshotData } from "@/lib/queries";
import { SettingRow, SettingsSection } from "./settings-ui";

interface DraftState {
  command: string;
  configDir: string;
  argsText: string;
  env: Array<[string, string]>;
  unsetEnv: string[];
  accountDirs: Record<string, string>;
}

const SECRET_HINT_RE = /(KEY|SECRET|TOKEN|PASSWORD|PASSWD|CREDENTIAL|PRIVATE|COOKIE|AUTH)/i;
const ENV_KEY_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;

function hostKindLabel(hostKind: string): string {
  if (hostKind === "local_mac") return "로컬 Mac";
  if (hostKind === "cloud_vm") return "클라우드 실행 기기";
  return "로컬 호스트";
}

function buildDraftFromProvider(entry: RuntimeProviderEntry, isProjectScope: boolean): DraftState {
  const source = isProjectScope ? entry.projectOverride : entry.global;
  const accountDirs: Record<string, string> = {};
  for (const acc of entry.accounts) {
    if (acc.profileIsolation === "isolated_dir") {
      accountDirs[acc.id] = acc.profileDir ?? "";
    }
  }
  return {
    command: source?.command ?? "",
    configDir: source?.configDir ?? "",
    argsText: (source?.args ?? []).join(" "),
    env: Object.entries(source?.env ?? {}).sort(([a], [b]) => a.localeCompare(b)),
    unsetEnv: [...(source?.unsetEnv ?? [])].sort((a, b) => a.localeCompare(b)),
    accountDirs,
  };
}

function splitArgsTokens(raw: string): string[] {
  const trimmed = raw.trim();
  if (!trimmed) return [];
  return trimmed.split(/\s+/).filter((token) => token.length > 0);
}

function toPayload(
  entry: RuntimeProviderEntry,
  draft: DraftState,
  baseline: DraftState,
  projectId: string | null,
  hostKind: string,
  hostId: string,
): RuntimeSettingsMutationPayload {
  const env: Record<string, string> = {};
  for (const [k, v] of draft.env) {
    const cleanKey = k.trim();
    if (cleanKey.length > 0) env[cleanKey] = v;
  }
  const accountDirs: Record<string, string> = {};
  for (const acc of entry.accounts) {
    if (acc.profileIsolation !== "isolated_dir") continue;
    const nextDir = (draft.accountDirs[acc.id] ?? "").trim();
    const prevDir = (baseline.accountDirs[acc.id] ?? "").trim();
    if (nextDir !== prevDir) {
      accountDirs[acc.id] = nextDir;
    }
  }
  return {
    providerId: entry.providerId,
    projectId,
    hostKind,
    hostId,
    command: draft.command.trim() || null,
    configDir: draft.configDir.trim() || null,
    args: splitArgsTokens(draft.argsText),
    env,
    unsetEnv: projectId ? draft.unsetEnv : [],
    accountDirs,
  };
}

export function ProviderRuntimeSettings() {
  const queryClient = useQueryClient();
  const projects = useOptionalSnapshotData((s) => s.projects, [] as Project[]);
  const activeProjects = useMemo(() => projects.filter((p) => !p.archivedAt), [projects]);

  const [selectedProjectId, setSelectedProjectId] = useState<string>("");
  const projectId = selectedProjectId.length > 0 ? selectedProjectId : null;
  const { data, isLoading, isError } = useProviderRuntimeSettings(projectId);
  const saveMutation = useSaveProviderRuntimeSettings();
  const resetMutation = useResetProviderRuntimeSettings();
  const validateMutation = useValidateProviderRuntimeSettings();

  const [selectedProviderId, setSelectedProviderId] = useState<string>("");
  const activeProvider = useMemo<RuntimeProviderEntry | undefined>(() => {
    const list = data?.providers ?? [];
    return list.find((p) => p.providerId === selectedProviderId) ?? list[0];
  }, [data?.providers, selectedProviderId]);

  const [selectedAccountId, setSelectedAccountId] = useState<string>("");
  const [draft, setDraft] = useState<DraftState>({
    command: "",
    configDir: "",
    argsText: "",
    env: [],
    unsetEnv: [],
    accountDirs: {},
  });
  const [baselineKey, setBaselineKey] = useState<string>("");
  const [savedMessage, setSavedMessage] = useState<string | null>(null);
  const [issues, setIssues] = useState<RuntimeValidationIssue[]>([]);
  const [addingEnv, setAddingEnv] = useState(false);
  const [envKey, setEnvKey] = useState("");
  const [envValue, setEnvValue] = useState("");
  const validationSeqRef = useRef(0);
  const validationTimerRef = useRef<number | null>(null);

  const serverBaseline = useMemo(() => {
    if (!activeProvider) return null;
    return buildDraftFromProvider(activeProvider, projectId !== null);
  }, [activeProvider, projectId]);

  const currentScopeKey = activeProvider
    ? `${projectId ?? "__global__"}:${activeProvider.providerId}`
    : "";

  if (activeProvider && serverBaseline && currentScopeKey !== baselineKey) {
    setBaselineKey(currentScopeKey);
    setDraft(serverBaseline);
    setIssues([]);
    setSavedMessage(null);
    setAddingEnv(false);
    setEnvKey("");
    setEnvValue("");
    const nextAccountId = activeProvider.accounts.some((acc) => acc.id === selectedAccountId)
      ? selectedAccountId
      : (activeProvider.accounts[0]?.id ?? "");
    if (nextAccountId !== selectedAccountId) {
      setSelectedAccountId(nextAccountId);
    }
  }

  const activeAccount = useMemo(
    () =>
      activeProvider?.accounts.find((acc) => acc.id === selectedAccountId) ??
      activeProvider?.accounts[0],
    [activeProvider, selectedAccountId],
  );

  const dirty = useMemo(() => {
    if (!serverBaseline) return false;
    return JSON.stringify(draft) !== JSON.stringify(serverBaseline);
  }, [draft, serverBaseline]);

  const inheritedGlobalEnvEntries = useMemo(() => {
    if (!activeProvider || projectId === null) return [];
    const localKeys = new Set(draft.env.map(([k]) => k));
    return Object.entries(activeProvider.global.env ?? {})
      .filter(([k]) => !localKeys.has(k))
      .sort(([a], [b]) => a.localeCompare(b));
  }, [activeProvider, draft.env, projectId]);

  const envKeyTrimmed = envKey.trim();
  const envIsReserved = useMemo(() => {
    if (!envKeyTrimmed || !activeProvider || !data) return false;
    const upper = envKeyTrimmed.toUpperCase();
    return (
      data.reservedEnvPrefixes.some((prefix) => upper.startsWith(prefix)) ||
      activeProvider.reservedEnvVars.includes(upper)
    );
  }, [activeProvider, data, envKeyTrimmed]);
  const envIsSecretLike = envKeyTrimmed.length > 0 && SECRET_HINT_RE.test(envKeyTrimmed);
  const envIsDuplicate =
    envKeyTrimmed.length > 0 &&
    draft.env.some(([k]) => k.toUpperCase() === envKeyTrimmed.toUpperCase());

  const validateNow = validateMutation.mutateAsync;

  const scheduleValidation = (nextDraft: DraftState) => {
    if (validationTimerRef.current !== null) {
      window.clearTimeout(validationTimerRef.current);
      validationTimerRef.current = null;
    }
    if (!activeProvider || !data || !serverBaseline) return;
    if (JSON.stringify(nextDraft) === JSON.stringify(serverBaseline)) {
      setIssues([]);
      return;
    }
    const seq = ++validationSeqRef.current;
    validationTimerRef.current = window.setTimeout(() => {
      validationTimerRef.current = null;
      const payload = toPayload(
        activeProvider,
        nextDraft,
        serverBaseline,
        projectId,
        data.host.hostKind,
        data.host.hostId,
      );
      void validateNow(payload)
        .then((res) => {
          if (validationSeqRef.current !== seq) return;
          setIssues(res.issues);
        })
        .catch(() => {
          if (validationSeqRef.current !== seq) return;
        });
    }, 220);
  };

  const updateDraft = (patch: Partial<DraftState>) => {
    const nextDraft = { ...draft, ...patch };
    setDraft(nextDraft);
    setSavedMessage(null);
    scheduleValidation(nextDraft);
  };

  const handleAddEnv = () => {
    if (!ENV_KEY_RE.test(envKeyTrimmed) || envIsReserved || envIsSecretLike || envIsDuplicate) {
      return;
    }
    updateDraft({
      env: [...draft.env, [envKeyTrimmed, envValue]],
      unsetEnv: draft.unsetEnv.filter((key) => key !== envKeyTrimmed),
    });
    setEnvKey("");
    setEnvValue("");
    setAddingEnv(false);
  };

  const handleSave = async () => {
    if (!activeProvider || !data || !serverBaseline || addingEnv || issues.length > 0) return;
    const payload = toPayload(
      activeProvider,
      draft,
      serverBaseline,
      projectId,
      data.host.hostKind,
      data.host.hostId,
    );
    try {
      const check = await validateNow(payload);
      setIssues(check.issues);
      if (!check.valid) return;

      const result = await saveMutation.mutateAsync(payload);
      const nextDraft = buildDraftFromProvider(result.provider, projectId !== null);
      setDraft(nextDraft);
      setIssues([]);
      setSavedMessage("저장했습니다.");
      toast.success("실행 설정을 저장했습니다.");
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: providerRuntimeSettingsKey(projectId) }),
        queryClient.invalidateQueries({ queryKey: providerAccountsKey }),
      ]);
    } catch (err) {
      const message =
        err instanceof ApiRequestError ? err.message : "실행 설정을 저장하지 못했습니다.";
      toast.error(message);
    }
  };

  const handleReset = async () => {
    if (!activeProvider || !data) return;
    try {
      const res = await resetMutation.mutateAsync({
        providerId: activeProvider.providerId,
        projectId,
        hostKind: data.host.hostKind,
        hostId: data.host.hostId,
      });
      setDraft(buildDraftFromProvider(res.provider, projectId !== null));
      setIssues([]);
      setAddingEnv(false);
      setEnvKey("");
      setEnvValue("");
      setSavedMessage("기본값으로 복원했습니다.");
    } catch (err) {
      const message =
        err instanceof ApiRequestError ? err.message : "기본값으로 복원하지 못했습니다.";
      toast.error(message);
    }
  };

  const issuesFor = (field: string) => issues.filter((item) => item.field === field);
  const accountIssues = issues.filter(
    (item) => item.field === "accountDirs" || item.field === "profileDir",
  );
  const busy = saveMutation.isPending || resetMutation.isPending;

  if (isLoading) {
    return (
      <SettingsSection rows title="실행 설정" testId="provider-runtime-settings-loading">
        <p className="px-[var(--s4u)] py-[var(--s3u)] text-xs text-muted-foreground">
          실행 설정을 불러오는 중입니다.
        </p>
      </SettingsSection>
    );
  }

  if (isError || !data || !activeProvider) {
    return (
      <SettingsSection rows title="실행 설정" testId="provider-runtime-settings-error">
        <p className="px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--failed)]">
          실행 설정을 불러오지 못했습니다. 소유자 권한과 서버 연결을 확인하세요.
        </p>
      </SettingsSection>
    );
  }

  const commandPlaceholder =
    projectId && activeProvider.global.command
      ? `전역 상속: ${activeProvider.global.command}`
      : activeProvider.defaultBinaryName;
  const configPlaceholder =
    projectId && activeProvider.global.configDir
      ? `전역 상속: ${activeProvider.global.configDir}`
      : (activeProvider.defaultConfigDir ?? "지원 안 함");
  const argsPlaceholder = !activeProvider.capabilities.argsSupported
    ? "지원 안 함"
    : projectId && activeProvider.global.args.length > 0
      ? `전역 상속: ${activeProvider.global.args.join(" ")}`
      : "선택 사항";

  return (
    <div className="space-y-[var(--s4u)]" data-testid="provider-runtime-settings">
      <SettingsSection rows title="적용 범위" testId="provider-runtime-scope">
        <SettingRow
          label="실행 기기"
          help={`서버 ID: ${data.host.hostId}${data.host.supportsLocalPaths ? "" : " · 클라우드 경로 제한 적용"}`}
        >
          <Badge data-testid="runtime-host-badge">{hostKindLabel(data.host.hostKind)}</Badge>
        </SettingRow>
        <SettingRow label="프로바이더">
          <select
            aria-label="실행 설정 프로바이더"
            data-testid="runtime-provider-select"
            value={activeProvider.providerId}
            onChange={(e) => setSelectedProviderId(e.target.value)}
            className="h-8 rounded-md border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] text-xs text-[var(--fg)]"
          >
            {data.providers.map((entry) => (
              <option key={entry.providerId} value={entry.providerId}>
                {entry.displayName}
              </option>
            ))}
          </select>
        </SettingRow>
        <SettingRow
          label="적용 프로젝트"
          help={
            projectId === null
              ? "코딩 대화 전체에 적용되는 기본값입니다."
              : "선택한 프로젝트의 코딩 대화에만 덮어씁니다. 비운 항목은 전역 값을 따릅니다."
          }
        >
          <select
            aria-label="실행 설정 적용 프로젝트"
            data-testid="runtime-project-select"
            value={selectedProjectId}
            onChange={(e) => setSelectedProjectId(e.target.value)}
            className="h-8 rounded-md border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] text-xs text-[var(--fg)]"
          >
            <option value="">전체 프로젝트</option>
            {activeProjects.map((project) => (
              <option key={project.id} value={project.id}>
                {project.name}
              </option>
            ))}
          </select>
        </SettingRow>
      </SettingsSection>

      <SettingsSection rows title="프로바이더 기본값" testId="provider-runtime-defaults">
        <SettingRow
          label="실행 명령"
          help={
            issuesFor("command")[0]?.message ??
            `비워 두면 ${projectId && activeProvider.global.command ? `전역 값(${activeProvider.global.command})` : `기본 명령(${activeProvider.defaultBinaryName})`}을 사용합니다.`
          }
        >
          <Input
            aria-label="실행 명령"
            data-testid="runtime-command-input"
            spellCheck={false}
            autoComplete="off"
            value={draft.command}
            placeholder={commandPlaceholder}
            disabled={!activeProvider.capabilities.commandSupported}
            onChange={(e) => updateDraft({ command: e.target.value })}
            className="w-full max-w-xs font-mono text-xs"
          />
        </SettingRow>

        <SettingRow
          label="설정 폴더"
          help={
            !activeProvider.capabilities.configDirSupported
              ? (activeProvider.configDirNote ??
                "이 프로바이더는 별도 설정 폴더를 지원하지 않습니다.")
              : (issuesFor("configDir")[0]?.message ??
                `비워 두면 ${projectId && activeProvider.global.configDir ? `전역 값(${activeProvider.global.configDir})` : `기본 폴더(${activeProvider.defaultConfigDir ?? "~/"})`}을 사용합니다.`)
          }
        >
          <Input
            aria-label="설정 폴더"
            data-testid="runtime-config-dir-input"
            spellCheck={false}
            autoComplete="off"
            value={draft.configDir}
            placeholder={configPlaceholder}
            disabled={!activeProvider.capabilities.configDirSupported}
            onChange={(e) => updateDraft({ configDir: e.target.value })}
            className="w-full max-w-xs font-mono text-xs"
          />
        </SettingRow>

        <SettingRow
          label="실행 인수"
          help={
            !activeProvider.capabilities.argsSupported
              ? (activeProvider.argsNote ?? "이 프로바이더는 추가 실행 인수를 지원하지 않습니다.")
              : (issuesFor("args")[0]?.message ??
                "허용된 일반 인수만 입력할 수 있습니다. 권한·경로·비밀 값은 차단됩니다.")
          }
        >
          <Input
            aria-label="실행 인수"
            data-testid="runtime-args-input"
            spellCheck={false}
            autoComplete="off"
            value={draft.argsText}
            placeholder={argsPlaceholder}
            disabled={!activeProvider.capabilities.argsSupported}
            onChange={(e) => updateDraft({ argsText: e.target.value })}
            className="w-full max-w-xs font-mono text-xs"
          />
        </SettingRow>

        <SettingRow
          label="환경 변수"
          help="예약 변수와 비밀 값은 일반 실행 설정에 저장할 수 없습니다. 인증 키는 시크릿 보관함(Vault)에서 관리하세요."
        >
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid="runtime-env-add-btn"
            disabled={addingEnv || !activeProvider.capabilities.envVarsSupported}
            onClick={() => setAddingEnv(true)}
          >
            <Plus className="mr-[var(--s1u)] size-[var(--sz-icon-sm)]" />
            변수 추가
          </Button>
        </SettingRow>

        {inheritedGlobalEnvEntries.map(([key, value]) => {
          const isUnset = draft.unsetEnv.includes(key);
          return (
            <SettingRow
              key={`global-${key}`}
              label={key}
              help={isUnset ? "이 프로젝트에서 상속 해제됨" : "전역 설정에서 상속"}
            >
              <div className="flex items-center gap-[var(--s2u)]">
                {!isUnset && (
                  <code className="rounded border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s1u)] font-mono text-xs text-muted-foreground">
                    {value}
                  </code>
                )}
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  data-testid={`runtime-env-inherit-toggle-${key}`}
                  onClick={() =>
                    updateDraft({
                      unsetEnv: isUnset
                        ? draft.unsetEnv.filter((item) => item !== key)
                        : [...draft.unsetEnv, key].sort((a, b) => a.localeCompare(b)),
                    })
                  }
                >
                  {isUnset ? "상속 복원" : "상속 해제"}
                </Button>
              </div>
            </SettingRow>
          );
        })}

        {draft.env.map(([key, value]) => (
          <SettingRow key={key} label={key}>
            <div className="flex items-center gap-[var(--s2u)]">
              <code className="rounded border border-[var(--line)] bg-[var(--s2)] px-[var(--s2u)] py-[var(--s1u)] font-mono text-xs text-[var(--fg2)]">
                {value}
              </code>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                aria-label={`${key} 삭제`}
                onClick={() =>
                  updateDraft({ env: draft.env.filter(([itemKey]) => itemKey !== key) })
                }
              >
                <Trash2 className="size-[var(--sz-icon-sm)]" />
              </Button>
            </div>
          </SettingRow>
        ))}

        {addingEnv && (
          <div
            className="space-y-[var(--s2u)] px-[var(--s4u)] py-[var(--s3u)]"
            data-testid="runtime-env-form"
          >
            <div className="flex flex-wrap gap-[var(--s2u)]">
              <Input
                aria-label="변수 이름"
                data-testid="runtime-env-key-input"
                placeholder="변수 이름"
                value={envKey}
                onChange={(e) => setEnvKey(e.target.value)}
                className="min-w-40 flex-1 font-mono text-xs"
              />
              {!envIsSecretLike && (
                <Input
                  aria-label="환경 변수 값"
                  data-testid="runtime-env-value-input"
                  placeholder="일반 설정 값 · 비밀 값 입력 금지"
                  value={envValue}
                  onChange={(e) => setEnvValue(e.target.value)}
                  className="min-w-40 flex-1 font-mono text-xs"
                />
              )}
            </div>
            {(envIsReserved || envIsDuplicate || envIsSecretLike) && (
              <p
                className="flex items-center gap-[var(--s1_5u)] text-xs text-[var(--failed)]"
                data-testid="runtime-env-warning"
              >
                <AlertTriangle className="size-[var(--sz-icon-sm)] shrink-0" />
                {envIsDuplicate
                  ? "이미 추가한 변수입니다."
                  : envIsReserved
                    ? "시스템이나 서버가 관리하는 예약 변수는 덮어쓸 수 없습니다."
                    : "비밀 값으로 보이는 변수는 시크릿 보관함(Vault)에서 연결하세요."}
              </p>
            )}
            <div className="flex justify-end gap-[var(--s2u)]">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={() => {
                  setAddingEnv(false);
                  setEnvKey("");
                  setEnvValue("");
                }}
              >
                취소
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                data-testid="runtime-env-confirm-btn"
                disabled={
                  !ENV_KEY_RE.test(envKeyTrimmed) ||
                  envIsReserved ||
                  envIsDuplicate ||
                  envIsSecretLike
                }
                onClick={handleAddEnv}
              >
                추가
              </Button>
            </div>
          </div>
        )}

        {issuesFor("env").map((item) => (
          <p
            key={`${item.code}-${item.key ?? item.message}`}
            className="px-[var(--s4u)] py-[var(--s2u)] text-xs text-[var(--failed)]"
          >
            {item.key ? `${item.key}: ` : ""}
            {item.message}
          </p>
        ))}

        <div className="flex justify-end px-[var(--s4u)] py-[var(--s2_5u)]">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-testid="runtime-reset-btn"
            disabled={busy}
            onClick={() => void handleReset()}
          >
            <RotateCcw className="mr-[var(--s1u)] size-[var(--sz-icon-sm)]" />
            기본값 복원
          </Button>
        </div>
      </SettingsSection>

      <SettingsSection rows title="계정별 로그인과 세션" testId="provider-runtime-accounts">
        {!activeProvider.capabilities.profileDirSupported ? (
          <p className="px-[var(--s4u)] py-[var(--s3u)] text-xs text-muted-foreground">
            이 프로바이더는 계정별 폴더 분리를 지원하지 않습니다.
          </p>
        ) : activeProvider.accounts.length === 0 ? (
          <p className="px-[var(--s4u)] py-[var(--s3u)] text-xs text-muted-foreground">
            로그인된 계정이 추가되면 계정별 폴더를 확인할 수 있습니다.
          </p>
        ) : (
          <>
            <SettingRow label="실행 계정">
              <select
                aria-label="실행 계정 선택"
                data-testid="runtime-account-select"
                value={activeAccount?.id ?? ""}
                onChange={(e) => setSelectedAccountId(e.target.value)}
                className="h-8 rounded-md border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] text-xs text-[var(--fg)]"
              >
                {activeProvider.accounts.map((acc) => (
                  <option key={acc.id} value={acc.id}>
                    {acc.displayName}
                  </option>
                ))}
              </select>
            </SettingRow>
            {activeAccount && (
              <SettingRow
                label="계정 폴더"
                help={
                  accountIssues[0]?.message ??
                  (activeAccount.profileIsolation !== "isolated_dir"
                    ? "격리 폴더 계정만 계정 폴더를 바꿀 수 있습니다."
                    : activeAccount.exactProfileDirRequired
                      ? `이 프로바이더의 계정 폴더는 ${activeAccount.defaultProfileDir} 경로로 고정됩니다.`
                      : `비워 두면 전용 폴더(${activeAccount.defaultProfileDir})를 사용합니다.`)
                }
              >
                <Input
                  aria-label="계정 폴더"
                  data-testid="runtime-account-dir-input"
                  spellCheck={false}
                  autoComplete="off"
                  value={
                    activeAccount.profileIsolation === "isolated_dir"
                      ? (draft.accountDirs[activeAccount.id] ?? "")
                      : ""
                  }
                  placeholder={
                    activeAccount.profileIsolation === "isolated_dir"
                      ? activeAccount.defaultProfileDir
                      : "지원 안 함"
                  }
                  disabled={
                    activeAccount.profileIsolation !== "isolated_dir" ||
                    activeAccount.exactProfileDirRequired
                  }
                  onChange={(e) =>
                    updateDraft({
                      accountDirs: {
                        ...draft.accountDirs,
                        [activeAccount.id]: e.target.value,
                      },
                    })
                  }
                  className="w-full max-w-xs font-mono text-xs"
                />
              </SettingRow>
            )}
          </>
        )}
      </SettingsSection>

      <div
        className="flex flex-wrap items-center gap-[var(--s2u)] px-[var(--s2u)]"
        data-testid="runtime-save-bar"
      >
        <p
          role="status"
          className={`text-xs ${issues.length > 0 ? "text-[var(--failed)]" : savedMessage ? "text-[var(--done)]" : "text-muted-foreground"}`}
          data-testid="runtime-save-status"
        >
          {issues.length > 0
            ? "경로 또는 환경 변수 오류를 확인하세요."
            : (savedMessage ?? (dirty ? "저장 전 변경 사항" : "변경 사항 없음"))}
        </p>
        <span className="flex-1" />
        {dirty && serverBaseline && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={busy}
            onClick={() => {
              if (validationTimerRef.current !== null) {
                window.clearTimeout(validationTimerRef.current);
                validationTimerRef.current = null;
              }
              setDraft(serverBaseline);
              setIssues([]);
              setAddingEnv(false);
              setEnvKey("");
              setEnvValue("");
            }}
          >
            취소
          </Button>
        )}
        <Button
          type="button"
          size="sm"
          data-testid="runtime-save-btn"
          disabled={busy || addingEnv || !dirty || issues.length > 0}
          onClick={() => void handleSave()}
        >
          저장
        </Button>
      </div>
    </div>
  );
}
