import { RotateCw } from "lucide-react";
import { Button } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { tonePillStyle, toneSurfaceStyle } from "../bot-design-tokens";

type Notice = "expired" | "gone" | "unauthorized" | "forbidden" | "error" | "loading";

function copy(state: Notice, ko: boolean) {
  switch (state) {
    case "expired":
      return {
        title: ko ? "미리보기 만료" : "Preview expired",
        message: ko ? "표시 유효 시간이 지났습니다" : "This preview has expired.",
        detail: ko
          ? "절전 복귀 또는 잔여 시간 만료로 본문을 즉시 숨겼습니다. 추가 폴링 요청은 보내지 않았습니다."
          : "The content is hidden. Reopen to request a fresh preview.",
      };
    case "loading":
      return {
        title: ko ? "불러오는 중" : "Loading",
        message: ko ? "페이지를 불러오는 중..." : "Loading page...",
      };
    case "unauthorized":
      return {
        title: ko ? "다시 로그인 필요" : "Authentication required",
        message: ko
          ? "인증이 만료되어 미리보기를 열 수 없습니다"
          : "Authentication expired. Sign in again to open this preview.",
        detail: ko
          ? "세션을 다시 연결하거나 로그인한 뒤 다시 시도해 주세요."
          : "Reconnect your session or sign in again, then retry.",
      };
    case "forbidden":
      return {
        title: ko ? "접근 권한 없음" : "Access denied",
        message: ko
          ? "미리보기를 열 권한이 없습니다"
          : "You do not have permission to open this preview.",
        detail: ko
          ? "승인된 대화 또는 허용된 기기 권한으로 다시 확인해 주세요."
          : "Verify your session permission or retry from an approved device.",
      };
    case "gone":
    case "error":
      return {
        title: ko ? "표시 차단 · 오류" : "Preview blocked",
        message:
          (ko ? "미리보기를 열 수 없습니다" : "Cannot open preview") +
          (state === "gone" ? " (HTTP 410)" : ""),
        detail:
          state === "gone"
            ? ko
              ? "만료되거나 철회된 페이지입니다."
              : "This page expired or was revoked."
            : undefined,
      };
  }
}

export function StoredPageNotice({
  state,
  error,
  onClose,
  onRetry,
}: {
  state: Notice;
  error?: string;
  onClose: () => void;
  onRetry: () => void;
}) {
  const { lang, t } = useI18n();
  const ko = lang === "ko";
  const text = copy(state, ko);
  const expired = state === "expired";
  const loading = state === "loading";
  const tone = expired ? "needs" : loading ? "idle" : "failed";
  return (
    <section
      role={loading ? "status" : "alert"}
      data-testid={`stored-page-${state === "gone" ? "error" : state}`}
      className="flex min-w-0 flex-col gap-(--s4u) rounded-lg border border-line bg-s1 p-(--s5u) text-fg"
    >
      <div className="flex flex-wrap items-center justify-between gap-(--s2u)">
        <h2 className="text-sm font-semibold">{text.title}</h2>
        <span
          className="rounded-full px-(--s2_5u) py-(--s1u) font-mono text-xs font-semibold"
          style={tonePillStyle(tone)}
        >
          {state === "gone"
            ? "error · 410"
            : state === "unauthorized"
              ? "error · 401"
              : state === "forbidden"
                ? "error · 403"
                : state}
        </span>
      </div>
      {loading ? (
        <>
          <span className="text-xs text-fg3">{text.message}</span>
          <div aria-hidden="true" className="flex flex-col gap-(--s2u)">
            {["w-3/5", "w-5/6", "w-2/5"].map((width) => (
              <div key={width} className={`${width} h-(--s3u) rounded-full bg-s2`} />
            ))}
          </div>
        </>
      ) : (
        <div
          className="flex flex-col gap-(--s1u) rounded-lg px-(--s3u) py-(--s2_5u) text-[length:var(--t-ui)] wrap-anywhere"
          style={toneSurfaceStyle()}
        >
          <strong>{text.message}</strong>
          <span>{text.detail ?? error}</span>
        </div>
      )}
      <div className="flex flex-wrap gap-(--s2u)">
        {!loading && (
          <Button
            type="button"
            size="lg"
            variant={expired ? "default" : "outline"}
            onClick={onRetry}
          >
            {expired && <RotateCw aria-hidden="true" />}
            {expired ? (ko ? "다시 열기" : "Reopen") : t("update.retry")}
          </Button>
        )}
        {!expired && (
          <Button
            type="button"
            variant="outline"
            size="lg"
            data-testid="close-page-viewer-btn"
            onClick={onClose}
          >
            {t("common.close")}
          </Button>
        )}
      </div>
    </section>
  );
}
