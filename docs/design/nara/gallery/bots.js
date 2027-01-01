function iT({ dismiss: l, start: i, ...r }) {
  const c = r.width <= 890,
    u = r.width <= 652,
    [d, h] = React.useState(i),
    [detail, openDetail] = React.useState(() => SettingsDetail.entry(i)),
    back = () => openDetail(""),
    [x, j] = React.useState(!1),
    [p, y] = React.useState(""),
    g = (Z) =>
      Z === "accounts" && r.login
        ? r.login.provider
        : Z === "accounts" || Z === "links"
          ? c
            ? null
            : 0
          : null,
    [S, v] = React.useState(
      i === "devices" && currentScreen === "qr"
        ? "pair"
        : i === "devices" && currentScreen === "device"
          ? 0
          : d === "accounts" && currentScreen in jx
            ? jx[currentScreen]
            : g(d),
    ),
    k = React.useRef(c);
  React.useEffect(() => {
    k.current !== c &&
      (((d === "accounts" && !r.login) || d === "links") && v((Z) => Z ?? g(d)),
      u || j(!1),
      (k.current = c));
  }, [c]);
  const A = c && ["accounts", "links", "devices"].includes(d) && S !== null,
    z = { ...r, update: (Z) => r.replaceAccount(S, Z), focus: S, setFocus: v, narrow: c },
    [w, N] = settingsItems.find(([Z]) => Z === d),
    T = (Z) => {
      back(), h(Z), j(!1), y(""), v(g(Z));
    },
    D = settingsGroups
      .map(([Z, ...H]) => [
        Z,
        ...H.filter(([U, W]) =>
          (
            W +
            Z +
            ({
              updates: "나라 Nara CLI 도구 버전 자동 업데이트 확인 방식",
              accounts: providerNames.join(" ") + " 로그인 구독",
              devices: "폰 연결 QR 페어링",
              links: connectionTabs.join(" "),
              look: "테마 다크 라이트 표시 언어 한국어 English",
              noti: "웹 알림 앱 안 시스템 알림음 분류 전체 확인 필요 직접 선택 일반 대화 완료 실패 팩토리 자동화 모바일 구형 서버",
              voice:
                "말하기 받아쓰기 처리 위치 이 Mac 브라우저 연결 서버 외부 제공자 한국어 base.en 다국어 whisper",
              conversation: "자동 재시도 다시 시도 한도 이어가기 알림 다음 질문 보조 모델 추가 요청",
              about: "앱 정보 버전 오픈소스 고지 라이선스 개인정보 도움말 초기 설정 진단",
              safety: "실행 권한 상한 적용 범위 실제 허용 프로젝트 예외",
              privacy: "진단 자료 복사 통계 알림 손쉬운 사용 화면 기록 브라우저 검색 범위",
              server: "컴퓨터 제어 도우미 설정 열기 권한 초기화 새로고침",
              jobs: "작업 폴더 보관 즉시 정리 기간 7일 365일 업데이트",
            }[U] || "")
          )
            .toLowerCase()
            .includes(p.toLowerCase()),
        ),
      ])
      .filter((Z) => Z.length > 1);
  return e.jsxs(ModalDialog, {
    cls: joinClasses("config", isFullMode && "full", x && "showMenu"),
    label: "설정",
    dismiss: detail && d !== "about" ? back : l,
    children: [
      e.jsxs("nav", {
        className: "settingsnav",
        children: [
          isFullMode
            ? e.jsxs(e.Fragment, {
                children: [
                  e.jsxs("div", {
                    className: "lights",
                    children: [e.jsx("i", {}), e.jsx("i", {}), e.jsx("i", {})],
                  }),
                  e.jsx(Button, {
                    icon: rr,
                    className: "back",
                    onClick: l,
                    children: "앱으로 돌아가기",
                  }),
                ],
              })
            : e.jsxs("div", {
                className: "between",
                children: [e.jsx("h2", { children: "설정" }), u && CloseButton(l, "설정 닫기")],
              }),
          e.jsx(SearchInput, { value: p, set: y, hint: "설정 검색" }),
          e.jsxs("div", {
            className: "settingscroll",
            children: [
              D.map(([Z, ...H]) =>
                e.jsxs(
                  "div",
                  {
                    children: [
                      e.jsx("div", { className: "caption", children: Z }),
                      H.map(([U, W, q]) =>
                        e.jsxs(
                          Button,
                          {
                            icon: q,
                            size: 16,
                            active: d === U,
                            onClick: () => T(U),
                            children: [
                              W,
                              U === "updates" && e.jsx(UpdateStatus.Indicator, {
                                active: d === U,
                                status: UpdateStatus.available(r.network.releases),
                              }),
                            ],
                          },
                          U,
                        ),
                      ),
                    ],
                  },
                  Z,
                ),
              ),
              !D.length && e.jsx("small", { children: "검색 결과가 없어요." }),
            ],
          }),
        ],
      }),
      e.jsxs("div", {
        className: "setpage",
        children: [
          e.jsxs("div", {
            className: "modalhead",
            children: [
              (u || A || (detail && d !== "about")) &&
                e.jsx(Button, {
                  icon: dr,
                  title: detail && d !== "about" ? N + " 설정으로" : A ? "목록으로" : "설정 목록",
                  onClick: () => detail && d !== "about" ? back() : A ? v(null) : j(true),
                }),
              e.jsx("h2", { children: detail && d !== "about" ? SettingsDetail.pages[detail][1] : N }),
              e.jsx("span", { className: "grow" }),
              !isFullMode && CloseButton(l, "설정 닫기"),
            ],
          }),
          e.jsx(NetworkBanner, { network: r.network }),
          e.jsx(
            "div",
            {
              className: "setcontent " + (d === "conversation" ? "chatOptions" : d),
              inert: r.blocked,
              children: e.jsx(SettingsBody, { ...z, page: w, detail, openDetail, navigate: T }),
            },
            detail || d,
          ),
        ],
      }),
    ],
  });
}
