const Z9 = [
  ["아침 코드 리뷰", "평일 오전 9시", "보리"],
  ["회의록 정리", "매주 월요일 오후 3시", "하루"],
  ["새 이슈 분류", "매일 오후 6시", "한결"],
];
function E9({ kind: l, values: i, set: r, botList: c, go: u, blocked: d }) {
  const h = l === "bots",
    [x, j] = React.useState(null),
    [p, y] = React.useState(!1),
    g = React.useRef(null),
    S = () => {
      var H;
      y(!1), j(null), (H = g.current) == null || H.focus();
    },
    [v, k] = React.useState(
      ["botDetail", "botPaused", "scheduleDetail", "schedulePaused"].includes(currentScreen) &&
        l === (currentScreen.startsWith("bot") ? "bots" : "schedule")
        ? 0
        : null,
    ),
    A = h ? c : i.plans || Z9,
    z = (H) =>
      i[l + "Pause" + H] ?? (H === 0 && currentScreen === (h ? "botPaused" : "schedulePaused"));
  if (v === null)
    return e.jsxs(e.Fragment, {
      children: [
        SettingsSection(
          h ? "내 봇" : "반복 일정",
          A.map(([H, U, W], q) =>
            e.jsx(
              SettingRow,
              {
                title: H,
                sub: h ? W : U + " · " + W,
                art: h
                  ? e.jsx(BotFace, { preset: resolveBotPreset(c, q) })
                  : e.jsx(Tu, { size: 19 }),
                onClick: () => k(q),
                children: e.jsx("span", {
                  className: z(q) ? "muted" : "okay",
                  children: z(q) ? "일시정지" : h ? "활성" : "예약됨",
                }),
              },
              H + q,
            ),
          ),
          e.jsx(Button, {
            onClick: () => u("newbot"),
            icon: Sa,
            className: "soft",
            children: h ? "새 봇" : "새 일정",
          }),
        ),
        h &&
          SettingsSection(
            "기본 동작",
            e.jsx(e.Fragment, {
              children: ["모델을 바꾸기 전 확인", "작업 중 받은 메시지를 순서대로 처리"].map(
                (H, U) =>
                  e.jsx(
                    SettingRow,
                    {
                      title: H,
                      children: e.jsx(ToggleSwitch, {
                        label: H,
                        on: i[H] ?? !0,
                        update: (W) => r(H, W),
                      }),
                    },
                    U,
                  ),
              ),
            }),
          ),
      ],
    });
  const [w, N, T, D] = A[v],
    Z = z(v);
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(Button, {
        icon: dr,
        onClick: () => {
          j(null), k(null);
        },
        children: h ? "내 봇" : "반복 일정",
      }),
      e.jsxs("div", {
        className: "identity",
        children: [
          h ? e.jsx(BotFace, { preset: resolveBotPreset(c, v) }) : e.jsx(Tu, { size: 28 }),
          e.jsxs("div", {
            children: [
              e.jsx("h2", { children: w }),
              e.jsx("small", { children: h ? T : N + " · " + T }),
            ],
          }),
          h &&
            e.jsxs(NaraControls.Button, {
              ref: g,
              className: "soft",
              disabled: d,
              "aria-expanded": x !== null,
              onClick: () => (x === null ? j(resolveBotPreset(c, v)) : S()),
              children: [e.jsx(wm, { size: 17 }), "캐릭터 변경"],
            }),
        ],
      }),
      h &&
        x !== null &&
        e.jsxs("div", {
          className: "profileEdit",
          children: [
            p &&
              e.jsx("p", {
                role: "alert",
                children: "캐릭터를 저장하지 못했어요. 다시 시도하세요.",
              }),
            e.jsx(BotPresetPicker, { value: x, disabled: d, apply: j }),
            e.jsxs("div", {
              className: "exActs",
              children: [
                e.jsx(Button, { onClick: S, children: "취소" }),
                e.jsx(Button, {
                  className: "primary",
                  disabled: d || x === resolveBotPreset(c, v),
                  onClick: () => {
                    try {
                      sessionStorage.setItem("nara-demo/profile/" + w, String(x)),
                        r("botSeed" + v, x),
                        S();
                    } catch {
                      y(!0);
                    }
                  },
                  children: "적용",
                }),
              ],
            }),
          ],
        }),
      SettingsSection(
        h ? "봇 상태" : "예약 상태",
        e.jsx(SettingRow, {
          title: Z ? "일시정지됨" : h ? "새 요청 받는 중" : "예약 실행 켜짐",
          sub: Z
            ? h
              ? "다시 켜면 이 봇이 새 요청을 받아요."
              : "다시 켜면 다음 예약 시각부터 실행해요."
            : h
              ? "일시정지해도 진행 중인 작업과 대화 기록은 유지돼요."
              : "이 일정의 다음 실행부터 멈춰요. 진행 중인 작업은 계속돼요.",
          children: e.jsx(Button, {
            disabled: d,
            className: "soft pauseOne",
            icon: Z ? gI : jI,
            size: 14,
            onClick: () => r(l + "Pause" + v, !Z),
            children: Z ? "다시 켜기" : "일시정지",
          }),
        }),
      ),
      h && D
        ? SettingsSection(
            "연결",
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(SettingRow, { title: "실행 기기", children: D.machine }),
                e.jsxs(SettingRow, {
                  title: "모델",
                  sub: D.model,
                  children: [D.agent, " · ", D.account],
                }),
                e.jsx(SettingRow, {
                  title: "권한",
                  sub: D.approval,
                  children: D.rights.join(" · ") || "없음",
                }),
              ],
            }),
          )
        : h
          ? SettingsSection(
              "연결",
              e.jsxs(e.Fragment, {
                children: [
                  e.jsx(SettingRow, {
                    title: "모델",
                    sub: providerModels[0][0],
                    children: "Codex",
                  }),
                  e.jsx(SettingRow, { title: "메신저", sub: "개발팀 채널", children: "Slack" }),
                ],
              }),
            )
          : SettingsSection(
              "실행 기록",
              e.jsxs(e.Fragment, {
                children: [
                  e.jsx(SettingRow, {
                    title: "최근 실행",
                    sub: "오늘 오전 9시 · 2분 14초",
                    children: "완료",
                  }),
                  e.jsx(SettingRow, { title: "다음 실행", children: Z ? "예약 보류" : N }),
                ],
              }),
            ),
    ],
  });
}
