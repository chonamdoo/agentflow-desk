import {
  CheckCircle2,
  Clock,
  Crosshair,
  HelpCircle,
  Loader2,
  RefreshCw,
  RotateCcw,
  ShieldBan,
} from "lucide-react";
import { cn } from "@/lib/utils";
import {
  type AfRequestBannerKind,
  type AfRequestBannerRecord,
  pinnedTargetId,
} from "./af-request-banner-state";

type BannerToneAttr = "run" | "ok" | "eff" | "no" | "unk";

function bannerToneAttr(kind: Exclude<AfRequestBannerKind, "none">): BannerToneAttr {
  switch (kind) {
    case "requesting":
      return "run";
    case "accepted":
      return "ok";
    case "effective_unconfirmed":
      return "eff";
    case "rejected":
      return "no";
    case "unknown":
      return "unk";
  }
}

function BannerGlyph({ kind }: { kind: Exclude<AfRequestBannerKind, "none"> }) {
  switch (kind) {
    case "requesting":
      return <Loader2 className="size-4 animate-spin" aria-hidden="true" />;
    case "accepted":
      return <CheckCircle2 className="size-4" aria-hidden="true" />;
    case "effective_unconfirmed":
      return <Clock className="size-4" aria-hidden="true" />;
    case "rejected":
      return <ShieldBan className="size-4" aria-hidden="true" />;
    case "unknown":
      return <HelpCircle className="size-4" aria-hidden="true" />;
  }
}

function bannerHeading(banner: AfRequestBannerRecord): string {
  switch (banner.kind) {
    case "requesting":
      return "요청 중";
    case "accepted":
      return "접수됨";
    case "effective_unconfirmed":
      return "취소 중 · 저장 확인 대기";
    case "rejected":
      return `이번 요청 거절됨(${banner.exitCode ?? "?"})`;
    case "unknown":
      return "접수 여부 미확인";
    case "none":
      return "";
  }
}

function bannerClaim(banner: AfRequestBannerRecord, reachable: boolean): string {
  switch (banner.kind) {
    case "requesting":
      return "응답을 기다리고 있습니다. 기한 안에 답이 없으면 접수 여부 미확인으로 내려갑니다.";
    case "accepted":
      return "전원이 나가도 남습니다. 표지가 디스크에 내려갔습니다.";
    case "effective_unconfirmed":
      return "지금 효력은 있습니다. 전원이 나가도 남는 저장 확인은 아직 끝나지 않았습니다.";
    case "rejected":
      return "이 호출 하나만 처리되지 않았습니다. 다른 화면에서 낸 취소는 카드에 표시됩니다.";
    case "unknown":
      return reachable
        ? "지금은 표지가 없어요 · 다시 누르기 — 보드를 다시 읽어 확인하거나 같은 대상으로 다시 누르세요."
        : "연결이 끊겨 응답을 확인하지 못했습니다. 다시 연결되면 보드를 읽어 확인합니다.";
    case "none":
      return "";
  }
}

function targetDisplayLabel(banner: AfRequestBannerRecord): string {
  const id = banner.target.kind === "run" ? banner.target.run : `req:${banner.target.requestId}`;
  return `겨누는 대상 ${id} · ${banner.target.cardKey}`;
}

export function AfRequestBanner({
  banner,
  reachable,
  busy = false,
  onRetry,
  onReread,
}: {
  banner: AfRequestBannerRecord;
  reachable: boolean;
  busy?: boolean;
  onRetry: (banner: AfRequestBannerRecord) => void;
  onReread: () => void;
}) {
  if (banner.kind === "none") return null;

  const tone = bannerToneAttr(banner.kind);
  const canAct = banner.kind === "unknown" || banner.kind === "rejected";
  const targetId = pinnedTargetId(banner.target);

  return (
    <div
      role="status"
      data-testid="af-request-banner"
      data-banner-state={banner.kind}
      data-target={targetId}
      data-t={tone}
      className={cn("rm-b animate-rise mt-2.5")}
    >
      <span className="g">
        <BannerGlyph kind={banner.kind} />
      </span>
      <div className="min-w-0 flex-1">
        <div className="ti">{bannerHeading(banner)}</div>
        <p className="cl">{bannerClaim(banner, reachable)}</p>
        <div className="tg" data-testid="af-request-banner-target">
          <Crosshair className="size-3 shrink-0" aria-hidden="true" />
          <span>{targetDisplayLabel(banner)}</span>
        </div>
        {canAct && (
          <div className="mt-2.5 flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="af-request-banner-retry"
              disabled={!reachable || busy}
              onClick={() => onRetry(banner)}
              className="btn action sm"
            >
              <RotateCcw className="size-3 shrink-0" aria-hidden="true" />
              <span>같은 대상으로 다시 누르기</span>
            </button>
            <button
              type="button"
              data-testid="af-request-banner-reread"
              disabled={!reachable || busy}
              onClick={onReread}
              className="btn sm"
            >
              <RefreshCw className="size-3 shrink-0" aria-hidden="true" />
              <span>보드 다시 읽기</span>
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
