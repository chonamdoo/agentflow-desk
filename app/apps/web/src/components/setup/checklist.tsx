import type { BrokenExecutableCode, SetupCheck, SetupStatus } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { ChevronRight } from "lucide-react";
import { Fragment, useId, useRef, useState } from "react";
import { toast } from "sonner";
import {
  NaraCommand,
  NaraItem,
  NaraList,
  NaraMark,
  type NaraMarkState,
  NaraNote,
} from "@/components/nara";
import { Button, Chip } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import { copyWithFeedback } from "@/lib/copy";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { setupKey, useSetupStatus, useSnapshotData } from "@/lib/queries";
import { isNeutralSetupCheck } from "@/lib/setup-compat";
import { useConnectionStore } from "@/stores/connection";
import { ClaudeSupportRow } from "./claude-support";
import { SetupFixDialog } from "./fix-dialog";
import { ProviderCliUpdateRow } from "./provider-cli-update-row";

type ToolStatus =
  | "ready"
  | "disabled"
  | "deferred"
  | "profile_login"
  | "login"
  | "check"
  | "failed"
  | "broken"
  | "missing"
  | "unknown"
  | "checking";

const STATUS_VIEW: Record<
  ToolStatus,
  {
    label?: MessageKey;
    koText?: string;
    enText?: string;
    mark: NaraMarkState;
    tone?: "warning" | "failed";
  }
> = {
  ready: { label: "setup.status.ready", mark: "checked" },
  disabled: { koText: "꺼짐", enText: "Off", mark: "empty" },
  deferred: { label: "setup.verifyOnSessionStart", mark: "empty" },
  profile_login: {
    koText: "전용 프로필 미인증",
    enText: "Profile sign-in required",
    mark: "warning",
    tone: "warning",
  },
  login: { label: "setup.status.login", mark: "warning", tone: "warning" },
  check: { label: "setup.status.check", mark: "warning", tone: "warning" },
  failed: { label: "setup.status.failed", mark: "failed", tone: "failed" },
  broken: { label: "setup.status.broken", mark: "failed", tone: "failed" },
  missing: { label: "setup.status.missing", mark: "empty" },
  unknown: { label: "setup.statusUnknown", mark: "empty" },
  checking: { label: "setup.checking", mark: "busy" },
};

const PENDING_TOOLS: { id: string; label: string }[] = [
  { id: "gh", label: "GitHub CLI" },
  { id: "git", label: "git" },
  { id: "node", label: "Node.js" },
];

function toolStatus(
  check: SetupCheck | undefined,
  unavailable: boolean,
  opts: { readonly disabled?: boolean; readonly isolatedNeedsLogin?: boolean } = {},
): ToolStatus {
  if (unavailable) return "unknown";
  if (opts.disabled) return "disabled";
  if (!check) return "checking";
  if (isBrokenInstall(check)) return "broken";
  if (!check.installed) return "missing";
  if (opts.isolatedNeedsLogin) return "profile_login";
  if (check.state === "ok") return "ready";
  if (isNeutralSetupCheck(check)) return "deferred";
  if (check.fix?.kind === "login") return "login";
  return check.state === "error" ? "failed" : "check";
}

function actionLabel(status: ToolStatus, hasMore: boolean): MessageKey | null {
  if (!hasMore || status === "disabled") return null;
  if (status === "login" || status === "profile_login") return "setup.fix.login";
  if (status === "broken") return "setup.fix.reinstall";
  if (status === "missing") return "setup.fix.install";
  return "setup.more";
}

const BROKEN_CODE_LABEL: Record<BrokenExecutableCode, MessageKey> = {
  dangling_link: "setup.brokenCode.dangling_link",
  not_executable: "setup.brokenCode.not_executable",
  shim_target_missing: "setup.brokenCode.shim_target_missing",
  unknown: "setup.brokenCode.unknown",
};

function brokenCopies(check: SetupCheck | undefined): NonNullable<SetupCheck["broken"]> {
  return check?.broken ?? [];
}

function isBrokenInstall(check: SetupCheck | undefined): boolean {
  return Boolean(check && !check.installed && brokenCopies(check).length > 0);
}

function CheckDetails({ check }: { check: SetupCheck }) {
  const { t } = useI18n();
  const broken = brokenCopies(check);
  if (broken.length === 0 && !check.detail) return null;
  return (
    <div className="t-2xs min-w-0 text-muted-foreground" data-testid="check-details">
      {broken.length > 0 && (
        <>
          <p className="break-words" data-testid="check-broken-guide">
            {t(check.installed ? "setup.brokenShadowedGuide" : "setup.brokenGuide")}
          </p>
          <ul className="mt-1 space-y-1" data-testid="check-broken-list">
            {broken.map((b) => {
              const code = b.code ?? "unknown";
              return (
                <li key={b.path} className="min-w-0 break-words" data-code={code}>
                  <Chip className="t-3xs mr-1 px-2 py-0 font-normal">
                    {t(BROKEN_CODE_LABEL[code])}
                  </Chip>
                  <code className="font-mono break-all">{b.path}</code> {b.reason}
                  {b.target ? (
                    <>
                      : <code className="font-mono break-all">{b.target}</code>
                    </>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </>
      )}
      {check.detail && (
        <pre className="mt-1 max-h-32 overflow-auto rounded bg-muted/50 p-2 font-mono break-all whitespace-pre-wrap">
          {check.detail}
        </pre>
      )}
    </div>
  );
}

const STATUS_ORDER = Object.keys(STATUS_VIEW);

function sortRows<T extends { id: string; check?: SetupCheck }>(
  rows: readonly T[],
  registeredIds: readonly string[],
  unavailable: boolean,
  disabledIds: ReadonlySet<string>,
  isolatedNeedsLoginIds: ReadonlySet<string>,
): T[] {
  const rank = ({ id, check }: T) => {
    const index = registeredIds.indexOf(id);
    if (index < 0) return STATUS_ORDER.length * registeredIds.length;
    const st = toolStatus(check, unavailable, {
      disabled: disabledIds.has(id),
      isolatedNeedsLogin: isolatedNeedsLoginIds.has(id),
    });
    return STATUS_ORDER.indexOf(st) * registeredIds.length + index;
  };
  return [...rows].sort((a, b) => rank(a) - rank(b));
}

export { useSetupStatus };

export function SetupChecklist() {
  const client = useClient();
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const queryClient = useQueryClient();
  const [fixing, setFixing] = useState<SetupCheck | null>(null);
  const [rechecking, setRechecking] = useState(false);
  const recheckSeqRef = useRef(0);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const hostScopeKey = `${hostInstanceId ?? ""}:${connectionPeriod}`;
  const [syncedHostKey, setSyncedHostKey] = useState(hostScopeKey);
  const { data, isError } = useSetupStatus({ staleTime: 60_000 });
  const unavailable = isError && !data && !rechecking;
  const registered = useSnapshotData((s) => s.providers, undefined) ?? [];
  const disabledProviders = useSnapshotData((s) => s.settings.providers.disabled, undefined) ?? [];
  const disabledSet = new Set(disabledProviders);
  const accountsQuery = useProviderAccountsList();
  const isolatedNeedsLoginSet = new Set(
    (accountsQuery.data?.accounts ?? [])
      .filter(
        (entry) =>
          entry.account.profileIsolation === "isolated_dir" &&
          entry.status.authState !== "ready" &&
          entry.status.authState !== "unknown",
      )
      .map((entry) => entry.account.providerKind),
  );
  const registeredIds = registered.map((p) => p.id);
  const [openId, setOpenId] = useState<string | null>(null);
  const panelId = useId();

  if (syncedHostKey !== hostScopeKey) {
    setSyncedHostKey(hostScopeKey);
    recheckSeqRef.current += 1;
    if (fixing !== null) setFixing(null);
    if (openId !== null) setOpenId(null);
    if (rechecking) setRechecking(false);
  }

  const recheck = async (focus?: SetupCheck) => {
    const seq = ++recheckSeqRef.current;
    const startHost = useConnectionStore.getState().hostInstanceId;
    const startPeriod = useConnectionStore.getState().connectionPeriod;
    setRechecking(true);
    try {
      const next = await client.getSetupStatus({ refresh: true });
      const cur = useConnectionStore.getState();
      if (
        seq !== recheckSeqRef.current ||
        cur.hostInstanceId !== startHost ||
        cur.connectionPeriod !== startPeriod
      ) {
        return;
      }
      queryClient.setQueryData<SetupStatus>(setupKey, next);
      const after = focus && next.checks.find((c) => c.id === focus.id);
      if (focus && after?.state === "ok") {
        toast.success(t("setup.readyToast", { label: focus.label }));
      }
    } catch {
      const cur = useConnectionStore.getState();
      if (
        seq !== recheckSeqRef.current ||
        cur.hostInstanceId !== startHost ||
        cur.connectionPeriod !== startPeriod
      ) {
        return;
      }
      toast.error(t("setup.recheckError"), { description: t("setup.statusErrorHint") });
    } finally {
      if (seq === recheckSeqRef.current) {
        setRechecking(false);
      }
    }
  };
  const closeFix = () => {
    const check = fixing;
    setFixing(null);
    if (check) void recheck(check);
  };

  const rows: { id: string; label: string; check?: SetupCheck }[] = data
    ? data.checks.map((c) => ({ id: c.id, label: c.label, check: c }))
    : [
        ...registered.map((p) => ({ id: p.id, label: p.setupLabel || p.displayName || p.id })),
        ...(unavailable ? [] : PENDING_TOOLS),
      ];

  const sortedRows = sortRows(rows, registeredIds, unavailable, disabledSet, isolatedNeedsLoginSet);
  const readyCount = sortedRows.filter(
    ({ id, check }) =>
      registeredIds.includes(id) &&
      !disabledSet.has(id) &&
      !isolatedNeedsLoginSet.has(id) &&
      check?.state === "ok",
  ).length;
  const deferred = sortedRows.find(
    ({ id, check }) =>
      registeredIds.includes(id) &&
      !disabledSet.has(id) &&
      !isolatedNeedsLoginSet.has(id) &&
      isNeutralSetupCheck(check),
  );
  const summary = unavailable
    ? t("setup.summary.unknown")
    : !data
      ? t("setup.summary.checking")
      : readyCount > 0
        ? t("setup.summary.ready", { count: readyCount })
        : deferred
          ? t("setup.summary.deferred", { label: deferred.label })
          : t("setup.summary.none");

  const renderRow = ({ id, label, check }: (typeof sortedRows)[number]) => {
    const isDisabled = disabledSet.has(id);
    const isIsolatedNeedsLogin = isolatedNeedsLoginSet.has(id);
    const status = toolStatus(check, unavailable, {
      disabled: isDisabled,
      isolatedNeedsLogin: isIsolatedNeedsLogin,
    });
    const view = STATUS_VIEW[status];
    const viewText = view.label ? t(view.label) : isKo ? (view.koText ?? "") : (view.enText ?? "");
    const isProvider = registeredIds.includes(id);
    const shadowedBroken = check?.installed === true ? brokenCopies(check).length : 0;
    const hasMore = Boolean(
      check &&
        !unavailable &&
        status !== "disabled" &&
        (status !== "ready" || shadowedBroken > 0 || (isProvider && check.installed)),
    );
    const action = actionLabel(status, hasMore);
    const rowAction = status === "ready" && shadowedBroken === 0 && hasMore;
    const open = hasMore && openId === id;
    const command = status === "ready" ? undefined : check?.fix?.command;

    const sub = [viewText, status === "ready" ? check?.account : null].filter(Boolean);

    return (
      <Fragment key={id}>
        <NaraItem
          data-check={id}
          className={rowAction ? "[&>div:first-child]:relative" : undefined}
          data-state={
            status === "disabled"
              ? "disabled"
              : (check?.state ?? (unavailable ? "unknown" : "checking"))
          }
          data-status={status}
          lead={<NaraMark state={view.mark} />}
          title={label}
          sub={sub.join(" · ")}
          subTestId="setup-tool-status"
          tone={view.tone}
          action={
            action ? (
              <Button
                size={rowAction ? "unstyled" : "line"}
                variant={rowAction ? "unstyled" : "tonal"}
                className={
                  rowAction ? "nara-focus-inset absolute inset-0 cursor-pointer" : undefined
                }
                title={rowAction ? t(action) : undefined}
                data-testid="setup-tool-toggle"
                aria-expanded={open}
                aria-controls={open ? panelId : undefined}
                aria-label={`${label} ${t(action)}`}
                onClick={() => setOpenId(open ? null : id)}
              >
                {!rowAction && (
                  <>
                    {t(action)}
                    <ChevronRight />
                  </>
                )}
              </Button>
            ) : null
          }
          moreId={panelId}
          moreTestId="setup-tool-panel"
          more={
            check && open ? (
              <>
                {status === "profile_login" ? (
                  <p data-testid="setup-isolated-profile-notice">
                    {isKo
                      ? "호스트 전역 CLI 로그인과 별도로 전용 프로필 인증이 필요해요. 프로바이더와 계정 설정에서 이 프로필을 로그인해 주세요."
                      : "Isolated profile authentication is separate from host global CLI sign-in. Sign in to this profile in Provider accounts."}
                  </p>
                ) : null}
                {check.message ? (
                  <p>
                    {status === "deferred" && check.message === t("setup.verifyOnSessionStart")
                      ? t("setup.neutralHint")
                      : check.message}
                  </p>
                ) : null}
                {shadowedBroken > 0 ? (
                  <p data-testid="setup-broken-shadowed">
                    {t("setup.brokenShadowed", { count: shadowedBroken })}
                  </p>
                ) : null}
                <CheckDetails check={check} />
                {command ? (
                  <NaraCommand value={command} testId="setup-tool-command">
                    <Button
                      size="line"
                      variant="tonal"
                      onClick={() => void copyWithFeedback(command, t("setup.commandCopied"))}
                    >
                      {t("setup.copyCommand")}
                    </Button>
                    <Button size="line" variant="tonal" onClick={() => setFixing(check)}>
                      {t("setup.openTerminal")}
                    </Button>
                  </NaraCommand>
                ) : null}
                {isProvider && check.installed ? (
                  <ProviderCliUpdateRow providerId={id} installed={check.installed} />
                ) : null}
              </>
            ) : null
          }
        />
        {check?.sdkRequired === true && check.installed && <ClaudeSupportRow />}
      </Fragment>
    );
  };

  return (
    <>
      {unavailable ? (
        <NaraNote
          tone="failed"
          iconAlign="start"
          testId="setup-status-error"
          title={t("setup.statusError")}
          reason={t("setup.statusErrorHint")}
        />
      ) : null}
      <NaraList data-testid="setup-checklist">{sortedRows.map(renderRow)}</NaraList>
      <div className="flex items-center gap-[var(--s3u)] pl-[var(--s1u)] text-[length:var(--t-ui)] text-fg3">
        <p className="min-w-0 flex-1" role="status" data-testid="setup-summary">
          {summary}
        </p>
        <Button variant="text" disabled={rechecking} onClick={() => void recheck()}>
          {t("setup.recheck")}
        </Button>
      </div>
      <SetupFixDialog check={fixing} onClose={closeFix} />
    </>
  );
}
