import {
  capabilityState,
  LSP_QUERY_BODY_LIMIT_BYTES,
  type LspDiagnostic,
  type LspLocation,
  type LspReadQueryKind,
  type LspReadRequest,
  type LspReadResponse,
  type LspSymbol,
  lspLanguageForPath,
} from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Braces, ChevronDown, ChevronRight } from "lucide-react";
import { type KeyboardEvent, useId, useRef, useState } from "react";
import { MultiFileDiff } from "@/components/on-demand";
import { Button } from "@/components/ui/design-system";
import { Input } from "@/components/ui/input";
import { useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useResolvedTheme } from "@/stores/theme";
import { LspInstallCard, needsInstallCard } from "./install-card";
import {
  fetchLspStatus,
  type LspFailure,
  lspQueryBodyBytes,
  lspUnavailableReasonText,
  queryLsp,
  rediscoverLsp,
  resolveLspServerAvailability,
} from "./lsp-api";
import { codePointColumnToUtf8, lineTextAt, utf8ColumnToCodePoint } from "./position";

type Tab = "diagnostics" | "navigate" | "preview";

export type ContentState = "ready" | "loading" | "truncated" | "unreadable";

const CONTENT_NOTE: Readonly<Record<Exclude<ContentState, "ready">, string>> = {
  loading: "파일 내용을 읽는 중입니다. 위치 지정과 변경 미리보기는 내용을 읽은 뒤 쓸 수 있습니다.",
  truncated:
    "파일이 커서 일부만 읽었습니다. 위치 지정과 변경 미리보기는 전체 내용이 있어야 해서 쓸 수 없습니다. 진단은 서버가 파일을 직접 읽어 실행합니다.",
  unreadable:
    "파일 내용을 읽지 못해 위치 지정과 변경 미리보기를 쓸 수 없습니다. 진단은 서버가 파일을 직접 읽어 실행합니다.",
};

const TABS: { id: Tab; label: string }[] = [
  { id: "diagnostics", label: "진단" },
  { id: "navigate", label: "이동" },
  { id: "preview", label: "변경 미리보기" },
];

const TAB_KEYS: Readonly<Record<string, (index: number) => number>> = {
  ArrowRight: (index) => (index + 1) % TABS.length,
  ArrowLeft: (index) => (index - 1 + TABS.length) % TABS.length,
  Home: () => 0,
  End: () => TABS.length - 1,
};

const SEVERITY: Record<number, string> = { 1: "오류", 2: "경고", 3: "정보", 4: "힌트" };

const continuedWithout = new Set<string>();

type Pending = { docKey: string; controller: AbortController; label: string };

type DocResults = {
  key: string;
  failure: LspFailure | null;
  diagnostics: { supported: boolean; items: LspDiagnostic[] } | null;
  symbols: { supported: boolean; items: LspSymbol[] } | null;
  preview: { base: string; text: string; supported: boolean; items: LspDiagnostic[] } | null;
  draft: string | null;
};

function emptyDoc(key: string): DocResults {
  return { key, failure: null, diagnostics: null, symbols: null, preview: null, draft: null };
}

const LSP_STATUS_KEY = ["lsp-status"] as const;

type LocationList = {
  title: string;
  items: LspLocation[];
  supported: boolean;
  sourcePath: string;
  sourceText: string | null;
};

function keyed<T>(items: readonly T[], keyOf: (item: T) => string): { key: string; item: T }[] {
  const seen = new Map<string, number>();
  return items.map((item) => {
    const base = keyOf(item);
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    return { key: `${base}#${count}`, item };
  });
}

function rangeKey(path: string, range: LspLocation["range"]): string {
  return `${path}:${range.startLine}:${range.startCharacter}:${range.endLine}:${range.endCharacter}`;
}

function displayColumn(content: string | null, line: number, byteColumn: number): number | null {
  if (content === null) return null;
  return utf8ColumnToCodePoint(lineTextAt(content, line), byteColumn) + 1;
}

function lineColumnText(line: number, column: number | null): string {
  return column === null ? `${line}행` : `${line}행 ${column}열`;
}

const ERROR_TEXT: Readonly<Record<string, string>> = {
  lsp_degraded_oom: "언어 서버가 메모리 한도를 거듭 넘어 이 프로젝트에서 멈췄습니다.",
  lsp_memory_limit_exceeded:
    "언어 서버가 메모리 한도를 넘어 다시 시작합니다. 잠시 뒤 다시 시도하세요.",
  lsp_concurrency_limit_reached:
    "동시에 실행할 수 있는 언어 서버 수를 넘었습니다. 잠시 뒤 다시 시도하세요.",
  lsp_request_timeout: "언어 서버 응답이 늦어 요청을 멈췄습니다. 다시 시도하세요.",
  lsp_request_too_large: "보낼 내용이 1 MiB를 넘어 분석할 수 없습니다. 내용을 줄이세요.",
  invalid_worktree_root: "이 세션의 작업 폴더를 분석할 수 없습니다.",
  lsp_connection_closed: "언어 서버 연결이 끊겼습니다. 다시 시도하면 새로 시작합니다.",
  estop_active: "긴급 정지 중이라 코드 분석을 쓸 수 없습니다.",
  document_not_found: "이 파일을 작업 폴더에서 찾을 수 없습니다.",
  protected_path_blocked: "보호된 경로라 분석할 수 없습니다.",
  path_traversal_blocked: "작업 폴더 밖 경로라 분석할 수 없습니다.",
  path_escape_blocked: "작업 폴더 밖 경로라 분석할 수 없습니다.",
  symlink_escape_blocked: "작업 폴더 밖을 가리키는 링크라 분석할 수 없습니다.",
};

function failureText(failure: LspFailure): string {
  switch (failure.kind) {
    case "remote_read_only":
      return "원격 연결에서는 코드 분석을 쓸 수 없습니다. 이 화면은 읽기 전용이며 파일 보기와 검색은 그대로 쓸 수 있습니다.";
    case "disabled":
      return "코드 분석이 꺼져 있습니다. Nara 서버 설정에서 코드 분석(lsp.enabled)을 켜야 합니다. 파일 보기와 검색은 그대로 쓸 수 있습니다.";
    case "not_installed":
      return "언어 서버가 설치되어 있지 않습니다.";
    case "unsupported_server":
      return "이 Nara 서버 버전은 코드 분석을 지원하지 않습니다. 서버를 업데이트하면 쓸 수 있습니다.";
    case "cancelled":
      return "요청을 취소했습니다.";
    case "offline":
      return "서버에 연결할 수 없습니다.";
    case "error":
      return (
        ERROR_TEXT[failure.code] ??
        (failure.message || `코드 분석에 실패했습니다 (${failure.code}).`)
      );
  }
}

function DiagnosticList({
  items,
  content,
  onSelect,
}: {
  items: LspDiagnostic[];
  content: string | null;
  onSelect?: (line: number) => void;
}) {
  if (items.length === 0) {
    return <p className="text-[var(--fg3,var(--muted-foreground))]">문제 없음</p>;
  }
  return (
    <ul className="space-y-[var(--s1u)]">
      {keyed(items, (d) => `${rangeKey(d.path, d.range)}:${d.message}`).map(({ key, item: d }) => {
        const line = d.range.startLine + 1;
        const column = displayColumn(content, d.range.startLine, d.range.startCharacter);
        const label = `${lineColumnText(line, column)} · ${SEVERITY[d.severity] ?? "알림"} · ${d.message}`;
        const body = (
          <>
            <span className="shrink-0 font-mono text-[var(--fg3,var(--muted-foreground))]">
              {lineColumnText(line, column)}
            </span>
            <span
              className={cn(
                "shrink-0",
                d.severity === 1 ? "text-[var(--failed,var(--destructive))]" : "",
              )}
            >
              {SEVERITY[d.severity] ?? "알림"}
            </span>
            <span className="min-w-0 break-words">
              {d.message}
              {d.code ? ` (${d.code})` : ""}
            </span>
          </>
        );
        return (
          <li key={key}>
            {onSelect ? (
              <button
                type="button"
                aria-label={label}
                onClick={() => onSelect(line)}
                className="flex w-full min-w-0 gap-[var(--s2u)] rounded-[var(--r-sm)] px-[var(--s1u)] py-[var(--s0_5u,2px)] text-left hover:bg-[var(--s2,var(--muted))] focus-visible:outline-2 focus-visible:outline-[var(--ring)]"
              >
                {body}
              </button>
            ) : (
              <div className="flex min-w-0 gap-[var(--s2u)] px-[var(--s1u)]">{body}</div>
            )}
          </li>
        );
      })}
    </ul>
  );
}

export function CodeIntelPanel({
  sessionId,
  worktreeRoot,
  path,
  content,
  contentState,
  onNavigate,
}: {
  sessionId: string;
  worktreeRoot: string;
  path: string;
  content: string | null;
  contentState: ContentState;
  onNavigate: (path: string, line: number) => void;
}) {
  const text = content ?? "";
  const hasContent = content !== null && contentState === "ready";
  const contentNote = contentState === "ready" ? null : CONTENT_NOTE[contentState];
  const language = lspLanguageForPath(path);
  const regionId = useId();
  const tabsId = useId();
  const tabId = (id: Tab) => `${tabsId}-tab-${id}`;
  const panelId = `${tabsId}-panel`;
  const lineId = useId();
  const columnId = useId();
  const theme = useResolvedTheme();
  const queryClient = useQueryClient();
  const snapshot = useSnapshot();
  const capability = capabilityState(snapshot.data?.capabilities, "lsp.manager");
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<Tab>("diagnostics");
  const [checking, setChecking] = useState(false);
  const [, setContinuedVersion] = useState(0);
  const continuedKey = language ? `${sessionId}:${language}` : null;
  const continued = continuedKey !== null && continuedWithout.has(continuedKey);
  const setContinued = (value: boolean) => {
    if (continuedKey === null) return;
    if (value) continuedWithout.add(continuedKey);
    else continuedWithout.delete(continuedKey);
    setContinuedVersion((v) => v + 1);
  };
  const [pendingState, setPendingState] = useState<Pending | null>(null);
  const [doc, setDoc] = useState<DocResults>(() => emptyDoc(""));
  const [locations, setLocations] = useState<LocationList | null>(null);
  const [lineInput, setLineInput] = useState("1");
  const [columnInput, setColumnInput] = useState("1");
  const pendingRef = useRef<Pending | null>(null);
  const recheckRef = useRef<AbortController | null>(null);

  const statusWorktreeRoot = language === "type_script" ? worktreeRoot : undefined;
  const statusQueryKey = statusWorktreeRoot
    ? ([...LSP_STATUS_KEY, statusWorktreeRoot] as const)
    : LSP_STATUS_KEY;

  const statusQuery = useQuery({
    queryKey: statusQueryKey,
    queryFn: ({ signal }) => fetchLspStatus(signal, statusWorktreeRoot),
    enabled: open && capability.state === "available" && language !== null,
    staleTime: 30_000,
    retry: false,
  });
  const status = statusQuery.data ?? null;

  const docKey = `${path}\u0000${hasContent ? text : `\u0001${contentState}`}`;
  const [seenDocKey, setSeenDocKey] = useState(docKey);
  if (seenDocKey !== docKey) {
    setSeenDocKey(docKey);
    pendingRef.current?.controller.abort();
    pendingRef.current = null;
    setPendingState(null);
  }
  const current = doc.key === docKey ? doc : emptyDoc(docKey);
  const { failure, diagnostics, symbols, preview } = current;
  const draft = current.draft ?? text;
  const pending = pendingState?.docKey === docKey ? pendingState : null;
  const patchDoc = (patch: Partial<Omit<DocResults, "key">>) =>
    setDoc((prev) => ({ ...(prev.key === docKey ? prev : emptyDoc(docKey)), ...patch }));

  if (!language) return null;

  const recheck = async () => {
    if (recheckRef.current) return;
    const controller = new AbortController();
    recheckRef.current = controller;
    setChecking(true);
    patchDoc({ failure: null });
    const result = await rediscoverLsp(controller.signal, statusWorktreeRoot);
    if (recheckRef.current !== controller) return;
    recheckRef.current = null;
    setChecking(false);
    if (controller.signal.aborted || result.kind === "cancelled") return;
    queryClient.setQueryData(statusQueryKey, result);
  };

  const stopRecheck = () => {
    recheckRef.current?.abort();
    recheckRef.current = null;
    setChecking(false);
  };

  const server =
    status?.kind === "ready" ? status.data.servers.find((s) => s.language === language) : undefined;
  const availability =
    server && status?.kind === "ready" ? resolveLspServerAvailability(server, status.data) : null;
  const envOverrideCode =
    status?.kind === "ready" &&
    (status.data.disabledReason === "class_b_off" || status.data.disabledReason === "lsp_off")
      ? status.data.disabledReason
      : availability?.unavailableCode === "class_b_off" ||
          availability?.unavailableCode === "lsp_off"
        ? availability.unavailableCode
        : null;
  const statusFailure: LspFailure | null =
    status && status.kind !== "ready"
      ? status
      : envOverrideCode !== null
        ? { kind: "disabled", code: envOverrideCode, fallback: null }
        : status?.kind === "ready" && (!status.data.enabled || status.data.policyDisabled)
          ? {
              kind: "disabled",
              code: availability?.unavailableCode ?? status.data.disabledReason ?? "lsp_disabled",
              fallback: null,
            }
          : null;
  const statusFailureText = statusFailure
    ? statusFailure.kind === "disabled" &&
      (statusFailure.code === "class_b_off" || statusFailure.code === "lsp_off")
      ? (lspUnavailableReasonText(statusFailure.code, server?.requiredRuntime) ??
        failureText(statusFailure))
      : failureText(statusFailure)
    : null;
  const showInstall =
    !continued &&
    (failure?.kind === "not_installed" ||
      (server && status?.kind === "ready" ? needsInstallCard(server, status.data) : false));
  const ready =
    status?.kind === "ready" &&
    !statusFailure &&
    !showInstall &&
    !continued &&
    availability?.platformSupported === true &&
    availability.queryAvailable;

  const run = async (
    operation: LspReadQueryKind,
    label: string,
    extra: Partial<LspReadRequest>,
    apply: (data: LspReadResponse) => void,
  ) => {
    if (pendingRef.current?.docKey === docKey) return;
    pendingRef.current?.controller.abort();
    const entry: Pending = { docKey, controller: new AbortController(), label };
    pendingRef.current = entry;
    setPendingState(entry);
    patchDoc({ failure: null });
    const result = await queryLsp(
      { language, worktreeRoot, operation, path, ...extra },
      entry.controller.signal,
    );
    if (pendingRef.current !== entry || entry.controller.signal.aborted) return;
    pendingRef.current = null;
    setPendingState(null);
    if (result.kind === "ready") {
      apply(result.data);
      return;
    }
    patchDoc({ failure: result });
  };

  const cancel = () => {
    pendingRef.current?.controller.abort();
    pendingRef.current = null;
    setPendingState(null);
    patchDoc({ failure: { kind: "cancelled" } });
  };

  const position = () => {
    const line = Math.max(0, (Number.parseInt(lineInput, 10) || 1) - 1);
    const column = Math.max(0, (Number.parseInt(columnInput, 10) || 1) - 1);
    return { line, character: codePointColumnToUtf8(lineTextAt(text, line), column) };
  };

  const locationLabel = (list: LocationList, loc: LspLocation) => {
    const line = loc.range.startLine + 1;
    if (loc.path !== list.sourcePath) return `${loc.path}:${line}행`;
    const column = displayColumn(list.sourceText, loc.range.startLine, loc.range.startCharacter);
    return `${loc.path}:${lineColumnText(line, column)}`;
  };

  const busy = pending !== null;
  const onTabKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const move = TAB_KEYS[event.key];
    if (!move) return;
    event.preventDefault();
    const next = TABS[move(TABS.findIndex((t) => t.id === tab))];
    if (!next) return;
    setTab(next.id);
    document.getElementById(tabId(next.id))?.focus();
  };
  const previewRequest: LspReadRequest = {
    language,
    worktreeRoot,
    operation: "diagnostics",
    path,
    bufferText: draft,
  };
  const previewTooLarge =
    tab === "preview" &&
    hasContent &&
    lspQueryBodyBytes(previewRequest) > LSP_QUERY_BODY_LIMIT_BYTES;
  const previewStale = preview !== null && preview.text !== draft;
  const sourceText = hasContent ? text : null;

  return (
    <section
      aria-label="코드 분석"
      className="shrink-0 border-b border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/40 text-xs"
    >
      <button
        type="button"
        aria-expanded={open}
        aria-controls={regionId}
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center gap-[var(--s1u)] px-3 py-1.5 text-left font-medium text-[var(--fg2,var(--foreground))] hover:bg-[var(--s2,var(--muted))] focus-visible:outline-2 focus-visible:outline-[var(--ring)]"
      >
        {open ? (
          <ChevronDown className="size-3.5" aria-hidden="true" />
        ) : (
          <ChevronRight className="size-3.5" aria-hidden="true" />
        )}
        <Braces className="size-3.5" aria-hidden="true" />
        코드 분석
      </button>
      {open && (
        <div
          id={regionId}
          className="max-h-[45dvh] min-w-0 space-y-[var(--s2u)] overflow-auto px-3 pb-[var(--s2u)] scroll-thin"
        >
          {capability.state !== "available" ? (
            <p role="status" className="text-[var(--fg2,var(--foreground))]">
              {snapshot.isPending
                ? "상태 확인 중…"
                : failureText(
                    capability.reason === "not_built"
                      ? { kind: "unsupported_server" }
                      : { kind: "disabled", code: "capability_unavailable", fallback: null },
                  )}
            </p>
          ) : status === null ? (
            <p role="status" className="text-[var(--fg3,var(--muted-foreground))]">
              상태 확인 중…
            </p>
          ) : statusFailure ? (
            <p role="status" className="text-[var(--fg2,var(--foreground))]">
              {statusFailureText}
            </p>
          ) : continued ? (
            <p role="status" className="flex flex-wrap items-center gap-[var(--s2u)]">
              <span>코드 분석 없이 계속합니다. 파일 보기와 검색은 그대로 쓸 수 있습니다.</span>
              <Button type="button" size="xs" variant="ghost" onClick={() => setContinued(false)}>
                설치 안내 다시 보기
              </Button>
            </p>
          ) : showInstall && server ? (
            <LspInstallCard
              server={server}
              availability={availability ?? undefined}
              worktreeRoot={worktreeRoot}
              checking={checking}
              onRecheck={() => void recheck()}
              onDecided={() => void statusQuery.refetch()}
              onLater={() => {
                stopRecheck();
                setOpen(false);
              }}
              onContinueWithout={() => {
                stopRecheck();
                setContinued(true);
              }}
            />
          ) : ready ? (
            <>
              <div
                role="tablist"
                aria-label="코드 분석 보기"
                className="flex flex-wrap gap-[var(--s1u)]"
              >
                {TABS.map((t) => (
                  <button
                    key={t.id}
                    id={tabId(t.id)}
                    type="button"
                    role="tab"
                    aria-selected={tab === t.id}
                    aria-controls={panelId}
                    tabIndex={tab === t.id ? 0 : -1}
                    onClick={() => setTab(t.id)}
                    onKeyDown={onTabKey}
                    className={cn(
                      "rounded-[var(--r-sm)] px-2 py-0.5 text-3xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-[var(--ring)]",
                      tab === t.id
                        ? "bg-[var(--s1,var(--background))] text-[var(--fg,var(--foreground))] shadow-[var(--lift-1)]"
                        : "text-[var(--fg3,var(--muted-foreground))] hover:text-[var(--fg,var(--foreground))]",
                    )}
                  >
                    {t.label}
                  </button>
                ))}
              </div>

              <div
                id={panelId}
                role="tabpanel"
                aria-labelledby={tabId(tab)}
                className="space-y-[var(--s2u)]"
              >
                {busy && (
                  <div role="status" className="flex items-center gap-[var(--s2u)]">
                    <span className="text-[var(--fg3,var(--muted-foreground))]">
                      {pending.label} 중…
                    </span>
                    <Button type="button" size="xs" variant="outline" onClick={cancel}>
                      취소
                    </Button>
                  </div>
                )}
                {failure && (
                  <p
                    role={failure.kind === "cancelled" ? "status" : "alert"}
                    className="break-words text-[var(--fg2,var(--foreground))]"
                  >
                    {failureText(failure)}
                    {failure.kind === "error" && failure.fallback
                      ? " 파일 보기와 검색으로 계속할 수 있습니다."
                      : ""}
                  </p>
                )}

                {tab === "diagnostics" && (
                  <div className="space-y-[var(--s2u)]">
                    <Button
                      type="button"
                      size="xs"
                      disabled={busy}
                      onClick={() =>
                        run("diagnostics", "진단", {}, (data) =>
                          patchDoc({
                            diagnostics: { supported: data.supported, items: data.diagnostics },
                          }),
                        )
                      }
                    >
                      진단 실행
                    </Button>
                    {diagnostics &&
                      (diagnostics.supported ? (
                        <DiagnosticList
                          items={diagnostics.items}
                          content={sourceText}
                          onSelect={(line) => onNavigate(path, line)}
                        />
                      ) : (
                        <p>이 언어 서버는 진단을 지원하지 않아 결과가 불완전합니다.</p>
                      ))}
                  </div>
                )}

                {tab === "navigate" && (
                  <div className="space-y-[var(--s2u)]">
                    {contentNote && (
                      <p role="note" className="text-[var(--fg3,var(--muted-foreground))]">
                        {contentNote}
                      </p>
                    )}
                    <div className="flex flex-wrap items-end gap-[var(--s2u)]">
                      <div className="flex flex-col gap-[var(--s0_5u,2px)]">
                        <label
                          htmlFor={lineId}
                          className="text-[var(--fg3,var(--muted-foreground))]"
                        >
                          행
                        </label>
                        <Input
                          id={lineId}
                          type="number"
                          min={1}
                          inputMode="numeric"
                          value={lineInput}
                          disabled={!hasContent}
                          onChange={(e) => setLineInput(e.target.value)}
                          className="h-7 w-20"
                        />
                      </div>
                      <div className="flex flex-col gap-[var(--s0_5u,2px)]">
                        <label
                          htmlFor={columnId}
                          className="text-[var(--fg3,var(--muted-foreground))]"
                        >
                          열
                        </label>
                        <Input
                          id={columnId}
                          type="number"
                          min={1}
                          inputMode="numeric"
                          value={columnInput}
                          disabled={!hasContent}
                          onChange={(e) => setColumnInput(e.target.value)}
                          className="h-7 w-20"
                        />
                      </div>
                      <Button
                        type="button"
                        size="xs"
                        disabled={busy || !hasContent}
                        onClick={() =>
                          run("definition", "정의 찾기", position(), (data) =>
                            setLocations({
                              title: "정의",
                              items: data.locations,
                              supported: data.supported,
                              sourcePath: path,
                              sourceText,
                            }),
                          )
                        }
                      >
                        정의로 이동
                      </Button>
                      <Button
                        type="button"
                        size="xs"
                        variant="outline"
                        disabled={busy || !hasContent}
                        onClick={() =>
                          run(
                            "references",
                            "참조 찾기",
                            { ...position(), includeDeclaration: true },
                            (data) =>
                              setLocations({
                                title: "참조",
                                items: data.locations,
                                supported: data.supported,
                                sourcePath: path,
                                sourceText,
                              }),
                          )
                        }
                      >
                        참조 찾기
                      </Button>
                      <Button
                        type="button"
                        size="xs"
                        variant="ghost"
                        disabled={busy}
                        onClick={() =>
                          run("document_symbols", "기호 읽기", {}, (data) =>
                            patchDoc({
                              symbols: { supported: data.supported, items: data.symbols },
                            }),
                          )
                        }
                      >
                        기호 목록
                      </Button>
                    </div>
                    {locations && (
                      <div className="space-y-[var(--s1u)]">
                        <div className="font-medium">
                          {locations.title}{" "}
                          {locations.supported ? `${locations.items.length}곳` : ""}
                          {locations.sourcePath !== path && (
                            <span className="ml-[var(--s2u)] break-all font-normal text-[var(--fg3,var(--muted-foreground))]">
                              {`${locations.sourcePath}에서 찾은 결과`}
                            </span>
                          )}
                        </div>
                        {!locations.supported ? (
                          <p>이 언어 서버는 이 기능을 지원하지 않아 결과가 불완전합니다.</p>
                        ) : locations.items.length === 0 ? (
                          <p className="text-[var(--fg3,var(--muted-foreground))]">결과 없음</p>
                        ) : (
                          <ul aria-label={`${locations.title} 결과`}>
                            {keyed(locations.items, (loc) => rangeKey(loc.path, loc.range)).map(
                              ({ key, item: loc }) => (
                                <li key={key}>
                                  <button
                                    type="button"
                                    onClick={() => onNavigate(loc.path, loc.range.startLine + 1)}
                                    className="w-full break-all rounded-[var(--r-sm)] px-[var(--s1u)] text-left font-mono hover:bg-[var(--s2,var(--muted))] focus-visible:outline-2 focus-visible:outline-[var(--ring)]"
                                  >
                                    {locationLabel(locations, loc)}
                                  </button>
                                </li>
                              ),
                            )}
                          </ul>
                        )}
                      </div>
                    )}
                    {symbols &&
                      (!symbols.supported ? (
                        <p>이 언어 서버는 기호 목록을 지원하지 않아 결과가 불완전합니다.</p>
                      ) : (
                        <ul aria-label="기호 목록">
                          {symbols.items.length === 0 && (
                            <li className="text-[var(--fg3,var(--muted-foreground))]">결과 없음</li>
                          )}
                          {keyed(
                            symbols.items,
                            (s) => `${s.name}:${rangeKey(s.path, s.range)}`,
                          ).map(({ key, item: s }) => {
                            const line = s.range.startLine + 1;
                            const column = displayColumn(
                              sourceText,
                              s.range.startLine,
                              s.range.startCharacter,
                            );
                            return (
                              <li key={key}>
                                <button
                                  type="button"
                                  onClick={() => {
                                    setLineInput(String(line));
                                    if (column !== null) setColumnInput(String(column));
                                    onNavigate(path, line);
                                  }}
                                  className="w-full break-all rounded-[var(--r-sm)] px-[var(--s1u)] text-left hover:bg-[var(--s2,var(--muted))] focus-visible:outline-2 focus-visible:outline-[var(--ring)]"
                                >
                                  {s.name}
                                  <span className="ml-[var(--s2u)] font-mono text-[var(--fg3,var(--muted-foreground))]">
                                    {lineColumnText(line, column)}
                                  </span>
                                </button>
                              </li>
                            );
                          })}
                        </ul>
                      ))}
                  </div>
                )}

                {tab === "preview" && !hasContent && contentNote && (
                  <p role="note" className="text-[var(--fg3,var(--muted-foreground))]">
                    {contentNote}
                  </p>
                )}
                {tab === "preview" && hasContent && (
                  <div className="space-y-[var(--s2u)]">
                    <p className="text-[var(--fg3,var(--muted-foreground))]">
                      고친 내용을 서버에서 분석만 합니다. 파일에 쓰지 않습니다.
                    </p>
                    <textarea
                      aria-label="미리보기 내용"
                      value={draft}
                      onChange={(e) => patchDoc({ draft: e.target.value })}
                      spellCheck={false}
                      className="block h-40 w-full resize-y rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--background))] p-[var(--s2u)] font-mono text-2xs"
                    />
                    {previewTooLarge && (
                      <p role="alert" className="text-[var(--fg2,var(--foreground))]">
                        {ERROR_TEXT.lsp_request_too_large}
                      </p>
                    )}
                    <div className="flex flex-wrap gap-[var(--s1u)]">
                      <Button
                        type="button"
                        size="xs"
                        disabled={busy || previewTooLarge}
                        onClick={() => {
                          const next = draft;
                          const base = text;
                          void run("diagnostics", "미리보기 분석", { bufferText: next }, (data) =>
                            patchDoc({
                              preview: {
                                base,
                                text: next,
                                supported: data.supported,
                                items: data.diagnostics,
                              },
                            }),
                          );
                        }}
                      >
                        미리보기 분석
                      </Button>
                      <Button
                        type="button"
                        size="xs"
                        variant="ghost"
                        disabled={busy || draft === text}
                        onClick={() => {
                          patchDoc({ draft: null, preview: null });
                        }}
                      >
                        되돌리기
                      </Button>
                    </div>
                    {preview && previewStale && (
                      <p role="status" className="text-[var(--fg2,var(--foreground))]">
                        분석한 뒤 내용이 바뀌었습니다. 미리보기 분석을 다시 실행하세요.
                      </p>
                    )}
                    {preview && !previewStale && !preview.supported && (
                      <p>
                        이 언어 서버는 진단을 지원하지 않아 미리보기 결과를 보여 줄 수 없습니다.
                      </p>
                    )}
                    {preview && !previewStale && preview.supported && (
                      <div className="space-y-[var(--s2u)]">
                        <DiagnosticList items={preview.items} content={preview.text} />
                        {preview.text !== preview.base && (
                          <div
                            data-testid="lsp-virtual-diff"
                            className="max-h-[30dvh] overflow-auto rounded-[var(--r-sm)] border border-[var(--line,var(--border))] scroll-thin"
                          >
                            <MultiFileDiff
                              oldFile={{ name: path, contents: preview.base }}
                              newFile={{ name: path, contents: preview.text }}
                              options={{
                                theme: { dark: "pierre-dark", light: "pierre-light" },
                                themeType: theme,
                                diffStyle: "unified",
                                overflow: "wrap",
                                disableFileHeader: true,
                              }}
                            />
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                )}
              </div>
            </>
          ) : (
            <p role="status">이 파일의 언어 서버 정보를 찾을 수 없습니다.</p>
          )}
        </div>
      )}
    </section>
  );
}
