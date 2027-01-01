import { useQuery } from "@tanstack/react-query";
import { ChevronDown, ScanEye } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { serverOrigin, useClient } from "@/lib/api";
import type { BrowserChannel } from "@/lib/api/feature-apis";
import { useI18n } from "@/lib/i18n";
import { decisionBots, decisionModels, runBoxing, runVisualDecision } from "./visual-decision";

const selectClass = "h-8 min-w-0 rounded-md border border-border bg-background px-2 text-xs";

export function VisualDecisionPanel({
  sessionId,
  tabId,
  blocked,
  viewer,
  localPage,
}: {
  localPage: boolean;
  viewer: BrowserChannel;
  sessionId: string;
  tabId: string;
  blocked: boolean;
}) {
  const client = useClient();
  const { lang, t } = useI18n();
  const ko = lang === "ko";
  const [open, setOpen] = useState(false);
  const [mode, setMode] = useState("direction");
  const game = localPage && mode !== "direction";
  const live = game && mode === "live";
  const local = game && (live || mode === "local");
  const [botId, setBot] = useState("");
  const [modelId, setModel] = useState("");
  const [effort, setEffort] = useState("");
  const [goal, setGoal] = useState("");
  const [status, setStatus] = useState("");
  const [phase, setPhase] = useState<"idle" | "waiting" | "applying">("idle");
  const current = useRef<AbortController | null>(null);
  const bindPanel = useCallback((panel: HTMLDivElement | null) => {
    if (!panel) current.current?.abort();
  }, []);
  const bots = useQuery({
    queryKey: ["decision-bots"],
    queryFn: ({ signal }) => decisionBots(serverOrigin, signal),
    enabled: open && !local,
    retry: false,
    refetchOnWindowFocus: false,
  });
  const models = useQuery({
    queryKey: ["decision-models", botId],
    queryFn: ({ signal }) => decisionModels(serverOrigin, botId, signal),
    enabled: open && !local && !!botId,
    retry: false,
    refetchOnWindowFocus: false,
  });
  const key = (m: { accountId: string; model: string; provider: string }) =>
    [m.provider, m.accountId, m.model].map(encodeURIComponent).join("/");
  const options = models.data?.filter((m) =>
    game ? Boolean(m.supportsBoxing) : Boolean(m.supportsHorizontal),
  );
  const selected = options?.find((m) => key(m) === modelId);
  const busy = phase !== "idle";
  const canRun =
    !blocked &&
    (local || (!!goal.trim() && !!selected && bots.data?.some((b) => b.botId === botId)));
  async function run() {
    if (!canRun || current.current) return;
    const controller = new AbortController();
    current.current = controller;
    let applying = false;
    let confirmed = 0;
    const offConnection = viewer.onConnection((state) => {
      if (!applying && state !== "open") controller.abort();
    });
    const offMessage = viewer.onMessage((message) => {
      if (!applying && message.type === "dialogs" && message.dialogs.length > 0) controller.abort();
    });
    setPhase("waiting");
    setStatus(ko ? "모델 응답 대기 중" : "Waiting for the model");
    try {
      if (game) {
        if (!local && !selected) return;
        const count = await runBoxing(
          client.browser,
          { sessionId, tabId },
          local || !selected
            ? undefined
            : {
                sessionId,
                tabId,
                origin: serverOrigin,
                model: selected,
                botId,
                effort,
                goal: goal.trim(),
              },
          controller.signal,
          (step, sent, move) => {
            confirmed = sent;
            if (!live) viewer.watch();
            setStatus(
              ko ? `${step}단계 · ${move} · 입력 ${sent}회` : `${step} · ${move} · ${sent} sent`,
            );
          },
          live,
        );
        setStatus(ko ? `종료 · 입력 ${count}회 확인` : `Finished · ${count} sent`);
        return;
      }
      if (!selected) return;
      const result = await runVisualDecision(
        client.browser,
        {
          sessionId,
          tabId,
          origin: serverOrigin,
          model: selected,
          botId,
          effort,
          goal: goal.trim(),
        },
        controller.signal,
        () => {
          applying = true;
          setPhase("applying");
          setStatus(ko ? "화면 재확인 중" : "Checking the page");
        },
      );
      if (!controller.signal.aborted) {
        if (result.sent) viewer.watch();
        const labels = ko
          ? {
              jab: "잽",
              cross: "스트레이트",
              block: "방어",
              left: "왼쪽",
              right: "오른쪽",
              wait: "대기",
              stop: "중단",
            }
          : {
              jab: "Jab",
              cross: "Cross",
              block: "Block",
              left: "Left",
              right: "Right",
              wait: "Wait",
              stop: "Stop",
            };
        setStatus(
          labels[result.choice] +
            " · " +
            (result.sent
              ? ko
                ? "방향키 1회 전송"
                : "Arrow key sent once"
              : ko
                ? "입력 없음"
                : "No input"),
        );
      }
    } catch (error) {
      const reason = error instanceof Error ? error.message : "";
      if (game) {
        if (reason === "invalid_visual_decision") {
          setStatus(
            ko
              ? "응답 형식이 맞지 않거나 화면을 볼 수 없습니다 · 다시 부르지 않았습니다. 직접 선택하거나 그림을 볼 수 있는 모델을 고르세요."
              : "Invalid reply format or model cannot view images · not retried. Choose manually or pick a vision-capable model.",
          );
          return;
        }
        if (reason === "video_unavailable") {
          setStatus(ko ? "새 영상 프레임을 확인할 수 없습니다" : "Fresh video frames unavailable");
          return;
        }
        if (reason === "game_inactive") {
          setStatus(
            ko
              ? `경기 화면 없음 · 입력 ${confirmed}회 확인`
              : `No active game · ${confirmed} confirmed`,
          );
          return;
        }
        if (reason === "stale_observation") {
          setStatus(
            ko
              ? `탭 또는 입력 상태 변경 · ${confirmed}회 확인`
              : `Page or input changed · ${confirmed} confirmed`,
          );
          return;
        }
        const message = controller.signal.aborted
          ? local
            ? ko
              ? "취소"
              : "Canceled"
            : ko
              ? "입력 취소 · 봇 응답은 계속될 수 있습니다"
              : "Canceled · bot may still respond"
          : error instanceof DOMException && error.name === "TimeoutError"
            ? ko
              ? "시간 초과"
              : "Timed out"
            : reason === "game_unavailable"
              ? ko
                ? "게임 주소 설정 필요"
                : "Configure game URL"
              : reason === "local_model_unavailable"
                ? ko
                  ? "로컬 모델 응답 오류"
                  : "Local model error"
                : ko
                  ? "중단"
                  : "Interrupted";
        setStatus(message + (ko ? ` · 확인된 입력 ${confirmed}회` : ` · ${confirmed} confirmed`));
      } else if (controller.signal.aborted)
        setStatus(
          ko
            ? "입력 취소됨 · 봇 응답은 계속될 수 있습니다"
            : "Input canceled · the bot may still reply",
        );
      else if (reason === "sensitive_page")
        setStatus(
          ko
            ? "민감한 입력란이 있어 화면을 보내지 않았습니다"
            : "Sensitive fields detected. Screen not shared.",
        );
      else if (
        reason === "stale_observation" ||
        (!applying && error instanceof DOMException && error.name === "TimeoutError")
      )
        setStatus(
          ko ? "화면 변경 또는 시간 초과 · 입력 없음" : "Page changed or expired · no input",
        );
      else if (reason === "invalid_visual_decision")
        setStatus(
          ko
            ? "응답 형식이 맞지 않거나 화면을 볼 수 없습니다 · 다시 부르지 않았습니다. 직접 선택하거나 그림을 볼 수 있는 모델을 고르세요."
            : "Invalid reply format or model cannot view images · not retried. Choose manually or pick a vision-capable model.",
        );
      else if (applying)
        setStatus(
          ko ? "전송 여부 미확인 · 화면을 확인하세요" : "Delivery unknown · check the page",
        );
      else setStatus(ko ? "판단 실패 · 입력 없음" : "Decision failed · no input");
    } finally {
      offConnection();
      offMessage();
      current.current = null;
      setPhase("idle");
    }
  }
  if (client.kind !== "http") return null;
  return (
    <div
      className="shrink-0 border-b border-border px-2 py-1 text-xs"
      ref={bindPanel}
      data-testid="visual-decision"
    >
      <Button
        variant="ghost"
        size="sm"
        className="w-full justify-start gap-2"
        aria-expanded={open}
        disabled={busy}
        onClick={() => setOpen(!open)}
      >
        <ScanEye className="size-4" />
        {localPage
          ? ko
            ? "화면 판단 및 게임 조작"
            : "Visual decisions and games"
          : ko
            ? "화면 보고 방향 선택"
            : "Choose a direction"}
        <ChevronDown className="ml-auto size-3.5" />
      </Button>
      {open && (
        <div className="grid min-w-0 gap-2 px-1 pb-2">
          {localPage && (
            <select
              className={selectClass}
              data-testid="decision-mode"
              aria-label={ko ? "실행 방식" : "Mode"}
              disabled={busy}
              value={mode}
              onChange={(e) => {
                setMode(e.target.value);
                setStatus("");
                setModel("");
                setEffort("");
              }}
            >
              <option value="direction">{ko ? "방향키 한 번" : "Single direction"}</option>
              <option value="plan">
                {ko ? "복싱 · 구독 모델의 연속 동작" : "Boxing · subscription sequence"}
              </option>
              <option value="live">{ko ? "복싱 · 실시간 영상 제어" : "Boxing · live video"}</option>
              <option value="local">
                {ko ? "복싱 · 로컬 모델로 매번 판단" : "Boxing · local vision per step"}
              </option>
            </select>
          )}
          {game ? (
            <p className="text-muted-foreground">
              {live
                ? ko
                  ? "매 단계에서 연속된 두 장면을 로컬 모델에 보냅니다. 최대 8단계 동안 A·D·Space만 입력합니다."
                  : "Send two successive frames per step to local vision. Up to 8 steps using A, D or Space."
                : local
                  ? ko
                    ? "지정한 게임 화면을 매번 로컬 모델에 보냅니다. 최대 8단계 동안 A·D·Space만 입력합니다."
                    : "Send each game frame to local vision. Up to 8 steps using A, D or Space."
                  : ko
                    ? "첫 화면을 봇 대화에 저장하고 모델에 보냅니다. 받은 순서대로 A·D·Space를 최대 8회 입력합니다."
                    : "Save and send one frame to the bot. Play up to 8 planned A, D or Space keys."}
            </p>
          ) : (
            <p className="text-muted-foreground">
              {ko
                ? "현재 탭 화면 한 장을 선택한 봇 대화에 저장하고 모델에 보냅니다. 좌우 키만 한 번 보낼 수 있습니다."
                : "One tab screenshot is saved in the bot chat and sent to the model. Only one left or right key is allowed."}
            </p>
          )}
          {!local && (
            <>
              <div className="grid grid-cols-2 gap-2">
                <select
                  className={selectClass}
                  aria-label={ko ? "봇" : "Bot"}
                  disabled={busy}
                  value={botId}
                  data-testid="decision-bot"
                  onChange={(e) => {
                    setBot(e.target.value);
                    setModel("");
                    setEffort("");
                    setStatus("");
                  }}
                >
                  <option value="">{ko ? "봇 선택" : "Select bot"}</option>
                  {bots.data?.map((b) => (
                    <option key={b.botId} value={b.botId}>
                      {b.displayName}
                    </option>
                  ))}
                </select>
                <select
                  className={selectClass}
                  aria-label={ko ? "모델" : "Model"}
                  disabled={busy || !botId || models.isFetching}
                  value={modelId}
                  data-testid="decision-model"
                  onChange={(e) => {
                    setModel(e.target.value);
                    setEffort("");
                    setStatus("");
                  }}
                >
                  <option value="">
                    {models.isFetching
                      ? t("automations.problem.loading")
                      : ko
                        ? "구독 모델 선택"
                        : "Select subscription"}
                  </option>
                  {options?.map((m) => (
                    <option key={key(m)} value={key(m)}>
                      {m.model}
                      {m.accountId.startsWith("host:") ? "" : ` · ${m.accountId}`}
                    </option>
                  ))}
                </select>
              </div>
              {bots.isError || models.isError ? (
                <span>{ko ? "목록을 불러오지 못했습니다" : "Could not load options"}</span>
              ) : bots.data?.length === 0 ? (
                <span>{ko ? "먼저 봇을 만들어 주세요" : "Create a bot first"}</span>
              ) : botId && options?.length === 0 ? (
                <span>
                  {ko
                    ? "그림을 볼 수 있는 구독 모델이 없습니다. 그림을 볼 수 있는 모델을 선택해 주세요."
                    : "No vision-capable subscription model available. Select a model that can view images."}
                </span>
              ) : null}
              <div className="flex gap-2">
                <Input
                  className="h-8 min-w-0 flex-1"
                  data-testid="decision-goal"
                  aria-label={ko ? "선택 기준" : "Goal"}
                  placeholder={
                    game
                      ? ko
                        ? "예. 잽과 스트레이트를 번갈아 쳐"
                        : "Alternate punches"
                      : ko
                        ? "예. 초록색이 있는 쪽을 선택해"
                        : "Choose the side with green"
                  }
                  maxLength={500}
                  value={goal}
                  disabled={busy}
                  onChange={(e) => {
                    setGoal(e.target.value);
                    setStatus("");
                  }}
                />
                {!!selected?.efforts.length && (
                  <select
                    className={selectClass}
                    data-testid="decision-effort"
                    aria-label={ko ? "추론 강도" : "Effort"}
                    disabled={busy}
                    value={effort}
                    onChange={(e) => {
                      setEffort(e.target.value);
                      setStatus("");
                    }}
                  >
                    <option value="">{ko ? "기본 강도" : "Default"}</option>
                    {selected.efforts.map((e) => (
                      <option key={e} value={e}>
                        {e}
                      </option>
                    ))}
                  </select>
                )}
              </div>
            </>
          )}
          <div className="flex min-h-9 items-center gap-2">
            <span role="status" className="min-w-0 flex-1 text-muted-foreground">
              {status}
            </span>
            {busy ? (
              <Button
                size="sm"
                variant="outline"
                disabled={phase === "applying"}
                onClick={() => current.current?.abort()}
              >
                {ko ? "입력 취소" : "Cancel input"}
              </Button>
            ) : (
              <Button
                size="sm"
                data-testid="decision-run"
                disabled={!canRun}
                onClick={() => void run()}
              >
                {game ? (ko ? "연속 실행" : "Play sequence") : ko ? "한 번 실행" : "Run once"}
              </Button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
