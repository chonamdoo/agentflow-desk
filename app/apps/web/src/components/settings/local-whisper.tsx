import type { LocalSttModel, LocalSttStatus, WhisperModelId } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Download, Loader2, RotateCw, Trash2 } from "lucide-react";
import { useCallback, useMemo } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useApiOrigin, useClient } from "@/lib/api";
import {
  captureArchiveConnectionGuard,
  isArchiveServerIdentityCertain,
} from "@/lib/api/http-orchestration";
import { formatBytes } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { selectPolicyAccountScope } from "@/lib/permission-scope";
import { cn } from "@/lib/utils";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

export const LOCAL_STT_KEY = ["voice", "local"] as const;

function useLocalSttQueryScope() {
  const client = useClient();
  const origin = useApiOrigin();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "local");
  const draftOrigin = useConnectionStore((s) => s.draftScope?.origin ?? "");
  const hostEnvironmentId = useConnectionStore((s) => s.draftScope?.hostEnvironmentId ?? "");
  const accountScope = useConnectionStore(selectPolicyAccountScope);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const authEpoch = useComposerDraftAuthEpoch();
  const clientOrigin = client.draftIdentity?.origin;
  const usable = useConnectionStore(
    (s) =>
      s.auth !== "unauthorized" &&
      !s.hostOriginExpired &&
      !s.checkingDrafts &&
      (clientOrigin === undefined || !s.draftScope || s.draftScope.origin === clientOrigin),
  );
  const queryKey = useMemo(
    () =>
      [
        ...LOCAL_STT_KEY,
        origin,
        hostInstanceId,
        draftOrigin,
        hostEnvironmentId,
        accountScope,
        authEpoch,
        connectionPeriod,
        usable ? "active" : "revoked",
      ] as const,
    [
      accountScope,
      authEpoch,
      connectionPeriod,
      draftOrigin,
      hostEnvironmentId,
      hostInstanceId,
      origin,
      usable,
    ],
  );
  return { client, clientOrigin, queryKey, usable };
}

function captureLocalSttContext(clientOrigin: string | undefined) {
  return {
    guard: captureArchiveConnectionGuard(),
    accountScope: selectPolicyAccountScope(useConnectionStore.getState()),
    clientOrigin,
  };
}

function isLocalSttContextCurrent(ctx: ReturnType<typeof captureLocalSttContext>): boolean {
  const conn = useConnectionStore.getState();
  return (
    isArchiveServerIdentityCertain(ctx.guard) &&
    selectPolicyAccountScope(conn) === ctx.accountScope &&
    (conn.draftScope?.origin ?? null) === ctx.guard.origin &&
    (ctx.clientOrigin === undefined ||
      !conn.draftScope ||
      conn.draftScope.origin === ctx.clientOrigin)
  );
}

/**
 * Local Whisper status (§11.3). Polls while a download runs, so progress stays live in
 * Settings and in first-run setup, and keeps going if the user moves on.
 */
export function useLocalStt(enabled = true) {
  const { client, clientOrigin, queryKey, usable } = useLocalSttQueryScope();
  return useQuery({
    queryKey,
    queryFn: async () => {
      const ctx = captureLocalSttContext(clientOrigin);
      if (!isLocalSttContextCurrent(ctx)) {
        throw new Error("Connection scope changed while checking local Whisper");
      }
      const status = await client.voice.localStatus();
      if (!isLocalSttContextCurrent(ctx)) {
        throw new Error("Connection scope changed while checking local Whisper");
      }
      return status;
    },
    enabled: enabled && usable,
    retry: false,
    refetchInterval: (query) => {
      if (!usable) return false;
      const s = query.state.data;
      const busy =
        s?.runtime.state === "downloading" || s?.models.some((m) => m.state === "downloading");
      return busy ? 700 : false;
    },
  });
}

/** Download and delete, with the returned status written straight into the query. */
export function useLocalSttActions() {
  const queryClient = useQueryClient();
  const { client, clientOrigin, queryKey, usable } = useLocalSttQueryScope();
  const run = useCallback(
    async (label: string, fn: () => Promise<LocalSttStatus>) => {
      if (!usable) return;
      const ctx = captureLocalSttContext(clientOrigin);
      if (!isLocalSttContextCurrent(ctx)) return;
      try {
        const next = await fn();
        if (!isLocalSttContextCurrent(ctx)) return;
        queryClient.setQueryData(queryKey, next);
      } catch (error) {
        if (!isLocalSttContextCurrent(ctx)) return;
        toast.error(label, { description: (error as Error).message });
      }
    },
    [clientOrigin, queryClient, queryKey, usable],
  );
  return {
    download: (id: WhisperModelId) =>
      run("Couldn't start the download", () => client.voice.downloadLocalModel(id)),
    remove: (id: WhisperModelId) =>
      run("Couldn't delete the model", () => client.voice.deleteLocalModel(id)),
  };
}

export function localSttNeedsSetup(status: LocalSttStatus | undefined): boolean {
  if (!status) return false;
  const { state, totalBytes } = status.runtime;
  return !status.supported || state === "failed" || (state === "missing" && totalBytes === 0);
}

export function localSttCanRun(status: LocalSttStatus | undefined): boolean {
  return status !== undefined && !localSttNeedsSetup(status);
}

export type LocalSttStatusKey =
  | "settings.voice.localStatusUnknown"
  | "settings.voice.localStatusSetupRequired"
  | "settings.voice.localStatusInstalled"
  | "settings.voice.localStatusDownloading"
  | "settings.voice.localStatusFailed"
  | "settings.voice.localStatusMissing";

export function localSttModelStatusKey(
  status: LocalSttStatus | undefined,
  modelId: WhisperModelId,
): LocalSttStatusKey {
  if (!status) return "settings.voice.localStatusUnknown";
  if (localSttNeedsSetup(status)) return "settings.voice.localStatusSetupRequired";
  const model = status.models.find((m) => m.id === modelId);
  if (model?.state === "installed") return "settings.voice.localStatusInstalled";
  if (model?.state === "downloading") return "settings.voice.localStatusDownloading";
  if (model?.state === "failed") return "settings.voice.localStatusFailed";
  if (model?.state === "missing") return "settings.voice.localStatusMissing";
  return "settings.voice.localStatusUnknown";
}

export function isKoreanLanguage(language: string | null | undefined): boolean {
  return Boolean(language?.trim().toLowerCase().startsWith("ko"));
}

export function localSttModelIsEnglishOnly(
  status: LocalSttStatus | undefined,
  modelId: WhisperModelId,
): boolean {
  const model = status?.models.find((m) => m.id === modelId);
  return model ? model.englishOnly : modelId.endsWith(".en");
}

export function installedMultilingualModels(status: LocalSttStatus | undefined): LocalSttModel[] {
  return (status?.models ?? []).filter((m) => !m.englishOnly && m.state === "installed");
}

export function localSttProblem(status: LocalSttStatus | undefined): string | null {
  if (!status || !localSttNeedsSetup(status)) return null;
  return (
    status.unsupportedReason ??
    status.runtime.error ??
    "No whisper-cli program at the configured path"
  );
}

const percent = (received: number, total: number) =>
  total > 0 ? Math.min(100, Math.floor((received / total) * 100)) : 0;

/** One line describing where a model stands, e.g. `Downloading 42% of 57.0 MB`. */
export function modelStatusText(status: LocalSttStatus, model: LocalSttModel): string {
  const problem = localSttProblem(status);
  if (problem) return problem;
  if (model.state === "downloading") {
    if (status.runtime.state === "downloading") {
      return `Downloading the Whisper runtime… ${percent(status.runtime.receivedBytes, status.runtime.totalBytes)}%`;
    }
    return `Downloading ${percent(model.receivedBytes, model.totalBytes)}% of ${formatBytes(model.totalBytes)}`;
  }
  if (model.state === "installed") {
    const onDisk = (model.sizeOnDisk ?? 0) + (status.runtime.sizeOnDisk ?? 0);
    return `Installed · ${formatBytes(onDisk)} on disk`;
  }
  if (model.state === "failed") return model.error ?? "The download failed";
  const runtime = status.runtime.state === "installed" ? 0 : status.runtime.totalBytes;
  const resume =
    model.receivedBytes > 0 ? ` (${percent(model.receivedBytes, model.totalBytes)}% done)` : "";
  return `Not downloaded · ${formatBytes(model.totalBytes + runtime)} download${resume}`;
}

/** The model picker: name, download size, speed and accuracy hint, and whether it is on disk. */
export function WhisperModelSelect({
  status,
  value,
  onChange,
  className,
}: {
  status: LocalSttStatus | undefined;
  value: WhisperModelId;
  onChange: (id: WhisperModelId) => void;
  className?: string;
}) {
  const current = status?.models.find((m) => m.id === value);
  return (
    <Select value={value} onValueChange={(v) => onChange(v as WhisperModelId)}>
      <SelectTrigger size="sm" className={cn("w-60", className)} aria-label="Whisper model">
        <SelectValue>
          {current ? `${current.label} · ${formatBytes(current.totalBytes)}` : value}
        </SelectValue>
      </SelectTrigger>
      <SelectContent>
        {(status?.models ?? []).map((m) => (
          <SelectItem key={m.id} value={m.id}>
            <span className="flex w-full items-center gap-2">
              <span>{m.label}</span>
              <span className="text-2xs text-muted-foreground">
                {formatBytes(m.totalBytes)} · {m.hint}
                {m.recommended ? " · recommended" : ""}
              </span>
              {m.state === "installed" && <Check className="ml-auto size-3 text-status-done" />}
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

/** Status line, progress bar and the Download / Retry / Cancel / Delete action for a model. */
export function WhisperModelStatus({
  status,
  modelId,
}: {
  status: LocalSttStatus | undefined;
  modelId: WhisperModelId;
}) {
  const { t } = useI18n();
  const actions = useLocalSttActions();
  const model = status?.models.find((m) => m.id === modelId);
  if (!status || !model) {
    return <div className="text-2xs text-muted-foreground">Checking local Whisper…</div>;
  }
  const canRun = localSttCanRun(status);
  const downloading = model.state === "downloading";
  const progress =
    status.runtime.state === "downloading"
      ? percent(status.runtime.receivedBytes, status.runtime.totalBytes)
      : percent(model.receivedBytes, model.totalBytes);
  return (
    <div className="flex min-w-0 items-center gap-3" data-testid="whisper-model-status">
      <div className="min-w-0 flex-1">
        <div
          className={cn(
            "truncate text-2xs",
            model.state === "failed" || !canRun
              ? "text-status-failed/90"
              : model.state === "installed"
                ? "text-status-done"
                : "text-muted-foreground",
          )}
          title={modelStatusText(status, model)}
        >
          {modelStatusText(status, model)}
        </div>
        {downloading && (
          <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-muted">
            <div
              className="h-full rounded-full bg-primary transition-[width] duration-500"
              style={{ width: `${progress}%` }}
            />
          </div>
        )}
      </div>
      {canRun && model.state === "missing" && (
        <Button size="sm" variant="outline" onClick={() => void actions.download(model.id)}>
          <Download /> {model.receivedBytes > 0 ? "Resume" : "Download"}
        </Button>
      )}
      {canRun && model.state === "failed" && (
        <Button size="sm" variant="outline" onClick={() => void actions.download(model.id)}>
          <RotateCw /> {t("update.retry")}
        </Button>
      )}
      {downloading && (
        <Button size="sm" variant="ghost" onClick={() => void actions.remove(model.id)}>
          <Loader2 className="animate-spin" /> {t("ambient.cancel")}
        </Button>
      )}
      {model.state === "installed" && (
        <Button
          size="sm"
          variant="ghost"
          className="text-muted-foreground"
          aria-label={t("localWhisper.deleteModel", { label: model.label })}
          onClick={() => void actions.remove(model.id)}
        >
          <Trash2 /> {t("common.delete")}
        </Button>
      )}
    </div>
  );
}
