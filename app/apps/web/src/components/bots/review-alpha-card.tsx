import type { VerifiedScopeReceipt } from "@codeden/contracts";
import { AF_SURFACE_CARD, ToneBadge } from "./bot-design-tokens";

export interface ReviewAlphaCardProps {
  readonly receipt: VerifiedScopeReceipt;
}

const HEX_SHA_RE = /^[0-9a-f]{7,64}$/i;

function formatVerifiedSha(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed || trimmed === "no_git_sha") return "";
  if (HEX_SHA_RE.test(trimmed)) return ` · ${trimmed.slice(0, 7)}`;
  return "";
}

function formatCheckLabel(raw: string): string {
  return raw.replace(/^deliverable:/, "산출물 ").replace(/_/g, " ");
}

export function ReviewAlphaCard({ receipt }: ReviewAlphaCardProps) {
  return (
    <section
      data-testid="review-alpha-card"
      className={`flex flex-col gap-3 p-3.5 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 className="text-xs font-semibold text-foreground">검증 범위 요약</h3>
          <p className="text-[length:var(--t-2xs)] text-muted-foreground">
            확인된 항목과 직접 확인이 필요한 항목을 나누어 보여줍니다.
          </p>
        </div>
        <ToneBadge tone={receipt.unverifiedScope.length > 0 ? "needs" : "done"} glyph="shield">
          {receipt.unverifiedScope.length > 0 ? "추가 확인 필요" : "검증 완료"}
        </ToneBadge>
      </header>

      <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2">
        <div
          data-testid="review-alpha-verified"
          className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-2.5 text-[length:var(--t-2xs)]"
        >
          <span className="font-semibold text-[var(--done,var(--status-done))]">
            확인됨 ({receipt.verifiedScope.length})
          </span>
          {receipt.verifiedScope.length === 0 ? (
            <span className="text-muted-foreground">자동으로 확인된 항목이 아직 없습니다.</span>
          ) : (
            <ul className="flex flex-col gap-1 text-foreground">
              {receipt.verifiedScope.map((item) => (
                <li key={`${item.check}:${item.gitSha}`} className="leading-[1.45]">
                  • {formatCheckLabel(item.check)} — {item.result} ({item.environment}
                  {formatVerifiedSha(item.gitSha)})
                </li>
              ))}
            </ul>
          )}
        </div>

        <div
          data-testid="review-alpha-unverified"
          className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-2.5 text-[length:var(--t-2xs)]"
        >
          <span className="font-semibold text-[var(--needs,var(--status-needs))]">
            미확인 · 수동 확인 ({receipt.unverifiedScope.length})
          </span>
          {receipt.unverifiedScope.length === 0 ? (
            <span className="text-muted-foreground">미확인 항목이 없습니다.</span>
          ) : (
            <ul className="flex flex-col gap-1 text-foreground">
              {receipt.unverifiedScope.map((item) => (
                <li key={item.check} className="leading-[1.45]">
                  • {formatCheckLabel(item.check)} — {item.reason}
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </section>
  );
}
