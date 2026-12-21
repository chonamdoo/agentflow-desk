import { cn } from "cn";
import { CheckCircle2, FileArchive, RotateCcw, Search, ShieldAlert } from "lucide-react";
import { useMemo, useState } from "react";
import { Button } from "../ui/button";
import {
  formatBytes,
  type StudioCategory,
  type StudioDeliverableItem,
  type StudioSignOffDecision,
  type StudioSignOffPayload,
  type VerificationStatus,
} from "./studio-session-view";

export interface StudioVaultEntry {
  deliverable: StudioDeliverableItem;
  studioName: string;
  studioCategory: StudioCategory;
}

export interface StudioVaultTabProps {
  entries: readonly StudioVaultEntry[];
  defaultReviewer?: string;
  readOnly?: boolean;
  allowRecheck?: boolean;
  onSignOff?: (
    studioId: string,
    artifactId: string,
    payload: StudioSignOffPayload,
  ) => void | Promise<void>;
}

const VAULT_CATEGORY_FILTERS: ReadonlyArray<{ id: StudioCategory | "all"; label: string }> = [
  { id: "all", label: "전체" },
  { id: "shorts", label: "쇼츠" },
  { id: "longform", label: "롱폼" },
  { id: "blog_cardnews", label: "카드뉴스·블로그" },
  { id: "sns_marketing", label: "SNS·마케팅" },
  { id: "research_ops", label: "리서치·운영" },
  { id: "development", label: "개발" },
  { id: "custom", label: "커스텀" },
];

const VERIFICATION_FILTERS: ReadonlyArray<{ id: VerificationStatus | "all"; label: string }> = [
  { id: "all", label: "전체 상태" },
  { id: "verified", label: "검증 완료" },
  { id: "unverified", label: "미검증" },
  { id: "recheck_requested", label: "재검수 요청" },
];

export function StudioVaultTab({
  entries,
  defaultReviewer = "",
  readOnly = false,
  allowRecheck = true,
  onSignOff,
}: StudioVaultTabProps) {
  const [categoryFilter, setCategoryFilter] = useState<StudioCategory | "all">("all");
  const [verificationFilter, setVerificationFilter] = useState<VerificationStatus | "all">("all");
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(entries[0]?.deliverable.id ?? null);
  const [pendingSignOff, setPendingSignOff] = useState<{
    entry: StudioVaultEntry;
    decision: StudioSignOffDecision;
  } | null>(null);
  const [reviewerName, setReviewerName] = useState(defaultReviewer);
  const [noteText, setNoteText] = useState("");
  const [signOffError, setSignOffError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return entries.filter((entry) => {
      if (categoryFilter !== "all" && entry.studioCategory !== categoryFilter) return false;
      if (
        verificationFilter !== "all" &&
        entry.deliverable.verificationStatus !== verificationFilter
      ) {
        return false;
      }
      if (q) {
        const hay = [
          entry.deliverable.filename,
          entry.deliverable.kind,
          entry.deliverable.unverifiedReason ?? "",
          entry.studioName,
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [entries, categoryFilter, verificationFilter, query]);

  const selectedEntry =
    filtered.find((entry) => entry.deliverable.id === selectedId) ?? filtered[0] ?? null;

  const submitVaultSignOff = async () => {
    if (!pendingSignOff || readOnly || submitting) return;
    const reviewer = reviewerName.trim();
    if (!reviewer) return;
    const note = noteText.trim();
    const target = pendingSignOff.entry.deliverable;
    setSubmitting(true);
    setSignOffError(null);
    try {
      await onSignOff?.(target.studioId, target.id, {
        decision: pendingSignOff.decision,
        reviewer,
        ...(note ? { note } : {}),
        expectedSha256: target.sha256,
        confirmedHuman: true,
      });
      setPendingSignOff(null);
      setNoteText("");
    } catch (error) {
      setSignOffError(
        error instanceof Error ? error.message : "검수 확정에 실패했습니다. 다시 시도해 주세요.",
      );
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <section data-testid="studio-vault-tab" className="flex flex-col gap-4">
      <div className="flex flex-col gap-3 rounded-[var(--r-xl,16px)] border border-border bg-card p-4 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <FileArchive className="size-4 text-muted-foreground" />
            <h2 className="text-sm font-semibold">창고 — 전체 산출물 & 미디어 보관함</h2>
            <span className="rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 font-mono text-xs text-muted-foreground tabular-nums shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
              {filtered.length}개
            </span>
          </div>
          <label className="relative flex w-full items-center sm:w-72">
            <Search className="pointer-events-none absolute left-2.5 size-3.5 text-muted-foreground" />
            <input
              type="search"
              aria-label="창고 검색"
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setPendingSignOff(null);
              }}
              placeholder="파일명·스튜디오·사유로 찾기"
              className="h-8 w-full rounded-[var(--r-md,9px)] border border-border bg-[var(--sunk,var(--background))] pl-8 pr-3 text-xs outline-none focus-visible:border-ring"
            />
          </label>
        </div>

        <div className="flex flex-wrap gap-1.5">
          {VAULT_CATEGORY_FILTERS.map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => {
                setCategoryFilter(item.id);
                setPendingSignOff(null);
              }}
              className={cn(
                "rounded-full border px-2.5 py-1 text-xs font-medium transition-colors",
                categoryFilter === item.id
                  ? "border-transparent bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                  : "border-border bg-[var(--s1,var(--card))] text-muted-foreground hover:text-foreground",
              )}
            >
              {item.label}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap gap-1.5">
          {VERIFICATION_FILTERS.map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => {
                setVerificationFilter(item.id);
                setPendingSignOff(null);
              }}
              className={cn(
                "rounded-full border px-2.5 py-1 text-xs font-medium transition-colors",
                verificationFilter === item.id
                  ? "border-transparent bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                  : "border-border bg-[var(--s2,var(--muted))] text-muted-foreground hover:text-foreground",
              )}
            >
              {item.label}
            </button>
          ))}
        </div>
      </div>

      <div className="grid gap-4 lg:grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)]">
        <div className="flex flex-col gap-2">
          {filtered.length === 0 ? (
            <div className="rounded-[var(--r-xl,16px)] border border-dashed border-border bg-card/50 p-8 text-center text-xs text-muted-foreground">
              조건에 맞는 산출물이 없습니다.
            </div>
          ) : (
            filtered.map((entry) => {
              const active = selectedEntry?.deliverable.id === entry.deliverable.id;
              return (
                <button
                  key={entry.deliverable.id}
                  type="button"
                  onClick={() => {
                    setSelectedId(entry.deliverable.id);
                    setPendingSignOff(null);
                    setSignOffError(null);
                  }}
                  className={cn(
                    "flex items-center justify-between gap-3 rounded-[var(--r-lg,12px)] border bg-card px-3.5 py-3 text-left shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))] transition-colors",
                    active
                      ? "border-[color-mix(in_oklch,var(--ember,var(--primary))_52%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_6%,var(--s1,var(--card)))]"
                      : "border-border hover:bg-[var(--s2,var(--accent))]",
                  )}
                >
                  <div className="min-w-0">
                    <p className="truncate text-sm font-medium">{entry.deliverable.filename}</p>
                    <p className="truncate text-xs text-muted-foreground">
                      {entry.studioName} · {entry.deliverable.kind} ·{" "}
                      {formatBytes(entry.deliverable.sizeBytes)}
                    </p>
                  </div>
                  <span
                    className={cn(
                      "shrink-0 rounded-full px-2.5 py-0.5 text-[11px] font-medium",
                      entry.deliverable.verified
                        ? "bg-status-done/12 text-status-done shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-done)_28%,transparent)]"
                        : entry.deliverable.verificationStatus === "recheck_requested"
                          ? "bg-status-failed/12 text-status-failed shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-failed)_28%,transparent)]"
                          : "bg-status-waiting/12 text-status-waiting shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-waiting)_28%,transparent)]",
                    )}
                  >
                    {entry.deliverable.verified
                      ? "검증 완료"
                      : entry.deliverable.verificationStatus === "recheck_requested"
                        ? "재검수 요청"
                        : "미검증"}
                  </span>
                </button>
              );
            })
          )}
        </div>

        <aside
          data-testid="vault-metadata-inspector"
          className="flex flex-col gap-3 rounded-[var(--r-xl,16px)] border border-border bg-card p-4 text-xs shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]"
        >
          {selectedEntry ? (
            <>
              <div className="flex items-start justify-between gap-2 border-b border-border pb-3">
                <div className="min-w-0">
                  <p className="text-[11px] text-muted-foreground">{selectedEntry.studioName}</p>
                  <h3 className="truncate text-sm font-semibold">
                    {selectedEntry.deliverable.filename}
                  </h3>
                </div>
                {!selectedEntry.deliverable.verified && (
                  <ShieldAlert className="size-4 shrink-0 text-status-waiting" />
                )}
              </div>
              <dl className="grid grid-cols-[90px_minmax(0,1fr)] gap-y-2">
                <dt className="text-muted-foreground">종류</dt>
                <dd className="font-medium">{selectedEntry.deliverable.kind}</dd>
                <dt className="text-muted-foreground">MIME</dt>
                <dd className="font-mono">{selectedEntry.deliverable.mimeType}</dd>
                <dt className="text-muted-foreground">크기</dt>
                <dd className="tabular-nums">{formatBytes(selectedEntry.deliverable.sizeBytes)}</dd>
                <dt className="text-muted-foreground">SHA-256</dt>
                <dd className="break-all font-mono text-[11px]">
                  {selectedEntry.deliverable.sha256}
                </dd>
                <dt className="text-muted-foreground">검증 상태</dt>
                <dd>
                  {selectedEntry.deliverable.verified
                    ? "검증 완료"
                    : selectedEntry.deliverable.verificationStatus === "recheck_requested"
                      ? "재검수 요청"
                      : "미검증"}
                </dd>
                {selectedEntry.deliverable.unverifiedReason && (
                  <>
                    <dt className="text-muted-foreground">확인 사유</dt>
                    <dd className="text-status-waiting">
                      {selectedEntry.deliverable.unverifiedReason}
                    </dd>
                  </>
                )}
              </dl>

              {!selectedEntry.deliverable.verified && onSignOff && (
                <div className="flex flex-col gap-2 border-t border-border pt-3">
                  <div className="flex items-center gap-2">
                    <Button
                      type="button"
                      size="xs"
                      disabled={
                        readOnly ||
                        submitting ||
                        !/^[0-9a-f]{64}$/.test(selectedEntry.deliverable.sha256)
                      }
                      onClick={() => {
                        setSignOffError(null);
                        setPendingSignOff({ entry: selectedEntry, decision: "approved" });
                      }}
                    >
                      <CheckCircle2 className="size-3" />
                      확인 완료
                    </Button>
                    {allowRecheck && (
                      <Button
                        type="button"
                        size="xs"
                        variant="outline"
                        disabled={readOnly || submitting}
                        onClick={() => {
                          setSignOffError(null);
                          setPendingSignOff({
                            entry: selectedEntry,
                            decision: "recheck_requested",
                          });
                        }}
                      >
                        <RotateCcw className="size-3" />
                        재검수 요청
                      </Button>
                    )}
                  </div>
                  {pendingSignOff && !readOnly && (
                    <div
                      data-testid="vault-signoff-confirm-panel"
                      className="flex flex-col gap-2 rounded-[var(--r-md,9px)] bg-[var(--sunk,var(--muted))] p-2.5 shadow-[inset_0_0_0_1px_var(--line,var(--border))]"
                    >
                      <div className="flex items-center justify-between gap-2 text-[11px]">
                        <span className="font-semibold">
                          대상: {pendingSignOff.entry.deliverable.filename}
                        </span>
                        <span className="font-mono text-muted-foreground">
                          {pendingSignOff.entry.deliverable.sha256.slice(0, 12)}
                        </span>
                      </div>
                      <input
                        type="text"
                        aria-label="창고 검수자 이름"
                        value={reviewerName}
                        onChange={(e) => setReviewerName(e.target.value)}
                        disabled={submitting}
                        placeholder="검수자 이름 (필수)"
                        className="h-7 rounded-[var(--r-md,9px)] border border-border bg-background px-2 text-xs"
                      />
                      <input
                        type="text"
                        aria-label="창고 검수 메모"
                        value={noteText}
                        onChange={(e) => setNoteText(e.target.value)}
                        disabled={submitting}
                        placeholder="검수 메모 (선택)"
                        className="h-7 rounded-[var(--r-md,9px)] border border-border bg-background px-2 text-xs"
                      />
                      {signOffError && (
                        <p role="alert" className="text-[11px] text-status-failed">
                          {signOffError}
                        </p>
                      )}
                      <div className="flex justify-end gap-1.5">
                        <Button
                          type="button"
                          size="xs"
                          variant="ghost"
                          disabled={submitting}
                          onClick={() => setPendingSignOff(null)}
                        >
                          취소
                        </Button>
                        <Button
                          type="button"
                          size="xs"
                          disabled={submitting || reviewerName.trim().length === 0}
                          onClick={() => {
                            void submitVaultSignOff();
                          }}
                        >
                          {pendingSignOff.decision === "approved"
                            ? "사람 확인 확정"
                            : "재검수 확정"}
                        </Button>
                      </div>
                    </div>
                  )}
                </div>
              )}

              {selectedEntry.deliverable.signOffHistory.length > 0 && (
                <div className="border-t border-border pt-3">
                  <p className="mb-1.5 font-semibold text-muted-foreground">검수 이력</p>
                  <ul className="flex flex-col gap-1.5">
                    {selectedEntry.deliverable.signOffHistory.map((record) => (
                      <li
                        key={`${record.signedAt}-${record.reviewer}-${record.decision}-${record.artifactSha256}`}
                        className="rounded-md bg-muted/40 px-2.5 py-1.5"
                      >
                        <span className="font-medium">{record.reviewer}</span> ·{" "}
                        <span>{record.decision === "approved" ? "확인 완료" : "재검수 요청"}</span>
                        {record.note && (
                          <p className="mt-0.5 text-muted-foreground">{record.note}</p>
                        )}
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </>
          ) : (
            <p className="text-muted-foreground">
              산출물을 선택하면 안전한 메타데이터를 표시합니다.
            </p>
          )}
        </aside>
      </div>
    </section>
  );
}
