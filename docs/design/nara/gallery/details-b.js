function f4() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("");
  return e.jsxs(FormSection, {
    title: "문서 찾기 도구가 연결되지 않았어요",
    children: [
      e.jsx(FormNotice, { children: "그대로 보내면 그 도구 없이 답해요." }),
      r && e.jsx(FormNotice, { children: r }),
      l &&
        e.jsxs("div", {
          className: "unit",
          children: [
            e.jsx(FormItem, { title: "연결 상태", sub: "응답 없음 · 마지막 연결 12분 전" }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => c("다시 연결을 확인했어요. 아직 응답이 없어요."),
                children: "다시 확인",
              }),
            }),
          ],
        }),
      e.jsxs(FormActions, {
        children: [
          e.jsx(NaraControls.Button, { type: "button", onClick: () => i(!l), children: "상태 보기" }),
          e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => c("문서 찾기 도구 없이 요청을 보냈어요."),
            children: "그대로 보내기",
          }),
        ],
      }),
    ],
  });
}
function y4() {
  const [l, i] = React.useState("");
  return e.jsxs(FormSection, {
    title: "겹쳐서 미뤘어요",
    children: [
      e.jsx("p", { children: "변경안 484와 같은 파일을 고쳐요. 그 변경안이 끝나면 다시 해요." }),
      l && e.jsx(FormNotice, { children: l }),
      e.jsxs(FormActions, {
        children: [
          e.jsx(NaraControls.Button, {
            type: "button",
            onClick: () => i("대기 중인 작업: 저장 오류 문구 다듬기"),
            children: "작업 보기",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => i("변경안 484: 저장 처리 파일 수정 진행 중"),
            children: "변경안 열기",
          }),
        ],
      }),
    ],
  });
}
function v4() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("70000"),
    [u, d] = React.useState(""),
    h = () => {
      const x = Number(r.replace(/,/g, "").trim());
      if (!x || x <= 50400) return d("현재 사용액 50,400원보다 큰 금액을 입력해 주세요.");
      i(!1), d("월 예산을 " + x.toLocaleString("ko-KR") + "원으로 바꿨어요.");
    };
  return e.jsxs(FormSection, {
    title: "이번 달 예산을 넘었어요",
    children: [
      e.jsx(FormNotice, { children: "50,400원 / 50,000원. 새 일을 멈췄어요." }),
      u && e.jsx(FormNotice, { children: u }),
      l
        ? e.jsxs("div", {
            className: "unit",
            children: [
              e.jsx(FormInput, { label: "새 월 한도 (원)", value: r, onChange: c }),
              e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, { type: "button", onClick: () => i(!1), children: "취소" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    onClick: h,
                    children: "저장",
                  }),
                ],
              }),
            ],
          })
        : e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () =>
                  d(
                    "우리집 모델로 이어가도록 바꿨어요. 비용은 들지 않지만 기능이 제한될 수 있어요.",
                  ),
                children: "우리집 모델로",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => i(!0),
                children: "한도 바꾸기",
              }),
            ],
          }),
    ],
  });
}
function kr({ mode: l }) {
  const [i, r] = React.useState(l),
    [c, u] = React.useState(""),
    [d, h] = React.useState(""),
    [x, j] = React.useState({
      storeApi: "",
      signPass: "",
      signAlias: "",
      errToken: "",
      payKey: "",
      teamId: "",
      webhook: "",
      memo: "",
    }),
    [p, y] = React.useState(!1),
    [g, S] = React.useState(""),
    [v, k] = React.useState(""),
    [A, z] = React.useState(1);
  if (i === "saved")
    return e.jsxs(FormSection, {
      title: "보안 저장됨 · 원문 비공개",
      children: [
        e.jsx(FormNotice, { children: "원문은 숨겼고 AI에는 저장 완료 사실만 전달했어요." }),
        e.jsx(FormItem, {
          title: "저장된 항목",
          sub: A === 8 ? "필수 6개 포함 암호화 저장" : "스토어 배포 키 암호화 저장",
        }),
        e.jsx(FormItem, { title: "보관 방식", sub: "24시간 후 자동 만료 · 원문 비공개" }),
        v && e.jsx(FormNotice, { children: v }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => k("암호화 저장 상태를 다시 확인했어요. 원문은 노출되지 않아요."),
            children: "저장 상태 확인",
          }),
        }),
      ],
    });
  if (i === "rejected")
    return e.jsxs(FormSection, {
      title: "거절됨",
      children: [
        e.jsx(FormNotice, {
          children: "스토어 배포 키 요청을 거절했어요. 값은 저장하지 않았어요.",
        }),
        e.jsx(FormInput, { label: "거절 사유 (선택)", value: v, onChange: k }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () =>
              S(v.trim() ? "사유를 기록했어요: " + v.trim() : "거절 상태를 기록했어요."),
            children: "사유 남기기",
          }),
        }),
        g && e.jsx(FormNotice, { children: g }),
      ],
    });
  if (i === "closed")
    return e.jsxs(FormSection, {
      title: "요청 종료됨",
      children: [
        e.jsx(FormNotice, { children: "해당 작업이 끝나 더 이상 값을 받지 않아요." }),
        v && e.jsx("p", { children: v }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => k("배포 작업 종료와 함께 입력 창을 닫았어요."),
            children: "기록 보기",
          }),
        }),
      ],
    });
  if (i === "expired")
    return e.jsxs(FormSection, {
      title: "시간 초과",
      children: [
        e.jsx(FormNotice, { children: "24시간 안에 입력되지 않아 요청이 만료됐어요." }),
        v && e.jsx(FormNotice, { children: v }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => k("만료된 요청은 다시 열 수 없어요. 대화에서 새 요청을 받아 주세요."),
            children: "다시 요청 안내",
          }),
        }),
      ],
    });
  if (i === "no_permission")
    return e.jsxs(FormSection, {
      title: "스토어 배포 키를 넣어 주세요",
      children: [
        e.jsx(FormNotice, {
          children: "이 비밀 값은 소유자만 넣을 수 있어요. 소유자의 기기에서 넣어 주세요.",
        }),
        p &&
          e.jsxs("div", {
            className: "unit",
            children: [
              e.jsx(FormItem, { title: "현재 권한", sub: "참여자" }),
              e.jsx(FormItem, { title: "필요 권한", sub: "소유자" }),
              e.jsx(FormItem, { title: "처리 방법", sub: "소유자 기기에서 입력해 주세요." }),
            ],
          }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => y(!p),
            children: "권한 안내 보기",
          }),
        }),
      ],
    });
  if (i === "readonly_device")
    return e.jsxs(FormSection, {
      title: "스토어 배포 키를 넣어 주세요",
      children: [
        e.jsx(FormNotice, {
          children: "이 기기는 보기만 할 수 있어요. 비밀 값은 허용한 기기에서 넣어 주세요.",
        }),
        p &&
          e.jsxs("div", {
            className: "unit",
            children: [
              e.jsx(FormItem, { title: "현재 기기", sub: "보기 전용" }),
              e.jsx(FormItem, {
                title: "처리 방법",
                sub: "허용한 Mac 또는 등록된 기기에서 입력해 주세요.",
              }),
            ],
          }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => y(!p),
            children: "기기 권한 보기",
          }),
        }),
      ],
    });
  if (i === "history")
    return e.jsxs(FormSection, {
      title: "스토어 배포 키를 넣어 주세요",
      children: [
        e.jsx(FormNotice, {
          children:
            "지난 기록에서 다시 보여 준 요청이에요. 필요하면 AI에게 다시 요청해 달라고 해 주세요.",
        }),
        v && e.jsx(FormNotice, { children: v }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => k("지난 요청은 보안상 다시 열지 않아요. 대화에서 새로 요청해 주세요."),
            children: "다시 요청 안내",
          }),
        }),
      ],
    });
  if (i === "disabled")
    return e.jsxs(FormSection, {
      title: "스토어 배포 키를 넣어 주세요",
      children: [
        e.jsx(FormNotice, {
          children: "비밀 값 요청 받기를 꺼 두었어요. 설정의 비밀 값에서 다시 켤 수 있어요.",
        }),
        p &&
          e.jsxs("div", {
            className: "unit",
            children: [
              e.jsx(FormItem, {
                title: "설정 위치",
                sub: "설정 · 권한과 안전 · 휴대폰에서 허용할 작업",
              }),
              e.jsx(FormItem, { title: "항목", sub: "비밀 값 입력" }),
            ],
          }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => y(!p),
            children: "설정 위치 보기",
          }),
        }),
      ],
    });
  if (i === "eight") {
    const N = () => {
      const T = ly.filter((D) => D.required && !x[D.key].trim()).length;
      if (T > 0) return S("필수 비밀 값 " + T + "개를 더 입력해 주세요.");
      j({
        storeApi: "",
        signPass: "",
        signAlias: "",
        errToken: "",
        payKey: "",
        teamId: "",
        webhook: "",
        memo: "",
      }),
        z(8),
        S(""),
        r("saved");
    };
    return e.jsxs(FormSection, {
      title: "비밀 값 여덟 개를 넣어 주세요",
      hint: "배포 · 오류 보고 · 결제 확인",
      children: [
        e.jsx("p", {
          children:
            "아래 칸에 넣으면 저장소로 바로 가고, AI는 원문을 볼 수 없어요. 24시간 후 자동 만료 · 암호화 저장",
        }),
        ly.map((T) =>
          e.jsxs(
            NaraControls.Label,
            {
              children: [
                T.label,
                e.jsx(NaraControls.Input, {
                  type: T.masked ? "password" : "text",
                  value: x[T.key],
                  onChange: (D) => {
                    j((Z) => ({ ...Z, [T.key]: D.target.value })), S("");
                  },
                }),
              ],
            },
            T.key,
          ),
        ),
        g && e.jsx(FormNotice, { children: g }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => {
                j({
                  storeApi: "",
                  signPass: "",
                  signAlias: "",
                  errToken: "",
                  payKey: "",
                  teamId: "",
                  webhook: "",
                  memo: "",
                }),
                  r("rejected");
              },
              children: "거절",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: N,
              children: "보안 저장",
            }),
          ],
        }),
      ],
    });
  }
  const w = () => {
    if (!c.trim()) return S("API 키를 입력해 주세요.");
    u(""), h(""), z(1), S(""), r("saved");
  };
  return e.jsxs(FormSection, {
    title: "스토어 배포 키를 넣어 주세요",
    children: [
      e.jsx("p", {
        children:
          "5% 배포를 실행하려면 스토어 계정의 API 키가 필요해요. 아래 칸에 넣으면 저장소로 바로 가고, AI는 원문을 볼 수 없어요.",
      }),
      e.jsxs(NaraControls.Label, {
        children: [
          "API 키",
          e.jsx(NaraControls.Input, {
            type: "password",
            value: c,
            onChange: (N) => {
              u(N.target.value), S("");
            },
          }),
        ],
      }),
      e.jsx(FormInput, { label: "결과를 받을 이메일 (선택)", value: d, onChange: h }),
      e.jsx("small", { children: "24시간 후 자동 만료 · 암호화 저장" }),
      p &&
        e.jsx("div", {
          className: "unit",
          children: e.jsx("p", {
            children: "스토어 콘솔의 배포 키 메뉴에서 발급한 값을 붙여 넣어 주세요.",
          }),
        }),
      g && e.jsx(FormNotice, { children: g }),
      e.jsxs(FormActions, {
        children: [
          e.jsx(NaraControls.Button, { type: "button", onClick: () => y(!p), children: "설정 페이지 안내" }),
          e.jsx(NaraControls.Button, {
            type: "button",
            onClick: () => {
              u(""), h(""), r("rejected");
            },
            children: "거절",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: w,
            children: "보안 저장",
          }),
        ],
      }),
    ],
  });
}
function I4({ index: l }) {
  switch (l) {
    case 0:
      return e.jsx(l4, {});
    case 1:
      return e.jsx(lC, {});
    case 2:
      return e.jsx(iC, {});
    case 3:
      return e.jsx(aC, { extraHistory: [] });
    case 166:
      return e.jsx(C4, {});
    case 167:
      return e.jsx(iy, { initialBanner: !1 });
    case 318:
      return e.jsx(i4, {});
    case 319:
      return e.jsx(iy, { initialBanner: !0 });
    case 320:
      return e.jsx(oC, {});
    case 321:
      return e.jsx(a4, {});
    case 322:
      return e.jsx(r4, {});
    case 323:
      return e.jsx(c4, {});
    case 324:
      return e.jsx(o4, {});
    case 397:
      return e.jsx(d4, {});
    case 398:
      return e.jsx(u4, {});
    case 399:
      return e.jsx(h4, {});
    case 400:
      return e.jsx(x4, {});
    case 401:
      return e.jsx(j4, {});
    case 402:
      return e.jsx(p4, {});
    case 403:
      return e.jsx(m4, {});
    case 404:
      return e.jsx(b4, {});
    case 405:
      return e.jsx(g4, {});
    case 406:
      return e.jsx(Tm, { names: ["은행 연결이 끊겼어요", "검사를 다시 실행하지 못했어요"] });
    case 465:
      return e.jsx(f4, {});
    case 469:
      return e.jsx(cC, {});
    case 470:
      return e.jsx(y4, {});
    case 471:
      return e.jsx(v4, {});
    case 538:
      return e.jsx(kr, { mode: "single" });
    case 539:
      return e.jsx(kr, { mode: "eight" });
    case 540:
      return e.jsx(kr, { mode: "no_permission" });
    case 541:
      return e.jsx(kr, { mode: "readonly_device" });
    case 542:
      return e.jsx(kr, { mode: "history" });
    case 543:
      return e.jsx(kr, { mode: "disabled" });
    case 544:
      return e.jsx(kr, { mode: "saved" });
    case 545:
      return e.jsx(kr, { mode: "rejected" });
    case 546:
      return e.jsx(kr, { mode: "closed" });
    case 547:
      return e.jsx(kr, { mode: "expired" });
    default:
      return e.jsx(FormNotice, { children: "준비되지 않은 화면이에요." });
  }
}
function C4() {
  const l = [
      { id: "bank", title: "은행 연결이 끊겼어요", sub: "입금 봇이 메일을 멈췄어요" },
      { id: "disk", title: "검사를 다시 실행하지 못했어요", sub: "디스크가 모자라요" },
      { id: "summary", title: "자동 개발 하루 요약", sub: "끝난 일 3 · 막힌 일 1 · 1,200원" },
    ],
    [i, r] = React.useState(null);
  return i
    ? e.jsx(Tm, { names: i, onUndo: () => r(null) })
    : e.jsx(rC, {
        items: l,
        onCommit: (c) => r(l.filter((u) => c.includes(u.id)).map((u) => u.title)),
      });
}
const cr = ["Codex", "Claude", "Antigravity", "Grok Build"];
const S4 = {
  Codex: ["GPT-6.3 Astra", "GPT-6.3", "GPT-6.2 Mini"],
  Claude: ["Opus 5.6", "Sonnet 5.6", "Haiku 5.6"],
  Antigravity: ["Gemini 4 Neon", "Gemini 4 Flash", "Gemini 4 Pro"],
  "Grok Build": ["Grok 5", "Grok 5 Fast"],
};
const pd = [
  {
    provider: "Codex",
    slot: "계정 1",
    label: "개인",
    plan: "Pro",
    remain: "0%",
    window: "이번 주",
    reset: "13시간 8분 뒤",
    status: "한도 도달",
    activeRuns: 1,
    folder: "~/.codex",
    cli: "0.180.0",
  },
  {
    provider: "Codex",
    slot: "계정 2",
    label: "업무",
    plan: "Pro",
    remain: "81%",
    window: "5시간",
    reset: "2시간 3분 뒤",
    status: "사용 가능",
    activeRuns: 0,
    folder: "~/Nara/Profiles/1/account-2",
    cli: "0.180.0",
  },
  {
    provider: "Codex",
    slot: "계정 3",
    label: "예비",
    plan: "Pro",
    remain: "미확인",
    window: "이번 주",
    reset: "미확인",
    status: "결제 중단",
    activeRuns: 0,
    folder: "~/Nara/Profiles/1/account-3",
    cli: "0.180.0",
  },
  {
    provider: "Claude",
    slot: "계정 1",
    label: "개인",
    plan: "Max",
    remain: "62%",
    window: "이번 주",
    reset: "7시간 41분 뒤",
    status: "사용 가능",
    activeRuns: 1,
    folder: "~/.claude",
    cli: "2.1.358",
  },
  {
    provider: "Claude",
    slot: "계정 2",
    label: "업무",
    plan: "Pro",
    remain: "미확인",
    window: "주간",
    reset: "미확인",
    status: "측정 대기",
    activeRuns: 0,
    folder: "~/Nara/Profiles/2/account-2",
    cli: "2.1.358",
  },
  {
    provider: "Antigravity",
    slot: "계정 1",
    label: "개인",
    plan: "Pro",
    remain: "88%",
    window: "오늘",
    reset: "9시간 8분 뒤",
    status: "사용 가능",
    activeRuns: 0,
    folder: "~/.gemini/antigravity",
    cli: "1.6.5",
  },
  {
    provider: "Grok Build",
    slot: "계정 1",
    label: "개인",
    plan: "구독",
    remain: "미확인",
    window: "주간",
    reset: "미확인",
    status: "측정 대기",
    activeRuns: 0,
    folder: "~/.grok",
    cli: "2.0.30",
  },
  {
    provider: "Grok Build",
    slot: "계정 2",
    label: "개발",
    plan: "구독",
    remain: "78%",
    window: "주간",
    reset: "3일 1시간 뒤",
    status: "사용 가능",
    activeRuns: 0,
    folder: "~/Nara/Profiles/4/account-2",
    cli: "2.0.30",
  },
];
const k4 = ["모두", "agentflow-desk", "nara-mobile", "studio-web"];
function N4() {
  const [l, i] = React.useState("대화"),
    [r, c] = React.useState("이번 주"),
    [u, d] = React.useState("전체"),
    [h, x] = React.useState(""),
    p = {
      대화: [
        {
          name: "저장할 때 죽는 문제",
          provider: "Codex",
          account: "계정 1 · 개인",
          amount: "42만 토큰",
          cost: "1,900원",
        },
        {
          name: "테스트 정리",
          provider: "Claude",
          account: "계정 1 · 개인",
          amount: "31만 토큰",
          cost: "0원",
        },
        {
          name: "검색 속도 개선",
          provider: "Antigravity",
          account: "계정 1 · 개인",
          amount: "18만 토큰",
          cost: "640원",
        },
        {
          name: "문구 다듬기",
          provider: "Grok Build",
          account: "계정 2 · 개발",
          amount: "미확인",
          cost: "미확인",
        },
      ],
      프로젝트: [
        {
          name: "agentflow-desk",
          provider: "Codex",
          account: "계정 2 · 업무",
          amount: "61만 토큰",
          cost: "2,800원",
        },
        {
          name: "nara-mobile",
          provider: "Claude",
          account: "계정 1 · 개인",
          amount: "24만 토큰",
          cost: "950원",
        },
        {
          name: "studio-web",
          provider: "Antigravity",
          account: "계정 1 · 개인",
          amount: "11만 토큰",
          cost: "390원",
        },
      ],
      봇: [
        {
          name: "입금 봇",
          provider: "Claude",
          account: "계정 1 · 개인",
          amount: "6만 토큰",
          cost: "210원",
        },
        {
          name: "편집 봇",
          provider: "Codex",
          account: "계정 2 · 업무",
          amount: "9만 토큰",
          cost: "420원",
        },
        {
          name: "알림 봇",
          provider: "Grok Build",
          account: "계정 1 · 개인",
          amount: "미확인",
          cost: "미확인",
        },
      ],
      모델: [
        {
          name: "GPT-6.3 Astra",
          provider: "Codex",
          account: "계정 1~3",
          amount: "48만 토큰",
          cost: "2,100원",
        },
        {
          name: "Sonnet 5.6",
          provider: "Claude",
          account: "계정 1 · 개인",
          amount: "35만 토큰",
          cost: "1,200원",
        },
        {
          name: "Gemini 4 Flash",
          provider: "Antigravity",
          account: "계정 1 · 개인",
          amount: "18만 토큰",
          cost: "640원",
        },
        {
          name: "Grok 5",
          provider: "Grok Build",
          account: "계정 1~2",
          amount: "미확인",
          cost: "미확인",
        },
      ],
      계정: pd.map((g) => ({
        name: `${g.provider} · ${g.slot} (${g.label})`,
        provider: g.provider,
        account: g.status,
        amount: g.remain === "미확인" ? "미확인" : `잔여 ${g.remain}`,
        cost: g.remain === "미확인" ? "미확인" : "구독 포함",
      })),
    }[l].filter((g) => u === "전체" || g.provider === u),
    y = r === "오늘" ? "오늘 측정" : r === "이번 달" ? "이번 달 누적" : "이번 주 누적";
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx("div", {
        className: "bar",
        children: ["대화", "프로젝트", "봇", "모델", "계정"].map((g) =>
          e.jsx(
            NaraControls.Button,
            {
              type: "button",
              "aria-pressed": l === g,
              onClick: () => {
                i(g), x("");
              },
              children: g,
            },
            g,
          ),
        ),
      }),
      e.jsxs(FormSection, {
        title: "조회 기준",
        hint: "측정되지 않은 계정은 전체 한도를 나눠 채우지 않아요.",
        children: [
          e.jsx(FormSelect, {
            label: "기간",
            value: r,
            options: ["오늘", "이번 주", "이번 달"],
            onChange: (g) => {
              c(g), x("");
            },
          }),
          e.jsx(FormSelect, {
            label: "프로바이더",
            value: u,
            options: ["전체", ...cr],
            onChange: (g) => {
              d(g), x("");
            },
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: `${l}별 사용량`,
        hint: y,
        children: p.length
          ? p.map((g) =>
              e.jsx(
                FormItem,
                {
                  title: g.name,
                  sub: `${g.provider} · ${g.account}`,
                  children: e.jsxs("span", { children: [g.amount, " · ", g.cost] }),
                },
                g.name,
              ),
            )
          : e.jsx(FormNotice, { children: "선택한 조건에 맞는 기록이 없어요." }),
      }),
      e.jsx(FormActions, {
        children: e.jsx(NaraControls.Button, {
          type: "button",
          className: "primary",
          onClick: () => x(`CSV 미리보기 준비됨 · ${l} · ${r} · ${p.length}줄`),
          children: "CSV로 받기",
        }),
      }),
      h && e.jsx(FormNotice, { children: h }),
    ],
  });
}
function w4() {
  const [l, i] = React.useState("50000"),
    [r, c] = React.useState("5000"),
    [u, d] = React.useState("20% 남으면"),
    [h, x] = React.useState("멈추고 묻기"),
    [j, p] = React.useState("API 값으로"),
    [y, g] = React.useState("500"),
    [S, v] = React.useState(!1),
    [k, A] = React.useState("3500"),
    [z, w] = React.useState(""),
    N = (T) => {
      const D = Number(String(T).replace(/[^0-9]/g, ""));
      return Number.isFinite(D) && D > 0 ? `${D.toLocaleString("ko-KR")}원` : "입력 확인";
    };
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "이번 달 예산",
        hint: "날짜 기준 시간대: 한국",
        children: [
          e.jsx(FormItem, {
            title: "한 달 예산 대비 남은 금액",
            sub: `이번 달 · ${N(l)} 가운데 41,600원 남음`,
            children: e.jsx("span", { children: j }),
          }),
          e.jsx(FormInput, {
            label: "한 달 한도(원)",
            value: l,
            onChange: (T) => {
              i(T), w("");
            },
          }),
          e.jsx(FormInput, {
            label: "하루 한도(원)",
            value: r,
            onChange: (T) => {
              c(T), w("");
            },
          }),
          e.jsx(FormInput, {
            label: "쉬는 AI 하루 한도(원)",
            value: y,
            onChange: (T) => {
              g(T), w("");
            },
          }),
          e.jsx(FormSelect, {
            label: "경고 기준",
            value: u,
            options: ["20% 남으면", "15% 남으면", "10% 남으면", "소진 시"],
            onChange: d,
          }),
          e.jsx(FormSelect, {
            label: "한도가 차면",
            value: h,
            options: ["멈추고 묻기", "같은 AI의 다른 모델로", "같은 AI의 본인 계정으로"],
            onChange: x,
          }),
          e.jsx(FormSelect, {
            label: "구독 비용 계산",
            value: j,
            options: ["API 값으로", "구독 비용으로"],
            onChange: p,
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "프로바이더별 계정 한도",
        hint: "측정되지 않은 계정은 미확인으로 표시해요.",
        children: cr.map((T) => {
          const D = pd.filter((Z) => Z.provider === T);
          return e.jsx(
            FormItem,
            {
              title: `${T} · 계정 ${D.length}개`,
              sub: D.map((Z) => `${Z.slot}: ${Z.remain}`).join(" · "),
            },
            T,
          );
        }),
      }),
      e.jsx(FormSection, {
        title: "모델 단가",
        hint: "직접 고친 값은 로컬 예시 예산 계산에 반영돼요.",
        children: S
          ? e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "백만 토큰 단가(원)", value: k, onChange: A }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => v(!1), children: "취소" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        v(!1), w(`모델 단가 ${N(k)} 저장됨`);
                      },
                      children: "단가 저장",
                    }),
                  ],
                }),
              ],
            })
          : e.jsx(FormItem, {
              title: "기본 단가",
              sub: `100만 토큰당 ${N(k)}`,
              children: e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => v(!0),
                children: "단가 편집",
              }),
            }),
      }),
      e.jsx(FormActions, {
        children: e.jsx(NaraControls.Button, {
          type: "button",
          className: "primary",
          onClick: () => w(`하루 한도 ${N(r)} 저장됨 · 한도 시 ${h}`),
          children: "한도 저장",
        }),
      }),
      z && e.jsx(FormNotice, { children: z }),
    ],
  });
}
function M4() {
  const [l, i] = React.useState("모두"),
    [r, c] = React.useState("지난 30일"),
    d = {
      모두: {
        "지난 7일": {
          hit: "85%",
          rework: "1개",
          prTotal: "7개",
          decide: "5분",
          cited: "93%",
          decided: "11개",
          split: "나 7 · 휴대폰 4",
          trend: ["1주차 80%", "이번 주 85%"],
        },
        "지난 30일": {
          hit: "82%",
          rework: "2개",
          prTotal: "21개",
          decide: "6분",
          cited: "91%",
          decided: "34개",
          split: "나 21 · 휴대폰 13",
          trend: ["11월 76%", "12월 82%"],
        },
        "지난 90일": {
          hit: "79%",
          rework: "6개",
          prTotal: "58개",
          decide: "8분",
          cited: "88%",
          decided: "94개",
          split: "나 59 · 휴대폰 35",
          trend: ["10월 72%", "11월 76%", "12월 79%"],
        },
      },
      "agentflow-desk": {
        "지난 7일": {
          hit: "88%",
          rework: "0개",
          prTotal: "4개",
          decide: "4분",
          cited: "95%",
          decided: "6개",
          split: "나 4 · 휴대폰 2",
          trend: ["1주차 84%", "이번 주 88%"],
        },
        "지난 30일": {
          hit: "84%",
          rework: "1개",
          prTotal: "12개",
          decide: "5분",
          cited: "92%",
          decided: "19개",
          split: "나 12 · 휴대폰 7",
          trend: ["11월 79%", "12월 84%"],
        },
        "지난 90일": {
          hit: "81%",
          rework: "3개",
          prTotal: "32개",
          decide: "7분",
          cited: "90%",
          decided: "51개",
          split: "나 31 · 휴대폰 20",
          trend: ["10월 75%", "11월 79%", "12월 81%"],
        },
      },
      "nara-mobile": {
        "지난 7일": {
          hit: "80%",
          rework: "1개",
          prTotal: "2개",
          decide: "6분",
          cited: "89%",
          decided: "3개",
          split: "나 2 · 휴대폰 1",
          trend: ["1주차 75%", "이번 주 80%"],
        },
        "지난 30일": {
          hit: "78%",
          rework: "1개",
          prTotal: "6개",
          decide: "7분",
          cited: "88%",
          decided: "10개",
          split: "나 6 · 휴대폰 4",
          trend: ["11월 73%", "12월 78%"],
        },
        "지난 90일": {
          hit: "74%",
          rework: "2개",
          prTotal: "18개",
          decide: "9분",
          cited: "85%",
          decided: "29개",
          split: "나 19 · 휴대폰 10",
          trend: ["10월 69%", "11월 73%", "12월 74%"],
        },
      },
      "studio-web": {
        "지난 7일": {
          hit: "83%",
          rework: "0개",
          prTotal: "1개",
          decide: "5분",
          cited: "92%",
          decided: "2개",
          split: "나 1 · 휴대폰 1",
          trend: ["1주차 80%", "이번 주 83%"],
        },
        "지난 30일": {
          hit: "81%",
          rework: "0개",
          prTotal: "3개",
          decide: "6분",
          cited: "90%",
          decided: "5개",
          split: "나 3 · 휴대폰 2",
          trend: ["11월 77%", "12월 81%"],
        },
        "지난 90일": {
          hit: "79%",
          rework: "1개",
          prTotal: "8개",
          decide: "8분",
          cited: "87%",
          decided: "14개",
          split: "나 9 · 휴대폰 5",
          trend: ["10월 74%", "11월 77%", "12월 79%"],
        },
      },
    }[l][r],
    h = [
      { name: "Codex", hit: "측정 표본 없음", rework: "미확인" },
      { name: "Claude", hit: "23/25", rework: "1" },
      { name: "Antigravity", hit: "22/25", rework: "1" },
      { name: "Grok Build", hit: "측정 표본 없음", rework: "미확인" },
    ];
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "조회 조건",
        children: [
          e.jsx(FormSelect, { label: "프로젝트", value: l, options: k4, onChange: i }),
          e.jsx(FormSelect, {
            label: "조회 기간",
            value: r,
            options: ["지난 7일", "지난 30일", "지난 90일"],
            onChange: c,
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "핵심 지표",
        hint: `${l} · ${r} 기준`,
        children: [
          e.jsx(FormItem, {
            title: "한 번에 맞은 답",
            sub: r,
            children: e.jsx("span", { children: d.hit }),
          }),
          e.jsx(FormItem, {
            title: "다시 고친 PR",
            sub: `전체 ${d.prTotal}`,
            children: e.jsx("span", { children: d.rework }),
          }),
          e.jsx(FormItem, {
            title: "정하는 데 걸린 시간",
            sub: "중앙값",
            children: e.jsx("span", { children: d.decide }),
          }),
          e.jsx(FormItem, {
            title: "근거가 붙은 답",
            sub: r,
            children: e.jsx("span", { children: d.cited }),
          }),
          e.jsx(FormItem, {
            title: "정한 것",
            sub: d.split,
            children: e.jsx("span", { children: d.decided }),
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "한 번에 맞은 답 추세",
        children: d.trend.map((x) => e.jsx(FormItem, { title: x }, x)),
      }),
      e.jsx(FormSection, {
        title: "검토 모델 비교",
        hint: "표본이 없는 프로바이더는 미확인으로 둬요.",
        children: h.map((x) =>
          e.jsx(
            FormItem,
            {
              title: x.name,
              sub: `맞는 지적 ${x.hit}`,
              children: e.jsxs("span", { children: ["다시 고친 PR ", x.rework] }),
            },
            x.name,
          ),
        ),
      }),
    ],
  });
}
function A4() {
  const l = [
      {
        id: "pr482",
        day: "오늘",
        cat: "PR",
        title: "PR #482 검사가 끝났어요",
        sub: "12개 통과",
        detail: "PR #482의 자동 검사가 모두 통과했어요.",
        read: !1,
      },
      {
        id: "bot1",
        day: "오늘",
        cat: "승인",
        title: "입금 봇이 물어봐요",
        sub: "재촉 메일 1통",
        detail: "입금 확인 메일 초안을 보내기 전 확인이 필요해요.",
        read: !1,
      },
      {
        id: "qa1",
        day: "오늘",
        cat: "QA",
        title: "QA 결과가 나왔어요",
        sub: "iPhone 17 통과 · Pixel 10 실패",
        detail: "Pixel 10에서 알림 시트 스크롤이 잘렸어요. 다시 점검할 수 있어요.",
        read: !1,
      },
      {
        id: "done3",
        day: "오늘",
        cat: "끝난 일",
        title: "맡긴 대화 3개가 끝났어요",
        sub: "PM이 묶어서 알려요",
        detail: "검색 개선, 문구 수정, 테스트 정리가 완료되었어요.",
        read: !1,
      },
      {
        id: "fail3",
        day: "어제",
        cat: "승인",
        title: "재촉 메일이 3번 연속 실패했어요",
        sub: "눌러서 이유 보기",
        detail: "메일 연결 인증이 만료되었어요. 연결 설정에서 다시 로그인하세요.",
        read: !1,
      },
      {
        id: "am",
        day: "어제",
        cat: "끝난 일",
        title: "아침 요약",
        sub: "끝난 일 3 · 막힌 일 1",
        detail: "막힌 일: 배포 전 디스크 공간 2GB 남음.",
        read: !0,
      },
      {
        id: "lim",
        day: "어제",
        cat: "끝난 일",
        title: "Codex 한도가 찼어요",
        sub: "계정 전환 안내",
        detail: "Codex 계정 1이 소진되어 계정 2(업무) 사용 여부를 물었어요.",
        read: !0,
      },
    ],
    [i, r] = React.useState(l),
    [c, u] = React.useState("모두"),
    [d, h] = React.useState(""),
    [x, j] = React.useState(!1),
    [p, y] = React.useState([]),
    [g, S] = React.useState(""),
    v = i.filter((z) => c === "모두" || z.cat === c),
    k = i.find((z) => z.id === d),
    A = (z) => y((w) => (w.includes(z) ? w.filter((N) => N !== z) : [...w, z]));
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx("div", {
        className: "bar",
        children: ["모두", "승인", "끝난 일", "PR", "QA"].map((z) =>
          e.jsx(
            NaraControls.Button,
            { type: "button", "aria-pressed": c === z, onClick: () => u(z), children: z },
            z,
          ),
        ),
      }),
      ["오늘", "어제"].map((z) => {
        const w = v.filter((N) => N.day === z);
        return w.length
          ? e.jsx(
              FormSection,
              {
                title: z,
                children: w.map((N) =>
                  e.jsx(
                    FormItem,
                    {
                      title: x && p.includes(N.id) ? `선택됨 · ${N.title}` : N.title,
                      sub: `${N.sub} · ${N.read ? "읽음" : "안 읽음"}`,
                      onClick: () => {
                        if (x) {
                          A(N.id);
                          return;
                        }
                        h(N.id), r((T) => T.map((D) => (D.id === N.id ? { ...D, read: !0 } : D)));
                      },
                    },
                    N.id,
                  ),
                ),
              },
              z,
            )
          : null;
      }),
      !v.length && e.jsx(FormNotice, { children: "표시할 알림이 없어요." }),
      k &&
        !x &&
        e.jsx(FormSection, {
          title: "상세 내용",
          hint: k.cat,
          children: e.jsx(FormNotice, { children: k.detail }),
        }),
      e.jsxs(FormActions, {
        children: [
          e.jsx(NaraControls.Button, {
            type: "button",
            onClick: () => {
              r((z) => z.map((w) => ({ ...w, read: !0 }))), S("모두 읽음으로 처리했어요.");
            },
            children: "모두 읽음",
          }),
          x
            ? e.jsxs(e.Fragment, {
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => {
                      j(!1), y([]);
                    },
                    children: "취소",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: !p.length,
                    onClick: () => {
                      r((z) => z.filter((w) => !p.includes(w.id))),
                        S(`${p.length}개 알림을 지웠어요.`),
                        y([]),
                        j(!1),
                        h("");
                    },
                    children: "선택 지우기",
                  }),
                ],
              })
            : e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  j(!0), y([]), S("");
                },
                children: "골라서 지우기",
              }),
        ],
      }),
      g && e.jsx(FormNotice, { children: g }),
    ],
  });
}
function D4() {
  const [l, i] = React.useState("시스템 설정 따르기"),
    [r, c] = React.useState("한국어"),
    [u, d] = React.useState("쉽게"),
    [h, x] = React.useState(""),
    [j, p] = React.useState({
      "로그인하면 켜기": !0,
      "창을 닫아도 계속 실행하기": !0,
      "일하는 동안 컴퓨터 잠자기 막기": !1,
      "링크를 앱 안에서 열기": !0,
      "메뉴 막대에 두기": !0,
    }),
    [y, g] = React.useState("");
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "화면과 말투",
        children: [
          e.jsx(FormSelect, {
            label: "화면",
            value: l,
            options: ["시스템 설정 따르기", "밝게", "어둡게"],
            onChange: i,
          }),
          e.jsx(FormSelect, {
            label: "언어",
            value: r,
            options: ["한국어", "English"],
            onChange: c,
          }),
          e.jsx(FormSelect, {
            label: "답하는 말투",
            value: u,
            options: ["쉽게", "간결하게", "자세히", "직접 적기"],
            onChange: (S) => {
              d(S), g("");
            },
          }),
          u === "직접 적기" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "말투 지침", value: h, onChange: x, multiline: !0 }),
                e.jsx(FormActions, {
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: !h.trim(),
                    onClick: () => g(`말투 저장됨: ${h.trim()}`),
                    children: "말투 저장",
                  }),
                }),
              ],
            }),
        ],
      }),
      e.jsx(FormSection, {
        title: "이 Mac 앱",
        hint: "웹에서는 브라우저 기본 동작을 따라요.",
        children: Object.entries(j).map(([S, v]) =>
          e.jsx(
            FormItem,
            { title: S, sub: v ? "켜짐" : "꺼짐", onClick: () => p((k) => ({ ...k, [S]: !k[S] })) },
            S,
          ),
        ),
      }),
      y && e.jsx(FormNotice, { children: y }),
    ],
  });
}
function T4() {
  const [l, i] = React.useState({ "정할 것이 생기면": !0, "일이 끝나면": !0, "한도가 차면": !0 }),
    [r, c] = React.useState("기본"),
    [u, d] = React.useState(!0),
    [h, x] = React.useState("22:00–07:00"),
    [j, p] = React.useState({
      "앱 안에서": !0,
      "컴퓨터 알림": !0,
      메신저로도: !1,
      "PR 의견과 검사 소식을 확인 목록에 보이기": !0,
      "맡긴 대화가 끝나면 묶어서": !0,
    }),
    [y, g] = React.useState("");
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx(FormSection, {
        title: "언제 알릴까요",
        children: Object.entries(l).map(([S, v]) =>
          e.jsx(
            FormItem,
            { title: S, sub: v ? "켜짐" : "꺼짐", onClick: () => i((k) => ({ ...k, [S]: !k[S] })) },
            S,
          ),
        ),
      }),
      e.jsxs(FormSection, {
        title: "소리와 시간",
        children: [
          e.jsx(FormSelect, {
            label: "소리",
            value: r,
            options: ["기본", "조용한 종소리", "없음"],
            onChange: c,
          }),
          e.jsx(FormItem, {
            title: "긴 글은 줄여서",
            sub: u ? "켜짐" : "꺼짐",
            onClick: () => d((S) => !S),
          }),
          e.jsx(FormSelect, {
            label: "조용한 시간",
            value: h,
            options: ["사용 안 함", "22:00–07:00", "23:00–08:00"],
            onChange: x,
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "어떻게 알릴까요",
        hint: "알림 허용 상태: 허용됨",
        children: Object.entries(j).map(([S, v]) =>
          e.jsx(
            FormItem,
            { title: S, sub: v ? "켜짐" : "꺼짐", onClick: () => p((k) => ({ ...k, [S]: !k[S] })) },
            S,
          ),
        ),
      }),
      e.jsx(FormActions, {
        children: e.jsx(NaraControls.Button, {
          type: "button",
          className: "primary",
          onClick: () => g(`테스트 알림 예시 · 소리 ${r} · 조용한 시간 ${h} 적용`),
          children: "테스트 알림 보내기",
        }),
      }),
      y && e.jsx(FormNotice, { children: y }),
    ],
  });
}
function z4({ index: l }) {
  const i = l === 444,
    [r, c] = React.useState(!i),
    [u, d] = React.useState(i ? "설치 안 됨" : "설치됨"),
    [h, x] = React.useState("설치 안 됨"),
    [j, p] = React.useState("이 기기에서"),
    [y, g] = React.useState("한국어"),
    [S, v] = React.useState("오른쪽 ⌥"),
    [k, A] = React.useState(!1),
    [z, w] = React.useState("유나"),
    [N, T] = React.useState("줄여서"),
    [D, Z] = React.useState(!1),
    [H, U] = React.useState(!1),
    [W, q] = React.useState("");
  return l === 238
    ? e.jsxs("div", {
        className: "unit",
        children: [
          e.jsxs(FormSection, {
            title: "받아쓰기 모델",
            hint: "이 컴퓨터에서 음성으로 받아쓸 때 사용해요.",
            children: [
              e.jsx(FormItem, { title: "작은 모델", sub: `${u} · 480MB` }),
              e.jsx(FormItem, { title: "큰 모델", sub: `${h} · 1.6GB` }),
            ],
          }),
          D
            ? e.jsxs(FormSection, {
                title: "모델을 지울까요?",
                children: [
                  e.jsx(FormNotice, {
                    children: "작은 모델(480MB)을 지우면 다시 받을 때까지 받아쓰기를 쓸 수 없어요.",
                  }),
                  e.jsxs(FormActions, {
                    children: [
                      e.jsx(NaraControls.Button, { type: "button", onClick: () => Z(!1), children: "취소" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          d("설치 안 됨"),
                            Z(!1),
                            q("모델이 삭제되었어요. 필요할 때 다시 설치할 수 있어요.");
                        },
                        children: "모델 삭제",
                      }),
                    ],
                  }),
                ],
              })
            : e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    disabled: u !== "설치됨",
                    onClick: () => q("받아쓰기 테스트 통과 · 1.2초 처리"),
                    children: "테스트하기",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    disabled: u !== "설치됨",
                    onClick: () => Z(!0),
                    children: "지우기",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => U((oe) => !oe),
                    children: "설치 방법",
                  }),
                ],
              }),
          H &&
            e.jsx(FormNotice, {
              children: "음성 인식 도구와 480MB 모델 파일을 내려받은 뒤 다시 확인해 주세요.",
            }),
          W && e.jsx(FormNotice, { children: W }),
        ],
      })
    : e.jsxs("div", {
        className: "unit",
        children: [
          !r &&
            e.jsxs(FormSection, {
              title: "이 컴퓨터에서 받아쓰려면 준비가 필요해요",
              children: [
                e.jsx(FormNotice, {
                  children:
                    "whisper-cli를 설치하고 위치를 알려 준 뒤 다시 켜 주세요. 작은 모델은 480MB예요.",
                }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => U(!0),
                      children: "설치 방법",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => {
                        c(!1), q("다시 확인했어요: 아직 미설치 상태예요.");
                      },
                      children: "준비 상태 다시 확인",
                    }),
                  ],
                }),
                H &&
                  e.jsx(FormNotice, {
                    children:
                      "480MB 모델과 whisper-cli 준비 순서: 1) 도구 설치 2) 모델 위치 지정 3) 앱 다시 실행.",
                  }),
              ],
            }),
          e.jsxs(FormSection, {
            title: "받아쓰기",
            children: [
              e.jsx(FormSelect, {
                label: "어디서 처리",
                value: j,
                options: ["이 기기에서", "연결된 Mac"],
                onChange: p,
              }),
              e.jsx(FormSelect, {
                label: "언어",
                value: y,
                options: ["한국어", "English", "시스템 설정"],
                onChange: g,
              }),
              e.jsx(FormSelect, {
                label: "누르고 말하기 버튼",
                value: S,
                options: ["오른쪽 ⌥", "오른쪽 ⌘", "Fn"],
                onChange: v,
              }),
            ],
          }),
          e.jsxs(FormSection, {
            title: "읽어 주기",
            children: [
              e.jsx(FormItem, {
                title: "답 읽어 주기",
                sub: k ? "켜짐" : "꺼짐",
                onClick: () => A((oe) => !oe),
              }),
              e.jsx(FormSelect, {
                label: "목소리",
                value: z,
                options: ["유나", "민준", "서연"],
                onChange: w,
              }),
              e.jsx(FormSelect, {
                label: "긴 답은",
                value: N,
                options: ["줄여서", "끝까지"],
                onChange: T,
              }),
            ],
          }),
          e.jsxs(FormSection, {
            title: "받아쓰기 모델",
            children: [
              e.jsx(FormItem, { title: "작은 모델", sub: `${u} · 480MB` }),
              e.jsx(FormItem, {
                title: "큰 모델",
                sub: `${h} · 1.6GB`,
                children:
                  h === "설치 안 됨" &&
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => x("설치 대기"),
                    children: "받기 안내",
                  }),
              }),
            ],
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => q(`말하기 설정 적용됨 · ${S} · ${z} · ${N}`),
              children: "말하기 설정 적용",
            }),
          }),
          W && e.jsx(FormNotice, { children: W }),
        ],
      });
}
function R4({ index: l }) {
  const [i, r] = React.useState("자동"),
    [c, u] = React.useState("보통"),
    [d, h] = React.useState("기본 모델"),
    [x, j] = React.useState("Antigravity"),
    [p, y] = React.useState("같은 회사의 다른 모델로"),
    [g, S] = React.useState("한도가 풀리면"),
    [v, k] = React.useState("10분"),
    [A, z] = React.useState("대화와 봇"),
    [w, N] = React.useState(!1),
    [T, D] = React.useState(["Sonnet 5.6", "Local 32B"]),
    [Z, H] = React.useState({ Codex: !1, Claude: !1, Antigravity: !1, "Grok Build": !1 }),
    [U, W] = React.useState({
      Codex: "GPT-6.3 Astra",
      Claude: "Opus 5.6",
      Antigravity: "Gemini 4 Neon",
      "Grok Build": "Grok 5",
      "우리집 모델": "Local 32B",
    }),
    [q, oe] = React.useState("");
  if (l === 239)
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "AI마다 기본 모델",
          hint: "프로바이더별 기본 모델을 한 번에 지정해요.",
          children: [
            cr.map((J) =>
              e.jsx(
                FormSelect,
                {
                  label: `${J} 기본 모델`,
                  value: U[J],
                  options: S4[J],
                  onChange: (se) => {
                    W((X) => ({ ...X, [J]: se })), oe("");
                  },
                },
                J,
              ),
            ),
            e.jsx(FormSelect, {
              label: "우리집 모델 기본 모델",
              value: U["우리집 모델"],
              options: ["Local 32B", "Local 8B"],
              onChange: (J) => {
                W((se) => ({ ...se, "우리집 모델": J })), oe("");
              },
            }),
          ],
        }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () =>
              oe(
                `저장됨 · Codex: ${U.Codex} · Claude: ${U.Claude} · Antigravity: ${U.Antigravity} · Grok Build: ${U["Grok Build"]}`,
              ),
            children: "일괄 저장",
          }),
        }),
        q && e.jsx(FormNotice, { children: q }),
      ],
    });
  if (l === 94) {
    const J = (se, X) => {
      const F = [...T],
        de = se + X;
      de < 0 || de >= F.length || (([F[se], F[de]] = [F[de], F[se]]), D(F));
    };
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "한도가 차면",
          children: [
            e.jsx(FormSelect, {
              label: "대체 방식",
              value: p,
              options: ["같은 회사의 다른 모델로", "멈추고 묻기"],
              onChange: y,
            }),
            e.jsx(FormSelect, {
              label: "다시 돌아오기",
              value: g,
              options: ["한도가 풀리면", "직접 바꿀 때"],
              onChange: S,
            }),
            e.jsx(FormSelect, {
              label: "돌아가기 전 대기",
              value: v,
              options: ["5분", "10분", "30분"],
              onChange: k,
            }),
            e.jsx(FormSelect, {
              label: "어디에 쓸까요",
              value: A,
              options: ["대화와 봇", "대화만"],
              onChange: z,
            }),
            e.jsx(FormItem, {
              title: "전환 전 확인",
              sub: w ? "켜짐" : "꺼짐",
              onClick: () => N((se) => !se),
            }),
          ],
        }),
        e.jsx(FormSection, {
          title: "이어 쓸 순서",
          children: T.map((se, X) =>
            e.jsx(
              FormItem,
              {
                title: `${X + 1}순위 · ${se}`,
                children: e.jsxs("div", {
                  className: "bar",
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      disabled: X === 0,
                      onClick: () => J(X, -1),
                      children: "위로",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      disabled: X === T.length - 1,
                      onClick: () => J(X, 1),
                      children: "아래로",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      disabled: T.length <= 1,
                      onClick: () => D((F) => F.filter((de, B) => B !== X)),
                      children: "빼기",
                    }),
                  ],
                }),
              },
              se,
            ),
          ),
        }),
        e.jsx(FormSection, {
          title: "구독 한도 시 자동 전환",
          hint: "다른 계정으로 바꾸는 것은 처음에 꺼져 있어요. AI마다 따로 켜요.",
          children: cr.map((se) =>
            e.jsx(
              FormItem,
              {
                title: `${se} 자동 전환`,
                sub: Z[se] ? "켜짐 · 본인 계정끼리만" : "꺼짐",
                onClick: () => H((X) => ({ ...X, [se]: !X[se] })),
              },
              se,
            ),
          ),
        }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => N(!0),
              children: "전환 전 확인 켜기",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => oe(`규칙 저장됨 · 대기 ${v} · 전환 전 확인 ${w ? "켜짐" : "꺼짐"}`),
              children: "규칙 저장",
            }),
          ],
        }),
        q && e.jsx(FormNotice, { children: q }),
      ],
    });
  }
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "기본 모델 설정",
        children: [
          e.jsx(FormSelect, {
            label: "기본 모델",
            value: i,
            options: ["자동", "GPT-6.3 Astra", "Opus 5.6", "Gemini 4 Neon", "Grok 5"],
            onChange: r,
          }),
          e.jsx(FormSelect, {
            label: "생각하는 정도",
            value: c,
            options: ["빠르게", "보통", "깊게"],
            onChange: u,
          }),
          e.jsx(FormSelect, {
            label: "작은 일은",
            value: d,
            options: ["기본 모델", "우리집 모델", "저렴한 모델"],
            onChange: h,
          }),
          e.jsx(FormSelect, { label: "검토 담당", value: x, options: cr, onChange: j }),
          e.jsx(FormSelect, {
            label: "한도가 차면",
            value: p,
            options: ["같은 회사의 다른 모델로", "멈추고 묻기"],
            onChange: y,
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "직접 호출 주소",
        children: e.jsx(FormItem, {
          title: "연결 주소",
          sub: "없음 · 기본 프로바이더를 사용해요.",
        }),
      }),
      e.jsx(FormActions, {
        children: e.jsx(NaraControls.Button, {
          type: "button",
          className: "primary",
          onClick: () => oe(`저장됨 · ${c} · 작은 일은 ${d}`),
          children: "모델 설정 저장",
        }),
      }),
      q && e.jsx(FormNotice, { children: q }),
    ],
  });
}
function Z4() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState([]),
    [u, d] = React.useState(""),
    h = () => {
      const x = l.trim();
      if (!x) {
        c([]), d("주소를 입력해 주세요. 예: localhost:11434");
        return;
      }
      if (!/^(localhost|127\.0\.0\.1)(:\d+)?$/i.test(x)) {
        c([]),
          d(
            "원격 연결은 기본적으로 꺼져 있어요. 이 컴퓨터 주소(localhost:11434)를 먼저 확인해 주세요.",
          );
        return;
      }
      c(["Local 32B", "Local 8B"]), d("발견한 모델 2개 · 로그인 없이 바로 연결할 수 있어요.");
    };
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "우리집 모델",
        hint: "주소 한 줄로 이 컴퓨터의 로컬 모델 서버를 확인해요.",
        children: [
          e.jsx(FormInput, {
            label: "서버 주소",
            value: l,
            onChange: (x) => {
              i(x), d("");
            },
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: h,
              children: "연결 확인",
            }),
          }),
        ],
      }),
      r.length > 0 &&
        e.jsxs(FormSection, {
          title: "발견한 모델",
          children: [
            r.map((x) => e.jsx(FormItem, { title: x, sub: "로그인 불필요" }, x)),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => d("우리집 모델이 연결되었어요. 계정 1개로 등록됨."),
                children: "기본으로 연결",
              }),
            }),
          ],
        }),
      u && e.jsx(FormNotice, { children: u }),
    ],
  });
}
function E4({ index: l }) {
  const [i, r] = React.useState("Codex"),
    [c, u] = React.useState("계정 1"),
    [d, h] = React.useState(!1),
    [x, j] = React.useState(!0),
    [p, y] = React.useState("없음"),
    [g, S] = React.useState(!0),
    [v, k] = React.useState(!1),
    [A, z] = React.useState(""),
    [w, N] = React.useState(""),
    [T, D] = React.useState(!1),
    [Z, H] = React.useState({ Codex: !1, Claude: !1, Antigravity: !1, "Grok Build": !1 }),
    [U, W] = React.useState("0% 도달 시"),
    [q, oe] = React.useState(!1),
    [J, se] = React.useState(!1),
    [X, F] = React.useState(!1),
    [de, B] = React.useState(""),
    Y = pd.filter((ee) => ee.provider === i),
    Q = Y.find((ee) => ee.slot === c) || Y[0];
  if (l === 241) {
    const ee = () => {
      if (!A.trim()) {
        B("저장할 API 키 값을 입력하세요.");
        return;
      }
      if (w.trim() && !/^[a-z0-9.-]+(\/[^\s]*)?$/i.test(w.trim())) {
        B("접속 주소 형식을 확인해 주세요. 예: api.example.invalid/v1");
        return;
      }
      if ((z(""), T)) {
        B("저장에 실패했어요. 기존 키를 그대로 써요.");
        return;
      }
      B(`키 저장 완료 · 기존 값 교체됨 (${i})`);
    };
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "API 키",
          hint: "저장에 실패하면 기존 키를 그대로 써요.",
          children: [
            e.jsx(FormSelect, {
              label: "프로바이더",
              value: i,
              options: cr,
              onChange: (ce) => {
                r(ce), B("");
              },
            }),
            e.jsxs(NaraControls.Label, {
              children: [
                e.jsx("span", { children: "API 키" }),
                e.jsx(NaraControls.Input, {
                  type: "password",
                  "aria-label": "API 키",
                  value: A,
                  onChange: (ce) => z(ce.target.value),
                  autoComplete: "off",
                }),
              ],
            }),
            e.jsx(FormInput, { label: "접속 주소", value: w, onChange: N }),
            e.jsx(FormItem, {
              title: "실패 상황 예시",
              sub: T ? "켜짐 · 실패 시 기존 키 유지" : "꺼짐",
              onClick: () => D((ce) => !ce),
            }),
          ],
        }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: ee,
            children: "저장",
          }),
        }),
        de && e.jsx(FormNotice, { children: de }),
      ],
    });
  }
  return l === 242
    ? e.jsxs("div", {
        className: "unit",
        children: [
          e.jsxs(FormSection, {
            title: "계정 진단",
            children: [
              e.jsx(FormSelect, {
                label: "진단 프로바이더",
                value: i,
                options: cr,
                onChange: (ee) => {
                  r(ee), u("계정 1"), se(!1), B("");
                },
              }),
              e.jsx(FormItem, {
                title: "로그인",
                sub: Q.status === "결제 중단" ? "결제 확인 필요" : "됨",
              }),
              e.jsx(FormItem, { title: "로그인 폴더", sub: Q.folder }),
              e.jsx(FormItem, { title: "CLI", sub: `${Q.cli} · 기본 실행 위치` }),
              e.jsx(FormItem, { title: "지금 쓰는 대화", sub: `${Q.activeRuns}개` }),
              e.jsx(FormItem, { title: "최근 점검", sub: J ? "방금 확인됨 · 정상" : "14:52 기준" }),
            ],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  se(!0), B(`${i} ${Q.slot} 진단 새로고침 완료`);
                },
                children: "다시 점검",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => B("진단 요약을 복사했어요. 키와 토큰 값은 가렸어요."),
                children: "진단 복사",
              }),
            ],
          }),
          de && e.jsx(FormNotice, { children: de }),
        ],
      })
    : l === 243
      ? e.jsxs("div", {
          className: "unit",
          children: [
            e.jsx(FormSection, {
              title: "이 계정을 지울까요?",
              hint: "아래 일이 멈춰요.",
              children: q
                ? e.jsx(FormNotice, {
                    children:
                      "Codex 계정 1개 삭제됨 · 남은 계정 2개 (계정 2 · 업무, 계정 3 · 예비)",
                  })
                : e.jsxs(e.Fragment, {
                    children: [
                      e.jsx(FormItem, { title: "가끔 실패하는 테스트 정리", sub: "대화" }),
                      e.jsx(FormItem, { title: "동의 확인 봇", sub: "봇" }),
                      e.jsx(FormNotice, {
                        children:
                          "일하는 중에는 강제로 지우지 않으며, 저장한 키와 연결 정보를 함께 정리해요.",
                      }),
                    ],
                  }),
            }),
            !q &&
              e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => B("삭제를 취소했어요. 계정을 그대로 유지해요."),
                    children: "취소",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    onClick: () => oe(!0),
                    children: "계정 삭제",
                  }),
                ],
              }),
            de && e.jsx(FormNotice, { children: de }),
          ],
        })
      : l === 295
        ? e.jsxs("div", {
            className: "unit",
            children: [
              e.jsxs(FormSection, {
                title: "구독 한도 시 자동 전환",
                hint: "약관 허용 범위에서 본인 계정끼리만 전환해요. 다른 회사 AI로는 바꾸지 않아요.",
                children: [
                  cr.map((ee) => {
                    const ce = pd.filter((O) => O.provider === ee);
                    return e.jsx(
                      FormItem,
                      {
                        title: `${ee} 자동 전환`,
                        sub: `계정 ${ce.length}개 · ${Z[ee] ? "켜짐" : "꺼짐"}`,
                        onClick: () => H((O) => ({ ...O, [ee]: !O[ee] })),
                      },
                      ee,
                    );
                  }),
                  e.jsx(FormSelect, {
                    label: "전환 시점",
                    value: U,
                    options: ["0% 도달 시", "잔여 10%", "잔여 15%", "잔여 20%"],
                    onChange: W,
                  }),
                ],
              }),
              e.jsx(FormSection, {
                title: "Codex 계정 상태",
                hint: "남은 양은 14:52에 잰 값이에요. 미확인 값은 나눠 채우지 않아요.",
                children: pd
                  .filter((ee) => ee.provider === "Codex")
                  .map((ee) =>
                    e.jsx(
                      FormItem,
                      {
                        title: `${ee.slot} · ${ee.label}`,
                        sub: `${ee.window} · ${ee.remain === "미확인" ? "한도 미확인" : `${ee.remain} 남음`} · ${ee.reset === "미확인" ? "초기화 미확인" : `${ee.reset} 초기화`}`,
                        children: e.jsx("span", { children: ee.status }),
                      },
                      ee.slot,
                    ),
                  ),
              }),
              (Z.Codex || Z.Claude || Z.Antigravity || Z["Grok Build"]) &&
                e.jsxs(FormNotice, {
                  children: [
                    Z.Codex ? "Codex 자동 전환 켜짐 · 예비 계정 제외 · " : "",
                    "전환 시점 ",
                    U,
                  ],
                }),
            ],
          })
        : l === 438
          ? e.jsxs("div", {
              className: "unit",
              children: [
                e.jsxs(FormSection, {
                  title: "Codex · 계정 1 (개인)",
                  children: [
                    e.jsx(FormItem, {
                      title: "한도 상태",
                      sub: "이번 주 · 0% 남음 · 13시간 8분 뒤 초기화",
                    }),
                    e.jsx(FormItem, { title: "진행 중인 일", sub: "1개 실행 중" }),
                    de && e.jsx(FormNotice, { children: de }),
                  ],
                }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => B("진행 중인 일이 있어 로그아웃할 수 없어요."),
                      children: "로그아웃",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => F(!0),
                      children: "그 일 보기",
                    }),
                  ],
                }),
                X &&
                  e.jsx(FormSection, {
                    title: "로그아웃을 막고 있는 일",
                    hint: "중지는 해당 대화나 봇의 설정에서만 할 수 있어요.",
                    children: e.jsx(FormItem, {
                      title: "배포 전 확인 목록",
                      sub: "실행 중 · Codex 계정 1 사용",
                    }),
                  }),
              ],
            })
          : e.jsxs("div", {
              className: "unit",
              children: [
                e.jsxs(FormSection, {
                  title: "프로바이더와 계정",
                  hint: "모든 프로바이더가 계정 1~N개를 따로 관리해요.",
                  children: [
                    e.jsx(FormSelect, {
                      label: "프로바이더",
                      value: i,
                      options: cr,
                      onChange: (ee) => {
                        r(ee), u("계정 1"), B("");
                      },
                    }),
                    e.jsx(FormSelect, {
                      label: "계정",
                      value: Q.slot,
                      options: Y.map((ee) => ee.slot),
                      onChange: (ee) => {
                        u(ee), B("");
                      },
                    }),
                    e.jsx(FormItem, {
                      title: `${Q.label} · ${Q.plan}`,
                      sub: `${Q.window} · ${Q.remain === "미확인" ? "한도 미확인" : `${Q.remain} 남음`} · ${Q.reset === "미확인" ? "초기화 미확인" : `${Q.reset} 초기화`}`,
                      children: e.jsx("span", { children: Q.status }),
                    }),
                  ],
                }),
                e.jsxs(FormSection, {
                  title: "실행 옵션",
                  children: [
                    e.jsx(FormItem, {
                      title: "보기만 하는 일은 막아 두기",
                      sub: d ? "켜짐 · 파일 수정 차단" : "꺼짐",
                      onClick: () => h((ee) => !ee),
                    }),
                    e.jsx(FormItem, {
                      title: "시작 전에 로그인 확인",
                      sub: x ? "켜짐" : "꺼짐",
                      onClick: () => j((ee) => !ee),
                    }),
                    e.jsx(FormSelect, {
                      label: "전용 프로젝트",
                      value: p,
                      options: ["없음", "agentflow-desk", "nara-mobile", "studio-web"],
                      onChange: y,
                    }),
                    e.jsx(FormItem, {
                      title: "이 AI 쓰기",
                      sub: g ? "켜짐" : "꺼짐",
                      onClick: () => S((ee) => !ee),
                    }),
                    e.jsx(FormItem, {
                      title: "이 휴대폰의 새 대화에 쓰기",
                      sub: v ? "허용" : "검증 전 기본 불가",
                      onClick: () => k((ee) => !ee),
                    }),
                  ],
                }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => h(!0),
                      children: "읽기 전용 막기 켜기",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => B(`${i} ${Q.slot} 한도와 로그인을 다시 확인했어요.`),
                      children: "로그인과 한도 다시 확인",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () =>
                        B(`저장됨 · 전용 프로젝트: ${p} · 읽기 전용 막기 ${d ? "켜짐" : "꺼짐"}`),
                      children: "계정 설정 저장",
                    }),
                  ],
                }),
                de && e.jsx(FormNotice, { children: de }),
              ],
            });
}
function P4({ index: l }) {
  const [i, r] = React.useState([
      { name: "BANK_TOKEN", usage: "입금 봇이 써요" },
      { name: "MAIL_KEY", usage: "메일 연결이 써요" },
      { name: "OLD_KEY", usage: "아무도 안 써요" },
    ]),
    [c, u] = React.useState(!0),
    [d, h] = React.useState(l === 244),
    [x, j] = React.useState(""),
    [p, y] = React.useState(""),
    [g, S] = React.useState(""),
    [v, k] = React.useState(""),
    A = () => {
      const z = p.trim().toUpperCase();
      if (!/^[A-Z][A-Z0-9_]*$/.test(z)) {
        k("이름은 영문 대문자와 숫자, 밑줄만 쓸 수 있어요.");
        return;
      }
      if (!g.trim()) {
        k("저장할 값을 입력해 주세요.");
        return;
      }
      r((w) => (w.some((N) => N.name === z) ? w : [...w, { name: z, usage: "방금 추가됨" }])),
        y(""),
        S(""),
        h(!1),
        k(`${z} 저장됨 (값 숨김)`);
    };
  return e.jsxs("div", {
    className: "unit",
    children: [
      d
        ? e.jsxs(FormSection, {
            title: "비밀 값 넣기",
            hint: "값은 이 컴퓨터의 키체인에만 있고, 여기에 다시 보이지 않아요.",
            children: [
              e.jsx(FormInput, { label: "이름", value: p, onChange: y }),
              e.jsxs(NaraControls.Label, {
                children: [
                  e.jsx("span", { children: "값" }),
                  e.jsx(NaraControls.Input, {
                    type: "password",
                    "aria-label": "값",
                    value: g,
                    onChange: (z) => S(z.target.value),
                    autoComplete: "off",
                  }),
                ],
              }),
              e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, { type: "button", onClick: () => h(!1), children: "취소" }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    onClick: A,
                    children: "넣기",
                  }),
                ],
              }),
            ],
          })
        : e.jsxs(e.Fragment, {
            children: [
              e.jsxs(FormSection, {
                title: "비밀 값",
                hint: "값은 이 컴퓨터의 키체인에만 있고, 여기에 다시 보이지 않아요.",
                children: [
                  i.map((z) =>
                    e.jsx(
                      FormItem,
                      {
                        title: z.name,
                        sub: z.usage,
                        children: e.jsxs("div", {
                          className: "bar",
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => {
                                y(z.name), h(!0);
                              },
                              children: "바꾸기",
                            }),
                            z.usage === "아무도 안 써요" &&
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                onClick: () => j(z.name),
                                children: `${z.name} 삭제`,
                              }),
                          ],
                        }),
                      },
                      z.name,
                    ),
                  ),
                  e.jsx(FormItem, {
                    title: "대화에서 비밀 값 요청 받기",
                    sub: c ? "켜짐" : "꺼짐",
                    onClick: () => u((z) => !z),
                  }),
                ],
              }),
              x &&
                e.jsx(FormSection, {
                  title: `${x} 항목을 지울까요?`,
                  children: e.jsxs(FormActions, {
                    children: [
                      e.jsx(NaraControls.Button, { type: "button", onClick: () => j(""), children: "취소" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          r((z) => z.filter((w) => w.name !== x)),
                            k(`${x} 항목을 지웠어요.`),
                            j("");
                        },
                        children: "삭제 확인",
                      }),
                    ],
                  }),
                }),
              e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => h(!0),
                  children: "비밀 값 넣기",
                }),
              }),
            ],
          }),
      v && e.jsx(FormNotice, { children: v }),
    ],
  });
}
function B4({ index: l }) {
  const [i, r] = React.useState("먼저 묻기"),
    [c, u] = React.useState("읽기 전용"),
    [d, h] = React.useState("전체 허용"),
    [x, j] = React.useState(!0),
    [p, y] = React.useState(!1),
    [g, S] = React.useState("agentflow-desk"),
    [v, k] = React.useState("3회"),
    [A, z] = React.useState("둘"),
    [w, N] = React.useState(!0),
    [T, D] = React.useState(!0),
    [Z, H] = React.useState("");
  return l === 102
    ? e.jsxs("div", {
        className: "unit",
        children: [
          e.jsxs(FormSection, {
            title: "검토 기준",
            hint: "최소 기준보다 약한 검토로는 시작할 수 없어요.",
            children: [
              e.jsx(FormSelect, {
                label: "저장소",
                value: g,
                options: ["agentflow-desk", "nara-mobile", "studio-web"],
                onChange: S,
              }),
              e.jsx(FormSelect, {
                label: "최대 검토 횟수",
                value: v,
                options: ["3회", "2회", "1회"],
                onChange: (U) => {
                  k(U), H("검토를 최대 " + U + "까지 진행해요.");
                },
              }),
              e.jsx(FormSelect, {
                label: "검토하는 모델",
                value: A,
                options: ["둘", "하나"],
                onChange: z,
              }),
              e.jsx(FormItem, {
                title: "같은 모델끼리는 안 됨",
                sub: w ? "켜짐" : "꺼짐",
                onClick: () => N((U) => !U),
              }),
              e.jsx(FormItem, {
                title: "한꺼번에 검토",
                sub: "서버 설정에서 노출이 제한되어 있어요.",
              }),
              e.jsx(FormItem, {
                title: "가장 깊게 생각하기",
                sub: T ? "켜짐" : "꺼짐",
                onClick: () => D((U) => !U),
              }),
            ],
          }),
          Z && e.jsx(FormNotice, { children: Z }),
        ],
      })
    : e.jsxs("div", {
        className: "unit",
        children: [
          e.jsxs(FormSection, {
            title: "권한과 안전",
            hint: "대화, 봇, 코딩 작업 모두 가장 높은 권한을 넘지 못해요.",
            children: [
              e.jsx(FormSelect, {
                label: "새 대화의 권한",
                value: i,
                options: ["먼저 묻기", "읽기 전용", "자동"],
                onChange: r,
              }),
              e.jsx(FormSelect, {
                label: "내가 없을 때",
                value: c,
                options: ["읽기 전용", "먼저 묻기"],
                onChange: u,
              }),
              e.jsx(FormSelect, {
                label: "가장 높은 권한",
                value: d,
                options: ["전체 허용", "먼저 묻기", "읽기 전용"],
                onChange: h,
              }),
              e.jsx(FormItem, {
                title: "위험한 일 미리 걸러내기",
                sub: x ? "켜짐" : "꺼짐",
                onClick: () => j((U) => !U),
              }),
            ],
          }),
          e.jsxs(FormSection, {
            title: "열린 대화 적용",
            hint: "개별 중지는 각 봇과 일정 설정에서만 해요.",
            children: [
              e.jsx(FormItem, { title: "상한과 다른 열린 대화", sub: "3개 있음" }),
              p
                ? e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs(FormNotice, {
                        children: ["3개가 ", d, " 권한으로 바뀌고, 높아지는 대화는 0개예요."],
                      }),
                      e.jsxs(FormActions, {
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => y(!1),
                            children: "취소",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => {
                              y(!1), H(`열린 대화 3개를 ${d}으로 낮췄어요.`);
                            },
                            children: "변경 확인",
                          }),
                        ],
                      }),
                    ],
                  })
                : e.jsx(FormActions, {
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => y(!0),
                      children: "열린 대화 맞추기",
                    }),
                  }),
            ],
          }),
          Z && e.jsx(FormNotice, { children: Z }),
        ],
      });
}
function O4({ index: l }) {
  const [i, r] = React.useState("80% 차면"),
    [c, u] = React.useState(!0),
    [d, h] = React.useState(!0),
    [x, j] = React.useState(!0),
    [p, y] = React.useState("입력창에 넣기"),
    [g, S] = React.useState(!1),
    [v, k] = React.useState("PM만"),
    [A, z] = React.useState(!0),
    [w, N] = React.useState(!1),
    [T, D] = React.useState(!0),
    [Z, H] = React.useState(!1),
    [U, W] = React.useState(!1),
    [q, oe] = React.useState(!0),
    [J, se] = React.useState("7일 뒤"),
    [X, F] = React.useState("30분"),
    [de, B] = React.useState(l === 105),
    [Y, Q] = React.useState([
      { name: "아이콘 바꾸기", size: 1.1, note: "커밋 2개 안 올림", protected: !0 },
      { name: "첫 화면 글", size: 0.4, note: "다 올림", protected: !1 },
      { name: "검색 정리", size: 1.6, note: "다 올림", protected: !1 },
    ]),
    [ee, ce] = React.useState(""),
    [O, ne] = React.useState("");
  if (de) {
    const ie = Y.reduce((E, L) => E + L.size, 0).toFixed(1);
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "공간 비우기",
          hint: "머지하지 않은 것이 있는 폴더는 지우지 않아요.",
          children: [
            e.jsx(FormItem, { title: "비울 수 있는 공간", sub: `남은 정리 대상 ${ie}GB` }),
            Y.map((E) =>
              e.jsx(
                FormItem,
                {
                  title: E.name,
                  sub: `${E.size}GB · ${E.note}`,
                  children: E.protected
                    ? e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => ne(`${E.name}: 올리지 않은 커밋이 있어 보호 중이에요.`),
                        children: "보기",
                      })
                    : e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => ce(E.name),
                        children: `${E.name} 비우기`,
                      }),
                },
                E.name,
              ),
            ),
          ],
        }),
        ee &&
          e.jsx(FormSection, {
            title: `${ee} 폴더를 비울까요?`,
            children: e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, { type: "button", onClick: () => ce(""), children: "취소" }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    Q((E) => E.filter((L) => L.name !== ee)),
                      ne(`${ee} 폴더를 정리했어요.`),
                      ce("");
                  },
                  children: "비우기 확인",
                }),
              ],
            }),
          }),
        l === 104 &&
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => B(!1),
              children: "작업 설정으로 돌아가기",
            }),
          }),
        O && e.jsx(FormNotice, { children: O }),
      ],
    });
  }
  return l === 103
    ? e.jsxs("div", {
        className: "unit",
        children: [
          e.jsxs(FormSection, {
            title: "대화",
            children: [
              e.jsx(FormSelect, {
                label: "앞 내용 줄이기",
                value: i,
                options: ["80% 차면", "70% 차면", "기본값"],
                onChange: r,
              }),
              e.jsx(FormItem, {
                title: "쉬는 동안 미리 줄이기",
                sub: c ? "켜짐" : "꺼짐",
                onClick: () => u((ie) => !ie),
              }),
              e.jsx(FormItem, {
                title: "끊기면 다시 하기",
                sub: d ? "켜짐" : "꺼짐",
                onClick: () => h((ie) => !ie),
              }),
              e.jsx(FormItem, {
                title: "추천 문구 보여 주기",
                sub: x ? "켜짐" : "꺼짐",
                onClick: () => j((ie) => !ie),
              }),
              e.jsx(FormSelect, {
                label: "추천 문구를 누르면",
                value: p,
                options: ["입력창에 넣기", "바로 보내기"],
                onChange: y,
              }),
              e.jsx(FormItem, {
                title: "PR 의견을 대화로",
                sub: g ? "켜짐" : "꺼짐",
                onClick: () => S((ie) => !ie),
              }),
              e.jsx(FormSelect, {
                label: "답을 짧게 하기",
                value: v,
                options: ["PM만", "모두", "끔"],
                onChange: k,
              }),
              e.jsx(FormItem, {
                title: "승인한 기억 쓰기",
                sub: A ? "켜짐" : "꺼짐",
                onClick: () => z((ie) => !ie),
              }),
            ],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => S(!0),
                children: "PR 의견을 대화로 켜기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => ne(`저장됨 · 답 짧게: ${v} · PR 의견 대화화 ${g ? "켜짐" : "꺼짐"}`),
                children: "대화 설정 저장",
              }),
            ],
          }),
          O && e.jsx(FormNotice, { children: O }),
        ],
      })
    : e.jsxs("div", {
        className: "unit",
        children: [
          e.jsxs(FormSection, {
            title: "실행 환경",
            hint: "Docker는 이 컴퓨터에 설치하지 않아 고를 수 없어요.",
            children: [
              e.jsx(FormItem, { title: "어디서 실행할까요", sub: "이 컴퓨터" }),
              e.jsx(FormItem, {
                title: "일하는 동안 잠자기 막기",
                sub: w ? "켜짐" : "꺼짐",
                onClick: () => N((ie) => !ie),
              }),
              e.jsx(FormItem, {
                title: "잠들었을 때 자동화 쉬기",
                sub: T ? "켜짐" : "꺼짐",
                onClick: () => D((ie) => !ie),
              }),
              e.jsx(FormItem, {
                title: "자동화 켜기",
                sub: Z ? "켜짐" : "꺼짐",
                onClick: () => H((ie) => !ie),
              }),
              e.jsx(FormItem, {
                title: "자동 개발",
                sub: U ? "켜짐" : "꺼짐",
                onClick: () => W((ie) => !ie),
              }),
              e.jsx(FormItem, {
                title: "개선 제안 받기",
                sub: q ? "켜짐" : "꺼짐",
                onClick: () => oe((ie) => !ie),
              }),
            ],
          }),
          e.jsxs(FormSection, {
            title: "정리와 대기 시간",
            children: [
              e.jsx(FormSelect, {
                label: "끝난 작업 폴더",
                value: J,
                options: ["7일 뒤", "14일 뒤", "30일 뒤"],
                onChange: se,
              }),
              e.jsx(FormSelect, {
                label: "단계별 최대 대기",
                value: X,
                options: ["15분", "30분", "60분"],
                onChange: F,
              }),
              e.jsx(FormItem, {
                title: "공간 비우기",
                sub: "3.1GB를 비울 수 있어요",
                onClick: () => B(!0),
              }),
            ],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { type: "button", onClick: () => W(!0), children: "자동 개발 켜기" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => ne(`저장됨 · 최대 대기 ${X} · 자동 개발 ${U ? "켜짐" : "꺼짐"}`),
                children: "작업 설정 저장",
              }),
            ],
          }),
          O && e.jsx(FormNotice, { children: O }),
        ],
      });
}
function L4({ index: l }) {
  const [i, r] = React.useState(!1),
    [c, u] = React.useState("매일"),
    [d, h] = React.useState(`theme = "dark"
locale = "ko"
autonomy = "ask"`),
    [p, y] = React.useState(!1),
    [g, S] = React.useState(!1),
    [v, k] = React.useState([!1, !1, !1]),
    [A, z] = React.useState(["테스트 정리"]),
    [w, N] = React.useState(l === 283),
    [T, D] = React.useState(l === 442),
    [Z, H] = React.useState("");
  if (l === 117)
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "업데이트",
          hint: "하던 일이 끝난 뒤에 앱이 다시 켜져요.",
          children: [
            e.jsx(FormItem, { title: "지금 버전", sub: "1.8" }),
            e.jsx(FormItem, { title: "새 버전", sub: "1.9 · 줄 선 말을 하나씩 보낼 수 있어요." }),
            e.jsx(FormItem, {
              title: "디스크 공간",
              sub: "지금 2GB 남음 · 10GB가 비어 있어야 옮기기를 해요.",
            }),
            e.jsx(FormItem, {
              title: "자동 업데이트",
              sub: i ? "켜짐" : "꺼짐",
              onClick: () => r((U) => !U),
            }),
            e.jsx(FormSelect, {
              label: "확인 주기",
              value: c,
              options: ["매일", "매주", "직접 확인"],
              onChange: u,
            }),
          ],
        }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => H("업데이트 명령을 복사했어요: brew upgrade nara"),
              children: "명령 복사",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () =>
                H("이전 버전으로 되돌리는 순서: 1) 백업 확인 2) 이전 버전 설치 3) 상태 점검"),
              children: "이전 버전 안내",
            }),
          ],
        }),
        Z && e.jsx(FormNotice, { children: Z }),
      ],
    });
  if (l === 119 || l === 283 || l === 440 || l === 442) {
    if (w) {
      const U = ["저장할 때 앱이 죽음", "테스트 정리", "그 밖의 10개"];
      return e.jsxs("div", {
        className: "unit",
        children: [
          e.jsx(FormSection, {
            title: "어떤 기록을 숨길까요?",
            hint: "대화는 지우지 않고 도구의 목록에서만 숨겨요.",
            children: U.map((W) =>
              e.jsx(
                FormItem,
                {
                  title: A.includes(W) ? `${W} 선택됨` : `${W} 선택`,
                  sub: "Codex 기록",
                  onClick: () => z((q) => (q.includes(W) ? q.filter((oe) => oe !== W) : [...q, W])),
                },
                W,
              ),
            ),
          }),
          e.jsxs(FormActions, {
            children: [
              l === 119 &&
                e.jsx(NaraControls.Button, { type: "button", onClick: () => N(!1), children: "돌아가기" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                disabled: !A.length,
                onClick: () => H(`${A.length}개 항목을 도구 목록에서 숨겼어요.`),
                children: "숨기기",
              }),
            ],
          }),
          Z && e.jsx(FormNotice, { children: Z }),
        ],
      });
    }
    return e.jsxs("div", {
      className: "unit",
      children: [
        l === 440 &&
          e.jsxs(FormSection, {
            title: "터미널에서 af를 못 찾아요",
            children: [
              e.jsx(FormNotice, {
                children: "설정 파일은 건드리지 않아요. 한 줄을 복사해 직접 넣어 주세요.",
              }),
              e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => H("터미널 설정 한 줄을 복사했어요."),
                  children: "한 줄 복사",
                }),
              }),
            ],
          }),
        l === 442 &&
          e.jsxs(FormSection, {
            title: T ? "Antigravity를 업데이트하는 중이에요" : "Antigravity 업데이트 완료",
            children: [
              e.jsx(FormNotice, {
                children: T
                  ? "끝날 때까지 새 답을 받지 못해요. 진행 중인 일은 기다려요."
                  : "새 버전 1.7 반영을 마쳤어요.",
              }),
              e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => D(!1),
                  children: "진행 상태 확인",
                }),
              }),
            ],
          }),
        e.jsxs(FormSection, {
          title: "AI 도구",
          children: [
            cr.map((U) =>
              e.jsx(
                FormItem,
                {
                  title: U,
                  sub: U === "Antigravity" ? (T ? "업데이트 중" : "1.7 · 최신") : "최신",
                },
                U,
              ),
            ),
            e.jsx(FormItem, { title: "작업 도구 af", sub: "1.8 · 최신" }),
          ],
        }),
        e.jsxs(FormSection, {
          title: "코드 도구와 권한",
          children: [
            e.jsx(FormItem, { title: "Kotlin", sub: "찾음" }),
            e.jsx(FormItem, { title: "TypeScript", sub: "찾음" }),
            e.jsx(FormItem, { title: "Rust", sub: "설치되지 않음" }),
            e.jsx(FormItem, { title: "화면 보기", sub: "허용됨" }),
            e.jsx(FormItem, { title: "누르고 적기", sub: "허용 안 함" }),
          ],
        }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => H("도구 상태를 다시 확인했어요."),
              children: "다시 점검",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => N(!0),
              children: "기록 숨기기 열기",
            }),
          ],
        }),
        Z && e.jsx(FormNotice, { children: Z }),
      ],
    });
  }
  if (l === 120) {
    const U = () => {
      const W = d
          .split(`
`)
          .map((oe) => oe.trim())
          .filter(Boolean),
        q = W.find((oe) => !/^[a-z_]+\s*=\s*.+$/i.test(oe));
      H(q ? `형식 오류: ${q}` : `문법 검사 통과 · ${W.length}줄`);
    };
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsx(FormSection, {
          title: "설정 파일",
          hint: "직접 고친 뒤 검사하고 저장하세요.",
          children: e.jsx(FormInput, {
            label: "설정 파일 원문",
            value: d,
            onChange: h,
            multiline: !0,
          }),
        }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, { type: "button", onClick: U, children: "검사만" }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => H("설정 초안을 저장했어요."),
              children: "저장",
            }),
          ],
        }),
        Z && e.jsx(FormNotice, { children: Z }),
      ],
    });
  }
  if (l === 121) return e.jsx(ProviderSetup.Entry, { legacy:true });
  if (l === 122)
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "기능 상태",
          children: [
            e.jsx(FormItem, { title: "대화", sub: "켜짐" }),
            e.jsx(FormItem, { title: "휴대폰 연결", sub: "켜짐 · 원격 기본 꺼짐" }),
            e.jsx(FormItem, { title: "자동 개발", sub: "꺼짐" }),
            e.jsx(FormItem, { title: "마지막 배포", sub: "어제 · 성공" }),
            e.jsx(FormItem, { title: "문제를 올릴 곳", sub: "운동 기록 앱의 이슈" }),
          ],
        }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => y(!0),
            children: "AI마다 되는 일 보기",
          }),
        }),
        p &&
          e.jsx(FormSection, {
            title: "AI마다 되는 일",
            children: cr.map((U) =>
              e.jsx(
                FormItem,
                {
                  title: U,
                  sub: `계정 ${pd.filter((W) => W.provider === U).length}개 · 대화, 검토`,
                },
                U,
              ),
            ),
          }),
      ],
    });
  if (l === 272)
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "앱 업데이트",
          hint: "1.9에서 바뀐 것",
          children: [
            e.jsx(FormNotice, { children: "지운 대화를 되살릴 수 있어요. 알림이 더 빨라요." }),
            g && e.jsx(FormNotice, { children: "1.9 알림을 숨겼어요." }),
          ],
        }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => H("로컬 시안에서는 스토어로 이동하지 않아요."),
              children: "스토어 열기",
            }),
            g
              ? e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    S(!1), H("1.9 알림을 다시 보여 줘요.");
                  },
                  children: "숨기기 취소",
                })
              : e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => S(!0),
                  children: "이 버전 숨기기",
                }),
          ],
        }),
        Z && e.jsx(FormNotice, { children: Z }),
      ],
    });
  if (l === 273) {
    const U = v.filter(Boolean).length,
      W = [
        "백업 파일을 새 컴퓨터에 두기 (2.1GB)",
        "새 컴퓨터에서 되살리기",
        "비밀 값과 로그인 다시 넣기 (옮기지 않아요)",
      ];
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "새 컴퓨터로 옮기기",
          hint: "새 컴퓨터는 멈춘 상태로 켜져요. 같은 일이 두 번 돌지 않게 하려는 거예요.",
          children: [
            W.map((q, oe) =>
              e.jsx(FormItem, { title: `${oe + 1}. ${q}`, sub: v[oe] ? "완료" : "대기" }, q),
            ),
            e.jsx(FormNotice, { children: `${U} / 3 단계 완료` }),
          ],
        }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => k((q) => [!0, q[1], q[2]]),
              children: "백업 확인 완료",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => k((q) => [q[0], !0, q[2]]),
              children: "복원 절차 확인",
            }),
          ],
        }),
      ],
    });
  }
  return l === 274
    ? e.jsxs("div", {
        className: "unit",
        children: [
          e.jsx(FormSection, {
            title: "설치 방법",
            hint: "Rust 도구를 내 폴더에 설치해요 (1.2GB)",
            children: e.jsx(FormItem, { title: "명령", sub: "rustup-init -y" }),
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => H("설치 명령을 복사했어요."),
                children: "명령 복사",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => H("로컬 예시에서 승인됨 · 실제 설치는 하지 않아요."),
                children: "설치 승인",
              }),
            ],
          }),
          Z && e.jsx(FormNotice, { children: Z }),
        ],
      })
    : e.jsxs("div", {
        className: "unit",
        children: [
          e.jsx(FormSection, {
            title: "설치 명령",
            hint: "설치는 컴퓨터에서 해요.",
            children: e.jsx(FormItem, { title: "명령", sub: "npm install -g claude-sdk" }),
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => H("설치는 컴퓨터에서 해요 · 명령 복사됨"),
              children: "복사",
            }),
          }),
          Z && e.jsx(FormNotice, { children: Z }),
        ],
      });
}
function H4({ index: l }) {
  const [i, r] = React.useState(""),
    [c, u] = React.useState(!1),
    [d, h] = React.useState("Mac"),
    [x, j] = React.useState("오른쪽 ⌥"),
    [p, y] = React.useState(!0),
    [g, S] = React.useState({ "확인 대기": !0, "진행 중인 일": !0, "앱 열기": !0 }),
    [v, k] = React.useState("상태"),
    [A, z] = React.useState("");
  if (l === 268)
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "문제 해결 정보",
          children: [
            e.jsx(FormItem, { title: "앱", sub: "1.8" }),
            e.jsx(FormItem, { title: "서버", sub: "1.8" }),
            e.jsx(FormItem, { title: "CLI", sub: "1.9" }),
            e.jsx(FormItem, { title: "연결", sub: "정상 · 12ms" }),
            e.jsx(FormItem, { title: "화면", sub: "1440 × 960" }),
            e.jsx(FormItem, {
              title: "결과 코드 뜻",
              sub: "0 통과, 1 실패, 2 막힘, 124 시간 초과",
            }),
          ],
        }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => z("백업 파일 12개 이상 없음"),
              children: "백업한 기록 검사",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => z("문제 해결 정보를 복사했어요."),
              children: "모두 복사",
            }),
          ],
        }),
        A && e.jsx(FormNotice, { children: A }),
      ],
    });
  if (l === 269) {
    const w = [
        { code: "0", label: "끝까지 했어요", fix: "추가 조치가 필요 없어요." },
        {
          code: "1",
          label: "명령이 실패했어요",
          fix: "실패한 단계의 오류 원문을 확인하고 다시 실행하세요.",
        },
        {
          code: "2",
          label: "사람이 정해야 해요",
          fix: "확인함에서 승인이나 선택을 마친 뒤 이어서 하세요.",
        },
        {
          code: "124",
          label: "시간이 다 됐어요",
          fix: "시간 제한을 늘리거나 나눠서 다시 실행해요.",
        },
      ],
      N = w.find((T) => T.code === i);
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsx(FormSection, {
          title: "결과 코드 뜻",
          hint: "코드를 누르면 다음 조치를 보여 줘요.",
          children: w.map((T) =>
            e.jsx(FormItem, { title: T.code, sub: T.label, onClick: () => r(T.code) }, T.code),
          ),
        }),
        N && e.jsx(FormNotice, { children: `${N.code}: ${N.fix}` }),
      ],
    });
  }
  if (l === 270)
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "앱 정보",
          children: [
            e.jsx(FormItem, { title: "Nara", sub: "앱 1.8 · 서버 1.8" }),
            e.jsx(FormItem, { title: "오픈소스 라이선스", sub: "142개" }),
          ],
        }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => u(!0),
              children: "오픈소스 라이선스",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => z("1.9 버전이 있어요."),
              children: "새 버전 확인",
            }),
          ],
        }),
        c &&
          e.jsx(FormNotice, { children: "라이선스 142개 목록 미리보기 · MIT, Apache-2.0 외 포함" }),
        A && e.jsx(FormNotice, { children: A }),
      ],
    });
  if (l === 271) {
    const w = d === "Mac" ? "⌘" : "Ctrl";
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsx("div", {
          className: "bar",
          children: ["Mac", "다른 OS"].map((N) =>
            e.jsx(
              NaraControls.Button,
              { type: "button", "aria-pressed": d === N, onClick: () => h(N), children: N },
              N,
            ),
          ),
        }),
        e.jsxs(FormSection, {
          title: "단축키",
          hint: d === "다른 OS" ? "미리보기 표시예요. 실제 단축키는 바뀌지 않아요." : "",
          children: [
            e.jsx(FormItem, { title: "검색", sub: `${w} K` }),
            e.jsx(FormItem, { title: "새 대화", sub: `${w} N` }),
            e.jsx(FormItem, { title: "이 대화에서 찾기", sub: `${w} F` }),
            e.jsx(FormItem, { title: "오른쪽 패널", sub: `${w} J` }),
            e.jsx(FormItem, { title: "닫기", sub: `${w} W` }),
            e.jsx(FormItem, { title: "설정", sub: `${w} ,` }),
            e.jsx(FormSelect, {
              label: "누르고 말하기 단축키",
              value: x,
              options: ["오른쪽 ⌥", "오른쪽 ⌘", "Fn"],
              onChange: j,
            }),
          ],
        }),
        e.jsx(FormNotice, { children: `누르고 말하기: ${x}` }),
      ],
    });
  }
  if (l === 281) {
    const w = Object.values(g).filter(Boolean).length;
    return e.jsxs("div", {
      className: "unit",
      children: [
        e.jsxs(FormSection, {
          title: "Mac 메뉴 막대",
          hint: "메뉴 막대에 표시할 항목만 골라요.",
          children: [
            e.jsx(FormItem, {
              title: "메뉴 막대에 보이기",
              sub: p ? "켜짐" : "꺼짐",
              onClick: () => y((N) => !N),
            }),
            Object.entries(g).map(([N, T]) =>
              e.jsx(
                FormItem,
                {
                  title: T ? `${N} 숨기기` : `${N} 보이기`,
                  sub: T ? "표시 중" : "숨김",
                  onClick: () => S((D) => ({ ...D, [N]: !D[N] })),
                },
                N,
              ),
            ),
          ],
        }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => z(`표시 항목 ${w}개 저장됨`),
            children: "메뉴 막대 적용",
          }),
        }),
        A && e.jsx(FormNotice, { children: A }),
      ],
    });
  }
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx("div", {
        className: "bar",
        children: ["모두", "상태", "색", "봇 얼굴"].map((w) =>
          e.jsx(
            NaraControls.Button,
            { type: "button", "aria-pressed": v === w, onClick: () => k(w), children: w },
            w,
          ),
        ),
      }),
      (v === "모두" || v === "상태") &&
        e.jsxs(FormSection, {
          title: "상태 표시",
          children: [
            e.jsx(FormItem, { title: "확인함", sub: "끝난 일" }),
            e.jsx(FormItem, { title: "하는 중", sub: "진행 중인 일" }),
            e.jsx(FormItem, { title: "확인 안 됨", sub: "아직 모르는 일" }),
          ],
        }),
      (v === "모두" || v === "색") &&
        e.jsxs(FormSection, {
          title: "색 의미",
          children: [
            e.jsx(FormItem, { title: "초록", sub: "끝남, 맞음" }),
            e.jsx(FormItem, { title: "빨강", sub: "실패, 되돌릴 수 없음" }),
            e.jsx(FormItem, { title: "파랑", sub: "내가 볼 것" }),
          ],
        }),
      (v === "모두" || v === "봇 얼굴") &&
        e.jsxs(FormSection, {
          title: "봇 얼굴",
          hint: "봇 캐릭터 예시 2개 표시 중",
          children: [
            e.jsx(FormItem, { avatar: 0, title: "입금 봇", sub: "캐릭터 예시 1" }),
            e.jsx(FormItem, { avatar: 3, title: "편집 봇", sub: "캐릭터 예시 2" }),
          ],
        }),
    ],
  });
}
function G4() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("가게 소식 카드 사본"),
    [u, d] = React.useState("");
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsx(FormSection, {
        title: "같은 이름의 틀이 있어요",
        children: e.jsx(FormNotice, {
          children:
            "“가게 소식 카드”를 덮어쓸까요? 새 이름으로 사본을 저장하면 기존 틀을 지킬 수 있어요.",
        }),
      }),
      l === "" &&
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => i("copy"),
              children: "새 이름으로",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => i("overwrite"),
              children: "덮어쓰기",
            }),
          ],
        }),
      l === "copy" &&
        e.jsxs(FormSection, {
          title: "사본 저장",
          children: [
            e.jsx(FormInput, { label: "새 틀 이름", value: r, onChange: c }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, { type: "button", onClick: () => i(""), children: "취소" }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  disabled: !r.trim(),
                  onClick: () => {
                    d(`${r.trim()}로 따로 저장했어요.`), i("done");
                  },
                  children: "사본 저장",
                }),
              ],
            }),
          ],
        }),
      l === "overwrite" &&
        e.jsxs(FormSection, {
          title: "덮어쓰기 확인",
          children: [
            e.jsx(FormNotice, { children: "기존 “가게 소식 카드” 내용이 새 파일로 바뀌어요." }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, { type: "button", onClick: () => i(""), children: "취소" }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    d("기존 틀을 덮어썼어요."), i("done");
                  },
                  children: "덮어쓰기 확인",
                }),
              ],
            }),
          ],
        }),
      u && e.jsx(FormNotice, { children: u }),
    ],
  });
}
function Y4({ index: l }) {
  return l === 84
    ? e.jsx(N4, {})
    : l === 85
      ? e.jsx(w4, {})
      : l === 86
        ? e.jsx(M4, {})
        : l === 87
          ? e.jsx(A4, {})
          : l === 89
            ? e.jsx(D4, {})
            : l === 90
              ? e.jsx(T4, {})
              : l === 91 || l === 238 || l === 444
                ? e.jsx(z4, { index: l })
                : l === 92 || l === 94 || l === 239
                  ? e.jsx(R4, { index: l })
                  : l === 98
                    ? e.jsx(Z4, {})
                    : [99, 241, 242, 243, 295, 438].includes(l)
                      ? e.jsx(E4, { index: l })
                      : l === 100 || l === 244
                        ? e.jsx(P4, { index: l })
                        : l === 101 || l === 102
                          ? e.jsx(B4, { index: l })
                          : l === 103 || l === 104 || l === 105
                            ? e.jsx(O4, { index: l })
                            : [117, 119, 120, 121, 122, 272, 273, 274, 282, 283, 440, 442].includes(
                                  l,
                                )
                              ? e.jsx(L4, { index: l })
                              : [268, 269, 270, 271, 281, 285].includes(l)
                                ? e.jsx(H4, { index: l })
                                : l === 446
                                  ? e.jsx(G4, {})
                                  : e.jsx(FormNotice, { children: "지원하지 않는 항목이에요." });
}
function U4() {
  const [l, i] = React.useState([
      { title: "안 쓰는 그림 삭제", source: "스스로 찾음" },
      { title: "버튼 간격 맞추기", source: "이슈 #121" },
    ]),
    [r, c] = React.useState(!1),
    [u, d] = React.useState(""),
    [h, x] = React.useState(""),
    [j, p] = React.useState(""),
    [y, g] = React.useState(9),
    [S, v] = React.useState("머지 전에 묻기"),
    k = () => {
      const A = u.trim();
      if (!A) {
        p("넣을 할 일을 먼저 적어 주세요.");
        return;
      }
      i((z) => [{ title: A, source: "직접 추가" }, ...z]),
        d(""),
        c(!1),
        p(`할 일을 넣었어요: ${A}`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      j && e.jsx(FormNotice, { children: j }),
      e.jsxs(FormSection, {
        title: "이번 주 요약",
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "이번 주에 끝낸 일" }),
              e.jsx("strong", { children: `${y}개 · 다시 고친 것 1개` }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "오늘 남은 한도" }),
              e.jsx("strong", { children: "3,800원 (5,000원 가운데 1,200원 씀)" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "지금 하는 일" }),
              e.jsx("strong", { children: "어두운 화면 글자 · 만드는 중 · 6분" }),
            ],
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "할 일",
        hint: `${l.length}개`,
        children: [
          l.map((A, z) => e.jsx(FormItem, { title: A.title, sub: A.source }, `${A.title}-${z}`)),
          r &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "새 할 일", value: u, onChange: d }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: k,
                      children: "추가 완료",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!1), children: "취소" }),
                  ],
                }),
              ],
            }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!0), children: "넣기" }),
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "내가 볼 것",
        children: [
          e.jsx(FormItem, {
            title: "계획 승인",
            sub: "만들기 전에 봐요",
            onClick: () => x("plan"),
            children: e.jsx("span", { children: "1" }),
          }),
          e.jsx(FormItem, {
            title: "표본 다시 보기",
            sub: "끝낸 일 가운데 3개",
            onClick: () => x("sample"),
            children: e.jsx("span", { children: "3" }),
          }),
          e.jsx(FormItem, {
            title: "건너뛴 이슈",
            sub: "이유 보기",
            onClick: () => x("skip"),
            children: e.jsx("span", { children: "2" }),
          }),
          e.jsx(FormItem, { title: "얼마나 맡길지", sub: S, onClick: () => x("level") }),
          e.jsx(FormItem, { title: "성적표", sub: "지난 4주", onClick: () => x("score") }),
        ],
      }),
      h === "plan" &&
        e.jsxs(FormSection, {
          title: "계획 승인 1개",
          children: [
            e.jsx(FormItem, { title: "어두운 화면 글자", sub: "고칠 파일 2개 · 예상 약 300원" }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    x(""), p("계획을 승인했어요.");
                  },
                  children: "승인하기",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => x(""), children: "닫기" }),
              ],
            }),
          ],
        }),
      h === "sample" &&
        e.jsxs(FormSection, {
          title: "표본 다시 보기",
          children: [
            e.jsx(FormItem, { title: "글자 간격 고침", sub: "PR #478 · 변경 전후 2장" }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    x(""), p("표본을 괜찮다고 남겼어요.");
                  },
                  children: "괜찮아요",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => x(""), children: "닫기" }),
              ],
            }),
          ],
        }),
      h === "skip" &&
        e.jsxs(FormSection, {
          title: "건너뛴 이슈 2개",
          children: [
            e.jsx(FormItem, { title: "#99 결제 바꾸기", sub: "보호된 폴더를 건드려요" }),
            e.jsx(FormItem, { title: "#87 새 로고", sub: "사람이 정할 일이에요" }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, { type: "button", onClick: () => x(""), children: "닫기" }),
            }),
          ],
        }),
      h === "level" &&
        e.jsxs(FormSection, {
          title: "얼마나 맡길지",
          children: [
            e.jsx(FormSelect, {
              label: "자율 수준",
              value: S,
              options: ["계획마다 묻기", "머지 전에 묻기", "조건 맞으면 자동 머지"],
              onChange: v,
            }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  x(""), p(`자동 개발 수준을 ${S}로 바꿨어요.`);
                },
                children: "저장",
              }),
            }),
          ],
        }),
      h === "score" &&
        e.jsxs(FormSection, {
          title: "성적표 · 지난 4주",
          children: [
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "머지한 일" }),
                e.jsx("strong", { children: "31개 (맡긴 일 36개)" }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "되돌린 일" }),
                e.jsx("strong", { children: "1개 (3%)" }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "작업 1건당 비용" }),
                e.jsx("strong", { children: "420원 중앙값" }),
              ],
            }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, { type: "button", onClick: () => x(""), children: "닫기" }),
            }),
          ],
        }),
      e.jsx(FormSection, {
        title: "바로 실행",
        children: e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => {
                g((A) => A + 1), p("방금 한 번 실행을 시작했어요.");
              },
              children: "지금 한 번 실행하기",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => p("PM과 대화를 열었어요."),
              children: "PM과 이야기하기",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => p("찾기 · 계획 · 만들기 · 검토 · PR 순으로 진행해요."),
              children: "단계마다 어디 있는지",
            }),
          ],
        }),
      }),
    ],
  });
}
function Q4() {
  const [l, i] = React.useState([]),
    [r, c] = React.useState(""),
    [u, d] = React.useState(!1),
    [h, x] = React.useState("running"),
    [j, p] = React.useState(!1),
    [y, g] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      y && e.jsx(FormNotice, { children: y }),
      e.jsxs(FormSection, {
        title: "찾아보기와 요약",
        children: [
          e.jsx(FormItem, {
            title: "할 일 찾아보기",
            sub: "고치지 않고 찾기만 해요",
            onClick: () => {
              i([
                { title: "중복된 안내 문구 정리", reason: "설정 화면 2곳" },
                { title: "날짜 형식 통일", reason: "목록 화면 1곳" },
              ]),
                g("코드 수정 없이 후보 2개를 찾았어요.");
            },
          }),
          e.jsx(FormItem, {
            title: "오늘 요약 만들기",
            sub: "끝낸 일과 남은 일을 한눈에 정리해요",
            onClick: () => {
              c("오늘 끝낸 일 3개, 진행 중 1개, 오늘 쓴 한도 1,200원이에요."),
                g("오늘 요약을 만들었어요.");
            },
          }),
          e.jsx(FormItem, {
            title: "단계와 용어 안내",
            sub: "찾기부터 PR까지 흐름을 봐요",
            onClick: () => d((S) => !S),
          }),
        ],
      }),
      l.length > 0 &&
        e.jsx(FormSection, {
          title: "찾은 후보",
          children: l.map((S) => e.jsx(FormItem, { title: S.title, sub: S.reason }, S.title)),
        }),
      r && e.jsx(FormSection, { title: "오늘 요약", children: e.jsx("p", { children: r }) }),
      u &&
        e.jsxs(FormSection, {
          title: "단계와 용어 안내",
          children: [
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "찾기" }),
                e.jsx("strong", { children: "할 일 후보를 읽고 모아요" }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "계획" }),
                e.jsx("strong", { children: "고칠 파일과 예상 비용을 적어요" }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "검토" }),
                e.jsx("strong", { children: "변경 내용과 테스트 결과를 확인해요" }),
              ],
            }),
            e.jsxs("div", {
              className: "pair",
              children: [
                e.jsx("span", { children: "PR" }),
                e.jsx("strong", { children: "기준을 통과한 변경만 올려요" }),
              ],
            }),
          ],
        }),
      e.jsxs(FormSection, {
        title: "이 프로젝트의 다음 자동 실행",
        hint: "진행 중인 대화는 건드리지 않아요",
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "현재 상태" }),
              e.jsx("strong", {
                children:
                  h === "running"
                    ? "다음 자동 실행 켜짐"
                    : h === "draining"
                      ? "현재 작업 뒤 쉬기"
                      : "다음 자동 실행 쉼",
              }),
            ],
          }),
          h === "running"
            ? e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => p(!0),
                  children: "다음 자동 실행 쉬기",
                }),
              })
            : e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    x("running"), g("이 프로젝트의 다음 자동 실행을 다시 켰어요.");
                  },
                  children: "다시 켜기",
                }),
              }),
          j &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, {
                  children:
                    "하던 일과 열린 대화는 그대로 두고 이 프로젝트의 다음 자동 실행만 쉽니다.",
                }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        x("draining"), p(!1), g("하던 일만 마친 뒤 다음 자동 실행을 쉬어요.");
                      },
                      children: "현재 작업 뒤 쉬기",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => p(!1), children: "취소" }),
                  ],
                }),
              ],
            }),
        ],
      }),
    ],
  });
}
function V4() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("버그 고치기"),
    [u, d] = React.useState(""),
    [h, x] = React.useState([
      { title: "안 쓰는 그림 삭제", kind: "정리" },
      { title: "버튼 간격 맞추기", kind: "화면 다듬기" },
    ]),
    [j, p] = React.useState(""),
    [y, g] = React.useState(""),
    S = () => {
      const v = l.trim();
      if (!v) {
        g("무엇을 할지 한 줄 이상 적어 주세요.");
        return;
      }
      x((k) => [{ title: v, kind: r }, ...k]),
        i(""),
        d(""),
        g(""),
        p(`할 일 목록에 넣었어요: ${v}`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      y && e.jsx(FormNotice, { children: y }),
      j && e.jsx(FormNotice, { children: j }),
      e.jsxs(FormSection, {
        title: "할 일 넣기",
        children: [
          e.jsx(FormInput, { label: "무엇을 할까요?", value: l, onChange: i, multiline: !0 }),
          e.jsx(FormSelect, {
            label: "일 종류",
            value: r,
            options: ["버그 고치기", "화면 다듬기", "정리", "테스트 추가"],
            onChange: c,
          }),
          e.jsx(FormInput, { label: "참고 메모", value: u, onChange: d }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: S,
              children: "넣기",
            }),
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "대기 중인 할 일",
        hint: `${h.length}개`,
        children: h.map((v, k) =>
          e.jsx(FormItem, { title: v.title, sub: v.kind }, `${v.title}-${k}`),
        ),
      }),
    ],
  });
}
function K4() {
  const [l, i] = React.useState("만들기"),
    [r, c] = React.useState("버그 고치기"),
    [u, d] = React.useState(!1),
    [h, x] = React.useState(!1),
    [j, p] = React.useState(!1),
    [y, g] = React.useState("");
  return j
    ? e.jsxs(FormSection, {
        title: "버린 일",
        children: [
          e.jsx(FormNotice, { children: "어두운 화면 글자 작업을 대기열에서 버렸어요." }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => {
                p(!1), g("작업을 다시 불러왔어요.");
              },
              children: "되돌리기",
            }),
          }),
        ],
      })
    : e.jsxs(e.Fragment, {
        children: [
          y && e.jsx(FormNotice, { children: y }),
          e.jsxs(FormSection, {
            title: "어두운 화면 글자",
            hint: `현재 단계: ${l}`,
            children: [
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "단계 순서" }),
                  e.jsx("strong", { children: "찾기 · 계획 · 나 · 만들기 · 검토 · PR" }),
                ],
              }),
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "걸린 시간" }),
                  e.jsx("strong", { children: "6분" }),
                ],
              }),
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "쓴 돈" }),
                  e.jsx("strong", { children: "180원" }),
                ],
              }),
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "PR" }),
                  e.jsx("strong", { children: "아직 없음" }),
                ],
              }),
              e.jsx(FormSelect, {
                label: "일 종류",
                value: r,
                options: ["버그 고치기", "화면 다듬기", "정리", "테스트 추가"],
                onChange: c,
              }),
              e.jsxs("div", {
                className: "pair",
                children: [
                  e.jsx("span", { children: "선택한 종류" }),
                  e.jsx("strong", { children: r }),
                ],
              }),
            ],
          }),
          u &&
            e.jsxs(FormSection, {
              title: "계획 내용",
              children: [
                e.jsx("p", {
                  children:
                    "설정 화면의 회색 글자 2곳을 더 진하게 바꾸고 밝은 화면과 어두운 화면을 함께 비교해요.",
                }),
                e.jsx(FormActions, {
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => d(!1),
                    children: "계획 닫기",
                  }),
                }),
              ],
            }),
          e.jsxs(FormSection, {
            title: "작업 조작",
            children: [
              e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => d((S) => !S),
                    children: "계획 보기",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    onClick: () => {
                      i("검토"), g("검토 단계부터 다시 시작했어요.");
                    },
                    children: "검토부터 다시",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => {
                      i("만들기"), g("처음 만들기 단계부터 다시 시작했어요.");
                    },
                    children: "처음부터 다시 만들기",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => g("남은 일 1개를 이슈 초안으로 만들었어요."),
                    children: "이슈로 만들기",
                  }),
                  e.jsx(NaraControls.Button, { type: "button", onClick: () => x(!0), children: "버리기" }),
                ],
              }),
              h &&
                e.jsxs(e.Fragment, {
                  children: [
                    e.jsx(FormNotice, {
                      children: "이 작업을 버릴까요? 지금까지 바꾼 임시 내용은 지워져요.",
                    }),
                    e.jsxs(FormActions, {
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: () => {
                            x(!1), p(!0);
                          },
                          children: "버리기 확인",
                        }),
                        e.jsx(NaraControls.Button, { type: "button", onClick: () => x(!1), children: "취소" }),
                      ],
                    }),
                  ],
                }),
            ],
          }),
        ],
      });
}
function J4() {
  const [l, i] = React.useState("머지 전에 묻기"),
    [r, c] = React.useState("5,000원"),
    [u, d] = React.useState(!0),
    [h, x] = React.useState(!0),
    [j, p] = React.useState(!0),
    [y, g] = React.useState(!1),
    [S, v] = React.useState(`payment
.env`),
    [k, A] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      k && e.jsx(FormNotice, { children: k }),
      e.jsxs(FormSection, {
        title: "얼마나 맡길지",
        children: [
          e.jsx(FormSelect, {
            label: "얼마나 맡길지",
            value: l,
            options: ["계획마다 묻기", "머지 전에 묻기", "조건 맞으면 자동 머지"],
            onChange: i,
          }),
          e.jsx(FormSelect, {
            label: "하루 비용 한도",
            value: r,
            options: ["3,000원", "5,000원", "10,000원"],
            onChange: c,
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "지키기",
        children: [
          e.jsx(FormItem, {
            title: "이슈 자동으로 받기",
            sub: u ? "켜짐" : "꺼짐",
            onClick: () => d((z) => !z),
          }),
          e.jsx(FormItem, {
            title: "배운 것 넣어 주기",
            sub: h ? "켜짐" : "꺼짐",
            onClick: () => x((z) => !z),
          }),
          e.jsx(FormItem, {
            title: "같은 파일을 고치면 기다리기",
            sub: j ? "켜짐" : "꺼짐",
            onClick: () => p((z) => !z),
          }),
          e.jsx(FormItem, {
            title: "건드리지 않을 폴더",
            sub: `${
              S.split(`
`).filter((z) => z.trim()).length
            }개 보호 중`,
            onClick: () => g((z) => !z),
          }),
        ],
      }),
      y &&
        e.jsxs(FormSection, {
          title: "보호 폴더 목록",
          children: [
            e.jsx(FormInput, { label: "보호 폴더", value: S, onChange: v, multiline: !0 }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  g(!1), A("보호 폴더 목록을 반영했어요.");
                },
                children: "목록 닫기",
              }),
            }),
          ],
        }),
      e.jsx(FormSection, {
        title: "확인",
        children: e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => A(`${l} · 하루 한도 ${r}`),
            children: "저장",
          }),
        }),
      }),
    ],
  });
}
function q4() {
  const [l, i] = React.useState("운동 기록 앱"),
    [r, c] = React.useState("고치고 확인하기"),
    [u, d] = React.useState("자동"),
    [h, x] = React.useState("test, lint"),
    [j, p] = React.useState("보통"),
    [y, g] = React.useState("먼저 묻기"),
    [S, v] = React.useState("쓰지 않기"),
    [k, A] = React.useState("1.2GB"),
    [z, w] = React.useState(!0),
    [N, T] = React.useState(!1),
    [D, Z] = React.useState(""),
    [H, U] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      H && e.jsx(FormNotice, { children: H }),
      e.jsxs(FormSection, {
        title: "기본 정보",
        children: [
          e.jsx(FormInput, { label: "이름", value: l, onChange: i }),
          e.jsx(FormSelect, {
            label: "기본 워크플로",
            value: r,
            options: ["고치고 확인하기", "계획부터 묻기", "검토 강화 배포"],
            onChange: c,
          }),
          e.jsx(FormSelect, {
            label: "기본 모델",
            value: u,
            options: ["자동", "빠른 응답", "품질 우선"],
            onChange: d,
          }),
          e.jsx(FormInput, { label: "검사 명령", value: h, onChange: x }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "작업 폴더" }),
              e.jsx("strong", { children: "workout-app" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "작업 도구 상태" }),
              e.jsx("strong", { children: "문제 없음" }),
            ],
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "새 대화는 이렇게",
        children: [
          e.jsx(FormSelect, {
            label: "생각하는 정도",
            value: j,
            options: ["낮음", "보통", "높음"],
            onChange: p,
          }),
          e.jsx(FormSelect, {
            label: "권한",
            value: y,
            options: ["읽기만", "먼저 묻기", "자동 진행"],
            onChange: g,
          }),
          e.jsx(FormSelect, {
            label: "코드 주석",
            value: S,
            options: ["쓰지 않기", "필요한 이유만"],
            onChange: v,
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "마지막 검사" }),
              e.jsx("strong", { children: "test 통과 · lint 통과" }),
            ],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => U(`저장했어요: ${l} · ${u}`),
                children: "저장",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => U("프로젝트 정보를 새로 읽었어요."),
                children: "프로젝트 정보 새로 읽기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => U("설정 검사 결과 규칙에 맞아요."),
                children: "설정 검사",
              }),
            ],
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "정리",
        children: [
          e.jsx(FormItem, { title: "작업 공간 비우기", sub: k, onClick: () => Z("clean") }),
          e.jsx(FormItem, {
            title: "보관하기",
            sub: N ? "보관됨 · 대화는 그대로 남아요" : "대화는 그대로 남아요",
            onClick: () => Z("archive"),
          }),
          e.jsx(FormItem, {
            title: "GitHub 연결 끊기",
            sub: z ? "연결됨" : "연결 끊김",
            onClick: () => Z("unlink"),
          }),
          e.jsx(FormItem, {
            title: "목록에서 빼기",
            sub: "폴더는 지우지 않아요",
            onClick: () => Z("remove"),
          }),
          D === "clean" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsxs(FormNotice, { children: ["임시 작업 공간 ", k, "를 비울까요?"] }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        A("0MB"), Z(""), U("작업 공간 1.2GB를 비웠어요.");
                      },
                      children: "비우기 확인",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => Z(""), children: "취소" }),
                  ],
                }),
              ],
            }),
          D === "archive" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, { children: "이 프로젝트를 보관할까요? 대화는 그대로 남아요." }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        T(!0), Z(""), U("프로젝트를 보관했어요. 대화는 그대로 있어요.");
                      },
                      children: "보관 확인",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => Z(""), children: "취소" }),
                  ],
                }),
              ],
            }),
          D === "unlink" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, {
                  children: "GitHub 연결을 끊을까요? 로컬 파일은 지우지 않아요.",
                }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        w(!1), Z(""), U("GitHub 연결을 끊었어요.");
                      },
                      children: "연결 끊기 확인",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => Z(""), children: "취소" }),
                  ],
                }),
              ],
            }),
          D === "remove" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, { children: "목록에서만 빼고 프로젝트 폴더는 지우지 않아요." }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        Z(""), U("목록에서 뺐어요. 폴더는 그대로 남아 있어요.");
                      },
                      children: "빼기 확인",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => Z(""), children: "취소" }),
                  ],
                }),
              ],
            }),
        ],
      }),
    ],
  });
}
function X4() {
  const [l, i] = React.useState("지침"),
    [r, c] = React.useState({
      "AGENTS.md": "테스트를 먼저 쓰고, 날짜는 한국 시간으로 적어요.",
      "제품 방향": "짧고 쉬운 한국어로 안내하고 사용자 승인을 먼저 받아요.",
      규칙표: "주석 금지 · 비밀 파일 금지 · 테스트 먼저 실행",
    }),
    [u, d] = React.useState(!1),
    [h, x] = React.useState(""),
    [j, p] = React.useState("확인 필요"),
    [y, g] = React.useState(""),
    S = l === "지침" ? "AGENTS.md" : l,
    v = () => {
      const k = h.trim();
      if (!k) {
        g("새 파일 이름을 먼저 적어 주세요.");
        return;
      }
      c((A) => ({ ...A, [k]: "새 규칙 내용을 적어 주세요." })),
        i(k),
        x(""),
        d(!1),
        g(`${k} 파일을 만들었어요.`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      y && e.jsx(FormNotice, { children: y }),
      e.jsxs(FormSection, {
        title: "지침과 규칙",
        hint: "모든 프로젝트 공통 지침 별도",
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["지침", "제품 방향", "규칙표"].map((k) =>
              e.jsx(
                NaraControls.Button,
                { type: "button", "aria-pressed": l === k, onClick: () => i(k), children: k },
                k,
              ),
            ),
          }),
          e.jsx(FormInput, {
            label: S,
            value: r[S] || "",
            onChange: (k) => c((A) => ({ ...A, [S]: k })),
            multiline: !0,
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => g(`${S} 내용을 저장했어요.`),
                children: "저장",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => d((k) => !k), children: "새 파일" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  p("세 도구 모두 같음"),
                    g("Claude, Codex, Antigravity 세 도구에 똑같이 맞췄어요.");
                },
                children: "세 도구에 똑같이 맞추기",
              }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "도구 맞추기 상태" }),
              e.jsx("strong", { children: j }),
            ],
          }),
        ],
      }),
      u &&
        e.jsxs(FormSection, {
          title: "새 지침 파일",
          children: [
            e.jsx(FormInput, { label: "파일 이름", value: h, onChange: x }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: v,
                  children: "만들기",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => d(!1), children: "취소" }),
              ],
            }),
          ],
        }),
      e.jsx(FormSection, {
        title: "파일 목록",
        children: Object.keys(r).map((k) =>
          e.jsx(
            FormItem,
            {
              title: `${k} 열기`,
              sub: k === S ? "여는 중" : "눌러서 편집",
              onClick: () => i(k === "AGENTS.md" ? "지침" : k),
            },
            k,
          ),
        ),
      }),
    ],
  });
}
function $4() {
  const [l, i] = React.useState("12월 가게 소식"),
    [r, c] = React.useState("사진 3장 · 글"),
    [u, d] = React.useState(6),
    [h, x] = React.useState("어제 · 파일 12개 온전함"),
    [j, p] = React.useState(!1),
    [y, g] = React.useState(""),
    [S, v] = React.useState(""),
    k = (A) => {
      i(`${A} 초안`), c(`${A} 틀`), v(`${A} 틀로 새 초안을 열었어요.`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      S && e.jsx(FormNotice, { children: S }),
      e.jsxs(FormSection, {
        title: "만드는 중",
        children: [
          e.jsx(FormItem, { title: l, sub: r }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => {
                d((A) => A + 1), v(`${l} 항목을 보관함에 등록했어요.`);
              },
              children: "만든 것 등록",
            }),
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "틀",
        children: [
          e.jsx(FormItem, {
            title: "가게 소식 카드",
            sub: "앞면·뒷면 사진과 짧은 글",
            onClick: () => k("가게 소식 카드"),
          }),
          e.jsx(FormItem, {
            title: "1분 영상",
            sub: "세로 화면 장면 4컷",
            onClick: () => k("1분 영상"),
          }),
          e.jsx(FormItem, {
            title: "신청서",
            sub: "질문 항목과 제출 확인",
            onClick: () => k("신청서"),
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => p((A) => !A),
              children: "가져오기",
            }),
          }),
        ],
      }),
      j &&
        e.jsxs(FormSection, {
          title: "틀 가져오기",
          children: [
            e.jsx(FormInput, { label: "틀 이름 또는 내용", value: y, onChange: g, multiline: !0 }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    if (!y.trim()) {
                      v("가져올 내용을 먼저 입력해 주세요.");
                      return;
                    }
                    i(y.trim()), c("가져온 틀"), g(""), p(!1), v("새 틀을 가져왔어요.");
                  },
                  children: "틀 넣기",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => p(!1), children: "취소" }),
              ],
            }),
          ],
        }),
      e.jsxs(FormSection, {
        title: "보관함과 백업",
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "보관함" }),
              e.jsx("strong", { children: `확정한 것 ${u}개` }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [e.jsx("span", { children: "백업 확인" }), e.jsx("strong", { children: h })],
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => {
                x("방금 확인 · 파일 12개 모두 온전해요"), v("파일 12개 모두 온전해요.");
              },
              children: "백업 확인",
            }),
          }),
        ],
      }),
    ],
  });
}
function _4() {
  const [l, i] = React.useState("앞면"),
    [r, c] = React.useState("짧게"),
    [u, d] = React.useState("가게 색"),
    [h, x] = React.useState(""),
    [j, p] = React.useState(["뒷면 사진 바꿈 · 오늘 11:02 · 나"]),
    [y, g] = React.useState(""),
    S = () => {
      const v = h.trim();
      if (!v) {
        g("고칠 점을 먼저 적어 주세요.");
        return;
      }
      p((k) => [`${v} · 방금 · 나`, ...k]), x(""), g(`고칠 점을 반영했어요: ${v}`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      y && e.jsx(FormNotice, { children: y }),
      e.jsxs(FormSection, {
        title: "12월 가게 소식",
        hint: `${l} · ${r} · ${u}`,
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["앞면", "뒷면"].map((v) =>
              e.jsx(
                NaraControls.Button,
                { type: "button", "aria-pressed": l === v, onClick: () => i(v), children: v },
                v,
              ),
            ),
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "미리보기" }),
              e.jsx("strong", { children: l === "앞면" ? "가게 사진과 제목" : "안내 글과 사진" }),
            ],
          }),
          e.jsx(FormSelect, {
            label: "글 길이",
            value: r,
            options: ["짧게", "보통", "길게"],
            onChange: c,
          }),
          e.jsx(FormSelect, {
            label: "색",
            value: u,
            options: ["가게 색", "담백한 흰색", "짙은 남색"],
            onChange: d,
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "고칠 점",
        children: [
          e.jsx(FormInput, { label: "고칠 점", value: h, onChange: x, multiline: !0 }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: S,
                children: "보내기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  j.length > 1
                    ? (p((v) => v.slice(1)), g("직전 변경을 되돌렸어요."))
                    : g("더 되돌릴 기록이 없어요.");
                },
                children: "되돌리기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => g("이것으로 확정해 보관함에 담았어요."),
                children: "이것으로 정하기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => g("같은 조건으로 새 시안을 다시 만들었어요."),
                children: "다시 만들기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => g("재사용할 틀로 내보냈어요."),
                children: "템플릿으로 내보내기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => g("사본을 하나 더 만들었어요."),
                children: "복제",
              }),
            ],
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "바꾼 기록",
        hint: `${j.length}건`,
        children: j.map((v, k) => e.jsx(FormItem, { title: v }, `${v}-${k}`)),
      }),
    ],
  });
}
function e3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("보는 중"),
    [u, d] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      u && e.jsx(FormNotice, { children: u }),
      e.jsxs(FormSection, {
        title: "문제 기록",
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["보는 중", "끝난 문제", "자주 나는 문제"].map((h) =>
              e.jsx(
                NaraControls.Button,
                { type: "button", "aria-pressed": r === h, onClick: () => c(h), children: h },
                h,
              ),
            ),
          }),
          r === "보는 중" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormItem, {
                  title: "테스트가 디스크 때문에 멈춤",
                  sub: "3번 반복",
                  onClick: () => i("disk"),
                }),
                e.jsx(FormItem, {
                  title: "메일이 두 번 나감",
                  sub: "어제",
                  onClick: () => i("mail"),
                }),
              ],
            }),
          r === "끝난 문제" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormItem, { title: "로그인이 풀림", sub: "12월 10일에 끝남" }),
                e.jsx(FormItem, { title: "알림 순서가 바뀜", sub: "12월 4일에 끝남" }),
              ],
            }),
          r === "자주 나는 문제" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "디스크" }),
                    e.jsx("strong", { children: "3건" }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "로그인" }),
                    e.jsx("strong", { children: "2건" }),
                  ],
                }),
              ],
            }),
        ],
      }),
      l === "disk" &&
        e.jsxs(FormSection, {
          title: "테스트가 디스크 때문에 멈춤 · 상세",
          children: [
            e.jsx(FormNotice, {
              children: "남은 공간이 2GB예요. 테스트는 10GB가 있어야 실행돼요.",
            }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => d("공간 비우기 화면으로 이동했어요."),
                  children: "공간 비우기 준비",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => i(""), children: "닫기" }),
              ],
            }),
          ],
        }),
      l === "mail" &&
        e.jsxs(FormSection, {
          title: "메일이 두 번 나감 · 상세",
          children: [
            e.jsx("p", { children: "재시도 확인 전에 같은 알림을 한 번 더 보낸 기록이 있어요." }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, { type: "button", onClick: () => i(""), children: "닫기" }),
            }),
          ],
        }),
      e.jsxs(FormSection, {
        title: "살펴볼 것",
        children: [
          e.jsx(FormItem, {
            title: "문제를 재현할 계획",
            sub: "승인 기다림",
            onClick: () => d("재현 계획 1건을 확인 중이에요."),
            children: e.jsx("span", { children: "1" }),
          }),
          e.jsx(FormItem, {
            title: "앱이 모은 오류",
            sub: "5개 · 아직 접수 전",
            onClick: () => d("모은 오류 5개를 열었어요."),
          }),
          e.jsx(FormItem, {
            title: "AI가 알린 불편",
            sub: "같은 도구 3번",
            onClick: () => d("반복 불편 기록을 열었어요."),
          }),
          e.jsx(FormItem, {
            title: "못 본 것",
            sub: "3건 · 기록하지 못한 환경 오류",
            onClick: () => d("기록되지 못한 환경 오류 3건을 표시했어요."),
          }),
        ],
      }),
    ],
  });
}
function t3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("웹"),
    [u, d] = React.useState(""),
    [h, x] = React.useState([]),
    [j, p] = React.useState(""),
    [y, g] = React.useState(""),
    S = () => {
      const v = l.trim();
      if (!v) {
        p("무슨 일이 있었는지 한 줄 이상 적어 주세요.");
        return;
      }
      x((k) => [{ title: v, where: r, detail: u.trim() }, ...k]),
        i(""),
        d(""),
        p(""),
        g(`문제를 기록했어요: ${v}`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      j && e.jsx(FormNotice, { children: j }),
      y && e.jsx(FormNotice, { children: y }),
      e.jsxs(FormSection, {
        title: "문제 알리기",
        children: [
          e.jsx(FormInput, { label: "무슨 일이 있었나요?", value: l, onChange: i, multiline: !0 }),
          e.jsx(FormSelect, {
            label: "어디서 났나요?",
            value: r,
            options: ["웹", "iPhone", "Android", "컴퓨터"],
            onChange: c,
          }),
          e.jsx(FormInput, { label: "자세한 내용", value: u, onChange: d, multiline: !0 }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: S,
              children: "적기",
            }),
          }),
        ],
      }),
      h.length > 0 &&
        e.jsx(FormSection, {
          title: "방금 적은 문제",
          children: h.map((v, k) =>
            e.jsx(FormItem, { title: v.title, sub: `${v.where} · 보는 중` }, `${v.title}-${k}`),
          ),
        }),
    ],
  });
}
function s3() {
  const [l, i] = React.useState("2GB"),
    [r, c] = React.useState(!1),
    [u, d] = React.useState("PM"),
    [h, x] = React.useState(!1),
    [j, p] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      j && e.jsx(FormNotice, { children: j }),
      e.jsxs(FormSection, {
        title: "테스트가 디스크 때문에 멈춤",
        children: [
          e.jsx(FormNotice, {
            children:
              l === "2GB"
                ? "남은 공간이 2GB예요. 테스트는 10GB가 있어야 실행돼요."
                : `남은 공간이 ${l}예요. 테스트를 다시 실행할 수 있어요.`,
          }),
          l === "2GB" &&
            !r &&
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => c(!0),
                children: "공간 비우기",
              }),
            }),
          r &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, { children: "오래된 임시 파일 12GB를 비울까요?" }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        i("14GB"), c(!1), p("남은 공간이 14GB예요.");
                      },
                      children: "비우기",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!1), children: "취소" }),
                  ],
                }),
              ],
            }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "기본 상태",
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "상태" }),
              e.jsx("strong", { children: "보는 중" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [e.jsx("span", { children: "맡은 사람" }), e.jsx("strong", { children: u })],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "처음 발생한 때" }),
              e.jsx("strong", { children: "어제 21:10" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [e.jsx("span", { children: "반복" }), e.jsx("strong", { children: "3번" })],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "연결된 이슈" }),
              e.jsx("strong", { children: "없음" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "비밀 값" }),
              e.jsx("strong", { children: "가렸어요" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "재현 결과" }),
              e.jsx("strong", { children: "지난 커밋에서 재현됨" }),
            ],
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => x((y) => !y),
              children: "더 하기",
            }),
          }),
        ],
      }),
      h &&
        e.jsxs(FormSection, {
          title: "추가 작업",
          children: [
            e.jsx(FormSelect, {
              label: "맡은 사람",
              value: u,
              options: ["PM", "개발팀", "품질 확인"],
              onChange: d,
            }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => p(`담당을 ${u}으로 바꿨어요.`),
                  children: "담당 저장",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => p("비슷한 문제와 합칠 후보를 열었어요."),
                  children: "합치기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => p("가린 내용을 뺀 이슈 초안을 준비했어요."),
                  children: "이슈 초안 만들기",
                }),
              ],
            }),
          ],
        }),
    ],
  });
}
function n3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("대기"),
    [u, d] = React.useState(""),
    [h, x] = React.useState(""),
    j = () => {
      const p = l.trim();
      if (!p) {
        x("돌려보낼 때는 고칠 점을 꼭 적어 주세요.");
        return;
      }
      x(""), c("돌려보냄"), d(`고칠 점을 적고 돌려보냈어요: ${p}`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      u && e.jsx(FormNotice, { children: u }),
      e.jsxs(FormSection, {
        title: "어두운 화면 글자의 계획",
        hint: `상태: ${r}`,
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "바꿀 것" }),
              e.jsx("strong", { children: "설정 화면의 회색 글자 2곳을 더 진하게 해요." }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "확인할 것" }),
              e.jsx("strong", { children: "어두운 화면과 밝은 화면 사진을 비교해요." }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "고칠 파일" }),
              e.jsx("strong", { children: "2개" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "예상 비용" }),
              e.jsx("strong", { children: "약 300원" }),
            ],
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "판단",
        children: [
          e.jsx(FormInput, { label: "고칠 점", value: l, onChange: i, multiline: !0 }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  x(""), c("승인됨"), d("계획을 승인했어요. 만들기를 시작할 수 있어요.");
                },
                children: "승인",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: j, children: "돌려보내기" }),
            ],
          }),
        ],
      }),
    ],
  });
}
function l3() {
  const [l, i] = React.useState([
      {
        id: "99",
        title: "#99 결제 바꾸기",
        reason: "보호된 폴더를 건드려요",
        protected: !0,
        status: "건너뜀",
      },
      {
        id: "87",
        title: "#87 새 로고",
        reason: "사람이 정할 일이에요",
        protected: !1,
        status: "건너뜀",
      },
    ]),
    [r, c] = React.useState(""),
    [u, d] = React.useState(""),
    h = (x) => {
      i((j) => j.map((p) => (p.id === x ? { ...p, status: "대기열에 넣음" } : p))),
        c(""),
        d("할 일 대기열에 넣었어요.");
    };
  return e.jsxs(e.Fragment, {
    children: [
      u && e.jsx(FormNotice, { children: u }),
      e.jsx(FormSection, {
        title: `건너뛴 이슈 ${l.filter((x) => x.status === "건너뜀").length}`,
        children: l.map((x) =>
          e.jsxs(
            "div",
            {
              children: [
                e.jsx(FormItem, { title: x.title, sub: `${x.reason} · ${x.status}` }),
                x.status === "건너뜀" &&
                  e.jsx(FormActions, {
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => (x.protected ? c(x.id) : h(x.id)),
                      children: `${x.title} 그래도 받기`,
                    }),
                  }),
                r === x.id &&
                  e.jsxs(e.Fragment, {
                    children: [
                      e.jsx(FormNotice, {
                        children:
                          "보호된 폴더를 건드리는 일이에요. 계획 승인을 먼저 거친 뒤에만 받을 수 있어요.",
                      }),
                      e.jsxs(FormActions, {
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => h(x.id),
                            children: "계획 승인 조건으로 받기",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => c(""),
                            children: "취소",
                          }),
                        ],
                      }),
                    ],
                  }),
              ],
            },
            x.id,
          ),
        ),
      }),
    ],
  });
}
function i3() {
  const [l, i] = React.useState("변경 전"),
    [r, c] = React.useState([
      { title: "글자 간격 고침", pr: "PR #478", status: "확인 전" },
      { title: "목록 빈 화면 문구", pr: "PR #472", status: "확인 전" },
      { title: "알림 날짜 표기", pr: "PR #469", status: "확인 전" },
    ]),
    [u, d] = React.useState(0),
    [h, x] = React.useState(""),
    [j, p] = React.useState(!1),
    y = r[u],
    g = (S, v) => {
      c((k) => k.map((A, z) => (z === u ? { ...A, status: S } : A))), p(!1), x(v);
    };
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "표본 다시 보기",
        hint: `${r.filter((S) => S.status === "확인 전").length}개 남음`,
        children: [
          e.jsx("p", {
            children:
              "자동으로 머지한 일 가운데 몇 개를 다시 봐요. 문제가 있으면 다음부터 더 조심해요.",
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "지금 보는 일" }),
              e.jsx("strong", { children: `${y.title} (${y.pr})` }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "상태" }),
              e.jsx("strong", { children: y.status }),
            ],
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": l === "변경 전",
                onClick: () => i("변경 전"),
                children: "변경 전 보기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": l === "변경 후",
                onClick: () => i("변경 후"),
                children: "변경 후 보기",
              }),
            ],
          }),
          e.jsx(FormNotice, {
            children:
              l === "변경 전"
                ? "변경 전: 보조 글자 대비 3.1:1"
                : "변경 후: 보조 글자 대비 4.8:1로 통과",
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => g("괜찮음", "괜찮다고 남겼어요."),
                children: "괜찮아요",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => p(!0), children: "문제 있어요" }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => g("넘김", "이번 표본은 넘겼어요."),
                children: "넘기기",
              }),
            ],
          }),
          j &&
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => g("이슈 만듦", "이슈 초안을 만들었어요."),
                  children: "이슈로 만들기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => g("적어 둠", "다음 작업 참고로 적어 뒀어요."),
                  children: "적어만 두기",
                }),
              ],
            }),
        ],
      }),
      e.jsx(FormSection, {
        title: "표본 목록",
        children: r.map((S, v) =>
          e.jsx(
            FormItem,
            {
              title: S.title,
              sub: `${S.pr} · ${S.status}`,
              onClick: () => {
                d(v), p(!1);
              },
            },
            S.pr,
          ),
        ),
      }),
    ],
  });
}
function a3() {
  const [l, i] = React.useState("지난 4주"),
    c = {
      "지난 1주": {
        merged: "9개",
        assigned: "10개",
        reverted: "0개 (0%)",
        cost: "390원",
        rows: [
          ["찾기", "1분", "0"],
          ["만들기", "7분", "1"],
          ["검토", "3분", "0"],
        ],
      },
      "지난 4주": {
        merged: "31개",
        assigned: "36개",
        reverted: "1개 (3%)",
        cost: "420원",
        rows: [
          ["찾기", "1분", "0"],
          ["만들기", "8분", "3"],
          ["검토", "4분", "2"],
        ],
      },
      "지난 3달": {
        merged: "94개",
        assigned: "108개",
        reverted: "4개 (4%)",
        cost: "410원",
        rows: [
          ["찾기", "1분", "1"],
          ["만들기", "9분", "8"],
          ["검토", "4분", "5"],
        ],
      },
    }[l];
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "성적표",
        children: [
          e.jsx(FormSelect, {
            label: "기간",
            value: l,
            options: ["지난 1주", "지난 4주", "지난 3달"],
            onChange: i,
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "머지한 일" }),
              e.jsx("strong", { children: `${c.merged} (맡긴 일 ${c.assigned})` }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "되돌린 일" }),
              e.jsx("strong", { children: c.reverted }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "작업 1건당 비용" }),
              e.jsx("strong", { children: `${c.cost} 중앙값` }),
            ],
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "단계별 실패",
        children: e.jsxs("table", {
          children: [
            e.jsx("thead", {
              children: e.jsxs("tr", {
                children: [
                  e.jsx("th", { children: "단계" }),
                  e.jsx("th", { children: "걸린 시간" }),
                  e.jsx("th", { children: "실패" }),
                ],
              }),
            }),
            e.jsx("tbody", {
              children: c.rows.map(([u, d, h]) =>
                e.jsxs(
                  "tr",
                  {
                    children: [
                      e.jsx("td", { children: u }),
                      e.jsx("td", { children: d }),
                      e.jsx("td", { children: h }),
                    ],
                  },
                  u,
                ),
              ),
            }),
          ],
        }),
      }),
    ],
  });
}
function r3() {
  const [l, i] = React.useState(`payment
.env`),
    [r, c] = React.useState(["payment", ".env"]),
    [u, d] = React.useState(""),
    [h, x] = React.useState(""),
    j = () => {
      const p = l
        .split(`
`)
        .map((y) => y.trim())
        .filter(Boolean);
      if (p.length === 0) {
        x("보호할 폴더나 파일을 하나 이상 적어 주세요.");
        return;
      }
      if (p.some((y) => y.includes(".."))) {
        x("상위 폴더 경로(..)는 넣을 수 없어요.");
        return;
      }
      x(""), c(p), d(`보호 폴더 ${p.length}개를 저장했어요.`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      u && e.jsx(FormNotice, { children: u }),
      e.jsxs(FormSection, {
        title: "건드리지 않을 폴더",
        children: [
          e.jsx(FormInput, { label: "한 줄에 하나", value: l, onChange: i, multiline: !0 }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: j,
                children: "저장",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  i(`payment
.env`),
                    x(""),
                    d("기본 목록으로 되돌렸어요.");
                },
                children: "기본값으로 돌리기",
              }),
            ],
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "현재 보호 중",
        hint: `${r.length}개`,
        children: r.map((p) => e.jsx(FormItem, { title: p, sub: "자동 수정 막힘" }, p)),
      }),
    ],
  });
}
function c3() {
  const [l, i] = React.useState("1.8"),
    [r, c] = React.useState(!1),
    [u, d] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      u && e.jsx(FormNotice, { children: u }),
      e.jsxs(FormSection, {
        title: "작업 도구",
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "설치된 버전" }),
              e.jsx("strong", { children: `설치된 버전 ${l}` }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "새 버전" }),
              e.jsx("strong", { children: "1.9" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "바뀌는 것" }),
              e.jsx("strong", { children: "보고서로 끝나는 워크플로 · 파일 4개" }),
            ],
          }),
          l === "1.8"
            ? e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => c(!0),
                  children: "새 버전 넣기",
                }),
              })
            : e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => {
                    i("1.8"), d("이전 1.8 버전으로 되돌렸어요.");
                  },
                  children: "1.8로 되돌리기",
                }),
              }),
          r &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, {
                  children: "1.9 버전으로 바꿀까요? 기존 파일은 먼저 백업해요.",
                }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        i("1.9"), c(!1), d("작업 도구를 1.9 버전으로 올렸어요.");
                      },
                      children: "바꾸기",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!1), children: "취소" }),
                  ],
                }),
              ],
            }),
        ],
      }),
    ],
  });
}
function o3() {
  const [l, i] = React.useState([
      {
        id: "sc1",
        title: "저장 실패를 막는 다른 방법",
        state: "답을 마침 · 2분 전",
        answer: "임시 파일에 먼저 쓴 뒤 이름을 바꾸면 안전해요.",
      },
      {
        id: "sc2",
        title: "날짜 표시 방식 물어보기",
        state: "답을 마침 · 1시간 전",
        answer: "한국 시간 기준으로 형식을 맞추는 편이 덜 헷갈려요.",
      },
    ]),
    [r, c] = React.useState("sc1"),
    [u, d] = React.useState(!1),
    [h, x] = React.useState(""),
    [j, p] = React.useState(""),
    y = l.find((S) => S.id === r) || l[0],
    g = () => {
      const S = h.trim();
      if (!S) {
        p("질문 내용을 먼저 적어 주세요.");
        return;
      }
      const v = `sc-${l.length + 1}`;
      i((k) => [
        { id: v, title: S, state: "방금 질문함", answer: "하던 일은 그대로 두고 답을 준비했어요." },
        ...k,
      ]),
        c(v),
        x(""),
        d(!1),
        p("새 사이드 챗을 만들었어요.");
    };
  return e.jsxs(e.Fragment, {
    children: [
      j && e.jsx(FormNotice, { children: j }),
      e.jsxs(FormSection, {
        title: "사이드 챗",
        hint: "하던 일은 그대로 두고 물어봐요",
        children: [
          l.map((S) =>
            e.jsxs(
              "div",
              {
                children: [
                  e.jsx(FormItem, { title: S.title, sub: S.state, onClick: () => c(S.id) }),
                  e.jsx(FormActions, {
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => {
                        i((v) => v.filter((k) => k.id !== S.id)), p("사이드 챗을 지웠어요.");
                      },
                      children: `${S.title} 삭제`,
                    }),
                  }),
                ],
              },
              S.id,
            ),
          ),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => d(!0),
              children: "새로 물어보기",
            }),
          }),
        ],
      }),
      y && e.jsx(FormSection, { title: y.title, children: e.jsx("p", { children: y.answer }) }),
      u &&
        e.jsxs(FormSection, {
          title: "새 질문",
          children: [
            e.jsx(FormInput, { label: "질문 내용", value: h, onChange: x, multiline: !0 }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: g,
                  children: "질문 올리기",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => d(!1), children: "취소" }),
              ],
            }),
          ],
        }),
    ],
  });
}
function d3() {
  const [l, i] = React.useState([
      { id: "a1", title: "11월 가게 소식", state: "확인함 · 내가 승인", approved: !0 },
      { id: "a2", title: "가을 신청서", state: "아직 확인 전", approved: !1 },
    ]),
    [r, c] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      r && e.jsx(FormNotice, { children: r }),
      e.jsx(FormSection, {
        title: "보관함",
        hint: `${l.length}개`,
        children: l.map((u) =>
          e.jsxs(
            "div",
            {
              children: [
                e.jsx(FormItem, {
                  title: u.title,
                  sub: `${u.title} · ${u.approved ? "확인함" : "대기"}`,
                }),
                e.jsx(FormActions, {
                  children: u.approved
                    ? e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => c(`${u.title} 파일을 내려받을 준비를 했어요.`),
                        children: `${u.title} 내려받기`,
                      })
                    : e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          i((d) =>
                            d.map((h) =>
                              h.id === u.id
                                ? { ...h, approved: !0, state: "확인함 · 내가 승인" }
                                : h,
                            ),
                          ),
                            c(`${u.title} 항목을 승인했어요.`);
                        },
                        children: `${u.title} 승인하기`,
                      }),
                }),
              ],
            },
            u.id,
          ),
        ),
      }),
    ],
  });
}
function u3() {
  const [l, i] = React.useState([
      { id: "e1", title: "저장 화면이 멈춤", sub: "2번 · iPhone" },
      { id: "e2", title: "목록이 비어 보임", sub: "3번 · 웹" },
      { id: "e3", title: "날짜 필터가 풀림", sub: "1번 · Android" },
      { id: "e4", title: "사진 첨부가 느림", sub: "2번 · 웹" },
      { id: "e5", title: "알림 소리가 두 번 남", sub: "1번 · iPhone" },
    ]),
    [r, c] = React.useState(0),
    [u, d] = React.useState(""),
    h = (x) => {
      const j = l.filter((p) => p.id !== x.id);
      i(j), c((p) => p + 1), d(`접수 완료 · 남은 오류 ${j.length}개`);
    };
  return e.jsxs(e.Fragment, {
    children: [
      u && e.jsx(FormNotice, { children: u }),
      e.jsx(FormSection, {
        title: `앱이 모은 오류 ${l.length}`,
        hint: `접수함 ${r}개`,
        children:
          l.length === 0
            ? e.jsx(FormNotice, { children: "남은 오류가 없어요." })
            : l.map((x) =>
                e.jsxs(
                  "div",
                  {
                    children: [
                      e.jsx(FormItem, { title: x.title, sub: x.sub }),
                      e.jsxs(FormActions, {
                        children: [
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => h(x),
                            children: `${x.title} 접수`,
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => {
                              const j = l.filter((p) => p.id !== x.id);
                              i(j), d(`${x.title} 항목을 건너뛰었어요.`);
                            },
                            children: `${x.title} 무시`,
                          }),
                        ],
                      }),
                    ],
                  },
                  x.id,
                ),
              ),
      }),
    ],
  });
}
function h3() {
  const [l, i] = React.useState([
      { id: "r1", title: "로그인이 풀림", closed: "12월 10일에 끝남", reopened: !1 },
      { id: "r2", title: "푸시 알림 누락", closed: "12월 2일에 끝남", reopened: !1 },
    ]),
    [r, c] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      r && e.jsx(FormNotice, { children: r }),
      e.jsx(FormSection, {
        title: "끝난 문제",
        children: l.map((u) =>
          e.jsxs(
            "div",
            {
              children: [
                e.jsx(FormItem, {
                  title: u.title,
                  sub: u.reopened ? "다시 열림 · 보는 중" : `${u.closed} · 또 났나요?`,
                }),
                !u.reopened &&
                  e.jsx(FormActions, {
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        i((d) => d.map((h) => (h.id === u.id ? { ...h, reopened: !0 } : h))),
                          c(`${u.title} 문제를 다시 열었어요.`);
                      },
                      children: `${u.title} 다시 열기`,
                    }),
                  }),
              ],
            },
            u.id,
          ),
        ),
      }),
    ],
  });
}
function x3() {
  const [l, i] = React.useState("남은 공간 부족으로 테스트가 멈춤"),
    [r, c] = React.useState("남은 공간이 2GB일 때 테스트 실행이 중단됩니다."),
    [u, d] = React.useState(!1),
    [h, x] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "이슈 초안",
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "밖에 보여도 되는 것" }),
              e.jsx("strong", { children: "증상, 커밋" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "안 보이게 둔 것" }),
              e.jsx("strong", { children: "폴더 이름, 로그 2줄" }),
            ],
          }),
          e.jsx(FormInput, { label: "제목", value: l, onChange: i }),
          e.jsx(FormInput, { label: "본문", value: r, onChange: c, multiline: !0 }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  d(!0), x("초안을 승인했어요. 아직 밖으로 보내지는 않았어요.");
                },
                children: u ? "초안 승인됨" : "초안 승인",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => x("가린 내용을 뺀 초안을 복사했어요."),
                children: "복사",
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function j3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1),
    [u, d] = React.useState(!1),
    [h, x] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "재현 결과",
        hint: u ? "해결됨" : "확인 중",
        children: [
          e.jsxs("table", {
            children: [
              e.jsx("thead", {
                children: e.jsxs("tr", {
                  children: [e.jsx("th", { children: "커밋" }), e.jsx("th", { children: "결과" })],
                }),
              }),
              e.jsxs("tbody", {
                children: [
                  e.jsxs("tr", {
                    children: [
                      e.jsx("td", { children: "고치기 전" }),
                      e.jsx("td", { children: "재현됨" }),
                    ],
                  }),
                  e.jsxs("tr", {
                    children: [
                      e.jsx("td", { children: "지금" }),
                      e.jsx("td", { children: "재현 안 됨" }),
                    ],
                  }),
                ],
              }),
            ],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                disabled: l,
                onClick: () => c(!0),
                children: "테스트 공간 정리",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  d(!0), x("이 문제를 해결됨으로 표시했어요.");
                },
                children: "해결됨으로 표시하기",
              }),
            ],
          }),
          r &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, { children: "재현에 쓴 임시 테스트 공간을 정리할까요?" }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        i(!0), c(!1), x("테스트 공간을 비웠어요.");
                      },
                      children: "정리하기",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!1), children: "취소" }),
                  ],
                }),
              ],
            }),
        ],
      }),
    ],
  });
}
function p3() {
  const [l, i] = React.useState("전체"),
    [r, c] = React.useState(""),
    [u, d] = React.useState([
      { kind: "담당 변경", title: "담당을 PM으로", meta: "오늘 09:10 · 나" },
      { kind: "진단", title: "진단을 붙임", meta: "어제 21:14 · 자동 점검" },
      { kind: "발생", title: "처음 발생", meta: "어제 21:10 · 앱" },
    ]),
    [h, x] = React.useState(""),
    j = u.filter((y) => l === "전체" || y.kind === l),
    p = () => {
      const y = r.trim();
      if (!y) {
        x("남길 메모를 먼저 적어 주세요.");
        return;
      }
      d((g) => [{ kind: "진단", title: y, meta: "방금 · 나" }, ...g]),
        c(""),
        x("지난 기록에 메모를 남겼어요.");
    };
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "지난 기록",
        children: [
          e.jsx(FormSelect, {
            label: "보기",
            value: l,
            options: ["전체", "담당 변경", "진단", "발생"],
            onChange: i,
          }),
          j.map((y, g) => e.jsx(FormItem, { title: y.title, sub: y.meta }, `${y.title}-${g}`)),
        ],
      }),
      e.jsxs(FormSection, {
        title: "기록 더하기",
        children: [
          e.jsx(FormInput, { label: "메모 남기기", value: r, onChange: c }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: p,
              children: "추가",
            }),
          }),
        ],
      }),
    ],
  });
}
function m3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("");
  return e.jsxs(FormSection, {
    title: "어떻게 할까요?",
    children: [
      e.jsx("p", { children: "문제가 있었다고 적고, 다음부터 더 조심해요." }),
      e.jsx(FormInput, { label: "적어 둘 내용", value: l, onChange: i, multiline: !0 }),
      e.jsxs(FormActions, {
        children: [
          e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () =>
              c(l.trim() ? `이슈 초안을 만들었어요: ${l.trim()}` : "이슈 초안을 만들었어요."),
            children: "이슈로 만들기",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            onClick: () =>
              c(l.trim() ? `메모만 남겼어요: ${l.trim()}` : "다음부터 주의하도록 적어만 뒀어요."),
            children: "적어만 두기",
          }),
        ],
      }),
      r && e.jsx(FormNotice, { children: r }),
    ],
  });
}
function b3() {
  const [l, i] = React.useState("5,000원"),
    [r, c] = React.useState(!1),
    [u, d] = React.useState("5,000원"),
    [h, x] = React.useState(""),
    j = u === "10,000원" ? "5,000원" : u === "20,000원" ? "15,000원" : "0원";
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "자동 개발 · 오늘 한도",
        children: [
          e.jsx(FormNotice, {
            children:
              j === "0원"
                ? `오늘 ${u}을 다 써서 새 일을 시작하지 않아요. 하던 일은 끝까지 해요.`
                : `오늘 남은 한도 ${j}이에요. 새 일을 다시 시작할 수 있어요.`,
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "하루 비용 한도" }),
              e.jsx("strong", { children: u }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "오늘 쓴 돈" }),
              e.jsx("strong", { children: "5,000원" }),
            ],
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => c(!0),
              children: "한도 바꾸기",
            }),
          }),
        ],
      }),
      r &&
        e.jsxs(FormSection, {
          title: "한도 설정",
          children: [
            e.jsx(FormSelect, {
              label: "하루 비용 한도",
              value: l,
              options: ["5,000원", "10,000원", "20,000원"],
              onChange: i,
            }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    d(l), c(!1), x(`하루 비용 한도를 ${l}으로 바꿨어요.`);
                  },
                  children: "저장",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!1), children: "취소" }),
              ],
            }),
          ],
        }),
    ],
  });
}
function g3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1),
    [u, d] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      u && e.jsx(FormNotice, { children: u }),
      e.jsxs(FormSection, {
        title: "자동 개발 상태",
        children: [
          e.jsx(FormNotice, {
            children: r
              ? "이 프로젝트의 다음 자동 실행을 다시 켰어요."
              : "3번 연속 실패해서 이 프로젝트의 다음 자동 실행을 쉬고 있어요. 같은 테스트가 계속 실패해요.",
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => i((h) => !h),
                children: "이유 보기",
              }),
              !r &&
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    c(!0), d("이 프로젝트의 다음 자동 실행을 다시 켰어요.");
                  },
                  children: "다시 켜기",
                }),
            ],
          }),
        ],
      }),
      l &&
        e.jsxs(FormSection, {
          title: "연속 실패 이유",
          children: [
            e.jsx(FormNotice, { children: "저장 테스트가 3번 연속 실패했어요." }),
            e.jsx(FormItem, { title: "1번째 실패", sub: "14:02 · 저장 테스트 시간 초과" }),
            e.jsx(FormItem, { title: "2번째 실패", sub: "14:15 · 저장 테스트 시간 초과" }),
            e.jsx(FormItem, { title: "3번째 실패", sub: "14:28 · 저장 테스트 시간 초과" }),
          ],
        }),
    ],
  });
}
function f3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      r && e.jsx(FormNotice, { children: r }),
      e.jsxs(FormSection, {
        title: "어두운 화면 글자",
        children: [
          e.jsx(FormNotice, {
            children: l
              ? "변경을 둘로 나눴어요. 두 묶음 모두 400줄 한도 안이에요."
              : "PR을 올리지 않았어요. 바꾼 줄이 612줄이에요. 한도는 400줄이에요.",
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "변경 줄 수" }),
              e.jsx("strong", { children: l ? "310줄 + 302줄" : "612줄 / 400줄" }),
            ],
          }),
          !l &&
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  i(!0), c("PR을 둘로 나눠 올릴 준비를 마쳤어요.");
                },
                children: "둘로 나누기",
              }),
            }),
        ],
      }),
      l &&
        e.jsxs(FormSection, {
          title: "나눈 PR 묶음",
          children: [
            e.jsx(FormItem, { title: "글자 색 토큰 정리", sub: "310줄 · 한도 통과" }),
            e.jsx(FormItem, { title: "화면 적용과 테스트", sub: "302줄 · 한도 통과" }),
          ],
        }),
    ],
  });
}
function y3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("자동 선택"),
    [u, d] = React.useState("우리집 모델"),
    [h, x] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "어두운 화면 글자",
        children: [
          e.jsx(FormNotice, {
            children:
              u === "우리집 모델"
                ? "우리집 모델로는 시작할 수 없어요. 파일 고치기를 막을 방법이 없어요."
                : `${u}으로 바꿨어요. 파일 보호를 켜고 시작할 수 있어요.`,
          }),
          e.jsxs("div", {
            className: "pair",
            children: [e.jsx("span", { children: "현재 AI" }), e.jsx("strong", { children: u })],
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => i(!0),
              children: "AI 바꾸기",
            }),
          }),
        ],
      }),
      l &&
        e.jsxs(FormSection, {
          title: "AI 고르기",
          children: [
            e.jsx(FormSelect, {
              label: "실행할 AI",
              value: r,
              options: ["자동 선택", "Claude", "Codex", "Antigravity"],
              onChange: c,
            }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    d(r), i(!1), x(`${r}으로 바꿨어요.`);
                  },
                  children: "바꾸기",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => i(!1), children: "취소" }),
              ],
            }),
          ],
        }),
    ],
  });
}
function v3() {
  const [l, i] = React.useState(1),
    [r, c] = React.useState(!1),
    [u, d] = React.useState(!1),
    [h, x] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "테스트가 디스크 때문에 멈춤",
        children: [
          e.jsx(FormNotice, {
            children: r
              ? "재현 테스트를 멈췄어요. 원할 때 다시 시작할 수 있어요."
              : l === 1
                ? "지난 커밋에서 재현하는 중 · 1/2 · 40초"
                : "2/2 · 지난 커밋에서 재현됨",
          }),
          e.jsx(FormItem, { title: "이전 커밋 준비", sub: "끝남" }),
          e.jsx(FormItem, {
            title: "저장 테스트 실행",
            sub: r ? "취소됨" : l === 1 ? "실행 중 · 40초" : "끝남 · 재현됨",
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  c(!1), i(2), x("재현 결과를 확인했어요.");
                },
                children: "진행 새로 보기",
              }),
              !r &&
                l === 1 &&
                e.jsx(NaraControls.Button, { type: "button", onClick: () => d(!0), children: "재현 취소" }),
            ],
          }),
          u &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, { children: "이 재현 테스트만 멈출까요?" }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        c(!0), d(!1), x("재현 테스트를 취소했어요.");
                      },
                      children: "취소 확인",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      onClick: () => d(!1),
                      children: "계속 실행",
                    }),
                  ],
                }),
              ],
            }),
        ],
      }),
    ],
  });
}
function I3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      r && e.jsx(FormNotice, { children: r }),
      e.jsxs(FormSection, {
        title: "끝난 문제가 다시 났어요",
        children: [
          e.jsx(FormNotice, { children: "12월 10일에 고친 로그인 문제와 같아 보여요." }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "비슷한 점" }),
              e.jsx("strong", { children: "오류 화면과 발생 단계가 같아요" }),
            ],
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "판단 결과" }),
              e.jsx("strong", { children: l || "선택 기다림" }),
            ],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  i("기존 문제 다시 염"), c("12월 10일 로그인 문제를 다시 열고 연결했어요.");
                },
                children: "다시 열기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  i("다른 문제로 분리"), c("새 문제로 따로 기록했어요.");
                },
                children: "다른 문제예요",
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function C3() {
  const [l, i] = React.useState("unknown"),
    [r, c] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      r && e.jsx(FormNotice, { children: r }),
      e.jsxs(FormSection, {
        title: "자동 개발 · CI 상태",
        children: [
          e.jsx(FormNotice, {
            children:
              l === "unknown"
                ? "CI 결과를 확인하지 못했어요. 통과로 보지 않아요. 다음 일은 기다려요."
                : "CI 통과를 확인했어요. 다음 일을 이어서 진행해요.",
          }),
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("span", { children: "확인 상태" }),
              e.jsx("strong", { children: l === "unknown" ? "확인 못 함" : "통과 확인됨" }),
            ],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  i("passed"), c("CI 통과를 확인했어요.");
                },
                children: "다시 확인",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => c("통과로 보지 않고 계속 기다려요."),
                children: "기다리기",
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function S3({ index: l }) {
  const i = Number(l);
  return i === 20
    ? e.jsx(NaraFlows.Example, { flow: ProjectImprovement, initial: "reviewList" })
    : i === 21
      ? e.jsx(ProjectReview.Instruction, {})
      : i === 23
        ? e.jsx(U4, {})
        : i === 24
          ? e.jsx(Q4, {})
          : i === 25
            ? e.jsx(V4, {})
            : i === 26
              ? e.jsx(K4, {})
              : i === 27
                ? e.jsx(J4, {})
                : i === 28
                  ? e.jsx(q4, {})
                  : i === 29
                    ? e.jsx(X4, {})
                    : i === 79
                      ? e.jsx($4, {})
                      : i === 80
                        ? e.jsx(_4, {})
                        : i === 81
                          ? e.jsx(e3, {})
                          : i === 82
                            ? e.jsx(t3, {})
                            : i === 83
                              ? e.jsx(s3, {})
                              : i === 182
                                ? e.jsx(n3, {})
                                : i === 183
                                  ? e.jsx(l3, {})
                                  : i === 184
                                    ? e.jsx(i3, {})
                                    : i === 185
                                      ? e.jsx(a3, {})
                                      : i === 186
                                        ? e.jsx(r3, {})
                                        : i === 188
                                          ? e.jsx(c3, {})
                                          : i === 191
                                            ? e.jsx(o3, {})
                                            : i === 231
                                              ? e.jsx(d3, {})
                                              : i === 232
                                                ? e.jsx(u3, {})
                                                : i === 233
                                                  ? e.jsx(h3, {})
                                                  : i === 235
                                                    ? e.jsx(x3, {})
                                                    : i === 236
                                                      ? e.jsx(j3, {})
                                                      : i === 237
                                                        ? e.jsx(p3, {})
                                                        : i === 288
                                                          ? e.jsx(m3, {})
                                                          : i === 430
                                                            ? e.jsx(b3, {})
                                                            : i === 431
                                                              ? e.jsx(g3, {})
                                                              : i === 433
                                                                ? e.jsx(f3, {})
                                                                : i === 434
                                                                  ? e.jsx(y3, {})
                                                                  : i === 435
                                                                    ? e.jsx(v3, {})
                                                                    : i === 436
                                                                      ? e.jsx(I3, {})
                                                                      : i === 479
                                                                        ? e.jsx(C3, {})
                                                                        : e.jsx(FormNotice, {
                                                                            children:
                                                                              "해당 화면 항목을 찾을 수 없어요.",
                                                                          });
}
const k3 = [
  {
    name: "WorkoutStore.kt",
    stat: "+31 −12",
    scope: ["대화 전체", "커밋 전", "답마다"],
    lines: [
      "84   val file = store.path(id)",
      '85-  val out = file.open("rw")',
      "85+  val out = store.openForWrite(id)",
      "86+    ?: return SaveResult.Retry",
      "87   out.write(record)",
    ],
  },
  {
    name: "WorkoutStoreTest.kt",
    stat: "+11 −5",
    scope: ["대화 전체", "커밋 전"],
    lines: ["40+  repeat(30) { save(sample) }", "41+  assertEquals(30, store.count())"],
  },
];
function rp({ initialRuleWarn: l = !1, initialPushRejected: i = !1 }) {
  const [r, c] = React.useState("대화 전체"),
    [u, d] = React.useState("WorkoutStore.kt"),
    [h, x] = React.useState(""),
    [j, p] = React.useState(""),
    [y, g] = React.useState(!1),
    [S, v] = React.useState(!1),
    [k, A] = React.useState(i ? "rejected" : "idle"),
    [z, w] = React.useState(!1),
    [N, T] = React.useState(2),
    [D, Z] = React.useState(1),
    H = k3.filter((q) => q.scope.includes(r)),
    U = H.find((q) => q.name === u) || H[0],
    W = () => {
      if (!h.trim()) {
        p("커밋 메시지를 먼저 적어 주세요.");
        return;
      }
      T((q) => q + 1), Z(0), p("로컬 커밋을 만들었어요: " + h.trim()), x("");
    };
  return e.jsxs("div", {
    className: "unit",
    children: [
      l &&
        !y &&
        e.jsxs(FormSection, {
          title: "규칙 확인",
          children: [
            e.jsx(FormNotice, {
              children: "쓰지 않기로 한 주석이 1줄 있어요. WorkoutStore.kt 44줄이에요.",
            }),
            S && e.jsx("pre", { children: "44+ 주석 줄 예시: 임시 우회 메모" }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  onClick: () => v((q) => !q),
                  children: S ? "줄 접기" : "문제 줄 보기",
                }),
                e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => {
                    g(!0), p("주석 정리 요청을 보냈어요. 위반 줄이 사라졌어요.");
                  },
                  children: "고쳐 달라고 하기",
                }),
              ],
            }),
          ],
        }),
      k === "rejected" &&
        e.jsxs(FormSection, {
          title: "푸시 거절",
          children: [
            e.jsx(FormNotice, {
              children:
                "원격 저장소가 푸시를 받지 않았어요. 다른 사람이 먼저 올린 커밋이 1개 있어요.",
            }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => {
                    A("merged"), p("원격 커밋을 받아서 합쳤어요. 다시 올릴 준비가 됐어요.");
                  },
                  children: "받아서 합치기",
                }),
                e.jsx(NaraControls.Button, {
                  onClick: () => {
                    A("force"),
                      p("안전하게 덮어 올리기를 준비했어요. 이전 커밋 기록과 대조했어요.");
                  },
                  children: "안전하게 덮어 올리기",
                }),
                e.jsx(NaraControls.Button, {
                  onClick: () => {
                    A("later"), p("푸시를 미뤘어요. 로컬 커밋은 그대로 남아 있어요.");
                  },
                  children: "아직",
                }),
              ],
            }),
          ],
        }),
      e.jsxs(FormSection, {
        title: "변경 요약",
        children: [
          e.jsx(FormItem, { title: "브랜치", sub: "fix/save · " + N + "개 앞섬" }),
          e.jsx(FormItem, { title: "커밋 안 한 파일", sub: z ? "0개 · 되돌림" : D + "개" }),
          e.jsx(FormSelect, {
            label: "보기 범위",
            value: r,
            options: ["대화 전체", "커밋 전", "답마다"],
            onChange: c,
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "변경 파일",
        children: [
          H.map((q) =>
            e.jsx(FormItem, { title: q.name, sub: q.stat, onClick: () => d(q.name) }, q.name),
          ),
          U &&
            e.jsx("pre", {
              children: U.lines.join(`
`),
            }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "커밋과 올리기",
        hint: "예시 동작만 바뀝니다.",
        children: [
          e.jsx(FormInput, { label: "커밋 메시지", value: h, onChange: x }),
          j && e.jsx(FormNotice, { children: j }),
          y && e.jsx(FormNotice, { children: "규칙 위반이 해결됐어요." }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { className: "primary", onClick: W, children: "커밋" }),
              e.jsx(NaraControls.Button, {
                onClick: () => {
                  if (k === "rejected") {
                    p("먼저 위에서 받아서 합치거나 덮어 올리기를 골라 주세요.");
                    return;
                  }
                  p("fix/save 브랜치 올리기를 마쳤어요.");
                },
                children: "푸시",
              }),
              e.jsx(NaraControls.Button, {
                onClick: () => p("PR #482 초안을 갱신했어요."),
                children: "PR 만들기",
              }),
              e.jsx(NaraControls.Button, {
                onClick: () => {
                  w(!0), Z(0), p("선택한 파일 변경을 되돌렸어요.");
                },
                children: "파일 되돌리기",
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function N3() {
  const [l, i] = React.useState(!0),
    [r, c] = React.useState("WorkoutStore.kt"),
    [u, d] = React.useState("미리보기"),
    [h, x] = React.useState(""),
    p = {
      "WorkoutStore.kt": {
        meta: "오늘 고침 · 6KB · store/WorkoutStore.kt",
        preview: "새 OS에서도 안전하게 저장 파일을 열도록 바꿨어요.",
        source: "val out = store.openForWrite(id) ?: return SaveResult.Retry",
      },
      "README.md": {
        meta: "어제 고침 · 2KB · README.md",
        preview: "운동 기록 앱 로컬 실행 방법과 테스트 명령 안내예요.",
        source: `# 운동 기록 앱
저장 오류 확인은 테스트로 실행해요.`,
      },
    }[r];
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "작업 폴더",
        hint: "첨부한 파일은 없어요.",
        children: [
          e.jsx(FormItem, {
            title: "store 폴더",
            sub: l ? "열림 · 1개 파일" : "접힘 · 1개 파일",
            onClick: () => i((y) => !y),
          }),
          l &&
            e.jsx(FormItem, {
              title: "WorkoutStore.kt",
              sub: "오늘 고침",
              onClick: () => c("WorkoutStore.kt"),
            }),
          e.jsx(FormItem, { title: "README.md", sub: "문서 파일", onClick: () => c("README.md") }),
        ],
      }),
      e.jsxs(FormSection, {
        title: r,
        children: [
          e.jsx(FormItem, { title: "파일 정보", sub: p.meta }),
          e.jsx(FormSelect, {
            label: "보기 방식",
            value: u,
            options: ["미리보기", "원문"],
            onChange: d,
          }),
          u === "미리보기"
            ? e.jsx("p", { children: p.preview })
            : e.jsx("pre", { children: p.source }),
          h && e.jsx(FormNotice, { children: h }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              onClick: () => x(r + "을 만든 답으로 이동했어요."),
              children: "만든 답 보기",
            }),
          }),
        ],
      }),
    ],
  });
}
function cp({ mode: l }) {
  const [i, r] = React.useState("보통"),
    [c, u] = React.useState("미리보기"),
    [d, h] = React.useState(""),
    [x, j] = React.useState("버전 2"),
    [p, y] = React.useState(""),
    [g, S] = React.useState(!1);
  if (l === "image")
    return e.jsx("div", {
      className: "unit",
      children: e.jsxs(FormSection, {
        title: "고친 뒤 화면.png",
        children: [
          e.jsxs("div", {
            className: "pair",
            children: [
              e.jsx("strong", { children: "오늘의 운동 · 저장" }),
              e.jsx("small", { children: i === "크게" ? "확대 보기 중" : "기본 크기" }),
            ],
          }),
          e.jsx(FormItem, { title: "만든 때", sub: "오늘 13:41" }),
          e.jsx(FormItem, { title: "크기", sub: "312KB" }),
          e.jsx(FormItem, { title: "파일 이름", sub: "docs/고친 뒤 화면.png" }),
          e.jsx(FormSelect, {
            label: "화면 크기",
            value: i,
            options: ["보통", "크게"],
            onChange: r,
          }),
          p && e.jsx(FormNotice, { children: p }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => y("고친 뒤 화면.png 내려받기를 준비했어요."),
                children: "내려받기",
              }),
              e.jsx(NaraControls.Button, {
                onClick: () => y("이 그림을 만든 답 위치로 이동했어요."),
                children: "만든 답 보기",
              }),
            ],
          }),
        ],
      }),
    });
  if (l === "overflow")
    return e.jsx("div", {
      className: "unit",
      children: e.jsxs(FormSection, {
        title: "결과 목록",
        children: [
          e.jsx(FormNotice, {
            children:
              "파일 1개를 결과에 담지 못했어요. 영상.mov가 20MB보다 커요. 작업 폴더에는 그대로 있어요.",
          }),
          e.jsx(FormItem, { title: "저장 실패 원인.md", sub: "3KB · 버전 2 · 14:20" }),
          e.jsx(FormItem, { title: "고친 뒤 화면.png", sub: "312KB · 13:41" }),
          g && e.jsx(FormItem, { title: "영상.mov", sub: "24MB · 작업 폴더 보관" }),
          p && e.jsx(FormNotice, { children: p }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => {
                  S(!0), y("작업 폴더에서 영상.mov를 찾았어요.");
                },
                children: "파일 보기",
              }),
              g &&
                e.jsx(NaraControls.Button, {
                  onClick: () => y("작업 폴더 위치를 복사했어요."),
                  children: "위치 복사",
                }),
            ],
          }),
        ],
      }),
    });
  const v =
      x === "버전 1"
        ? "초안: 새 OS에서 저장 오류가 재현됐어요. 원인을 확인하는 중이에요."
        : "새 OS는 저장 파일을 바로 쓰는 것을 막아요. 파일을 여는 방식을 바꾸니 30번 모두 저장됐어요. 실제 기기에서는 아직 실행하지 않았어요.",
    k = d.trim() ? v.includes(d.trim()) : !0;
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "저장 실패 원인.md",
      children: [
        e.jsx(FormSelect, {
          label: "보기 방식",
          value: c,
          options: ["미리보기", "원문"],
          onChange: u,
        }),
        e.jsx(FormSelect, {
          label: "버전 선택",
          value: x,
          options: ["버전 2", "버전 1"],
          onChange: j,
        }),
        e.jsx(FormInput, { label: "문서에서 찾기", value: d, onChange: h }),
        !k && e.jsx(FormNotice, { children: "찾는 글자가 이 버전에 없어요." }),
        k &&
          (c === "미리보기"
            ? e.jsx("p", { children: v })
            : e.jsx("pre", {
                children:
                  `# 저장 실패 원인
` + v,
              })),
        e.jsx(FormItem, {
          title: "만든 때",
          sub: x === "버전 1" ? "오늘 13:20 · 2KB" : "오늘 14:20 · 3KB",
        }),
        e.jsx(FormItem, { title: "파일 이름", sub: "docs/저장 실패 원인.md" }),
        p && e.jsx(FormNotice, { children: p }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => y("저장 실패 원인.md 내려받기를 준비했어요."),
              children: "내려받기",
            }),
            e.jsx(NaraControls.Button, {
              onClick: () => y("이 문서를 만든 답으로 이동했어요."),
              children: "만든 답 보기",
            }),
          ],
        }),
      ],
    }),
  });
}
function w3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1);
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "되돌리기 상태",
      children: [
        e.jsx(FormNotice, {
          children: l
            ? "되돌리기를 취소했어요. 파일 3개를 최신 상태로 복구했어요."
            : "파일 3개를 13:20으로 되돌렸어요. 대화 글은 그대로예요.",
        }),
        r &&
          e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormItem, {
                title: "WorkoutStore.kt",
                sub: l ? "최신 상태 복구" : "13:20 상태로 돌아감",
              }),
              e.jsx(FormItem, {
                title: "WorkoutStoreTest.kt",
                sub: l ? "최신 상태 복구" : "13:20 상태로 돌아감",
              }),
              e.jsx(FormItem, {
                title: "README.md",
                sub: l ? "최신 상태 복구" : "13:20 상태로 돌아감",
              }),
            ],
          }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => i((u) => !u),
              children: l ? "다시 13:20으로 되돌리기" : "되돌리기 취소",
            }),
            e.jsx(NaraControls.Button, {
              onClick: () => c((u) => !u),
              children: r ? "목록 접기" : "바뀐 파일 보기",
            }),
          ],
        }),
      ],
    }),
  });
}
function M3() {
  const [l, i] = React.useState("전체"),
    [r, c] = React.useState([]),
    [u, d] = React.useState(""),
    h = () => {
      c([
        { id: 1, title: "배포 안내 메일", state: "답함", when: "14:12 · 담당자 확인" },
        { id: 2, title: "QA 요청 메모", state: "봄", when: "13:48 · 읽음 표시" },
        { id: 3, title: "공지 초안 전달", state: "확인 중", when: "13:20 · 전송 대기" },
      ]),
        d("보낸 예시 내역 3건을 불러왔어요.");
    },
    x = (p) => {
      c((y) => y.map((g) => (g.id === p ? { ...g, state: "거둬들임", when: "방금 거둬들임" } : g))),
        d("확인 중이던 발송을 거둬들였어요.");
    },
    j = l === "전체" ? r : r.filter((p) => p.state === l);
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "보낸 것",
      children: [
        e.jsx(FormSelect, {
          label: "발송 상태",
          value: l,
          options: ["전체", "답함", "봄", "확인 중", "거둬들임"],
          onChange: i,
        }),
        !j.length && e.jsx(FormNotice, { children: "아직 보낸 것이 없어요." }),
        j.map((p) =>
          e.jsx(
            FormItem,
            {
              title: p.title,
              sub: p.state + " · " + p.when,
              children:
                p.state === "확인 중" &&
                e.jsx(NaraControls.Button, { onClick: () => x(p.id), children: "거둬들이기" }),
            },
            p.id,
          ),
        ),
        u && e.jsx(FormNotice, { children: u }),
        !r.length &&
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: h,
              children: "예시 내역 보기",
            }),
          }),
      ],
    }),
  });
}
function A3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("오늘 18:00"),
    [u, d] = React.useState([]),
    [h, x] = React.useState(null),
    [j, p] = React.useState(""),
    y = () => {
      if (!l.trim()) {
        p("보낼 말을 먼저 적어 주세요.");
        return;
      }
      const S = { id: u.length + 1, text: l.trim(), when: r, paused: !1 };
      d((v) => v.concat(S)), i(""), p("이 대화에 예약을 넣었어요: " + S.text);
    },
    g = u.find((S) => S.id === h);
  return g
    ? e.jsx("div", {
        className: "unit",
        children: e.jsxs(FormSection, {
          title: "예약 상세",
          hint: "이 예약만 일시정지하거나 다시 켤 수 있어요.",
          children: [
            e.jsx(FormItem, {
              title: g.text,
              sub: g.when + " · " + (g.paused ? "일시정지" : "예약됨"),
            }),
            j && e.jsx(FormNotice, { children: j }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => {
                    d((S) => S.map((v) => (v.id === g.id ? { ...v, paused: !v.paused } : v))),
                      p(g.paused ? "이 예약을 다시 켰어요." : "이 예약을 일시정지했어요.");
                  },
                  children: g.paused ? "다시 켜기" : "일시정지",
                }),
                e.jsx(NaraControls.Button, {
                  onClick: () => {
                    d((S) => S.filter((v) => v.id !== g.id)), x(null), p("예약을 지웠어요.");
                  },
                  children: "예약 지우기",
                }),
                e.jsx(NaraControls.Button, { onClick: () => x(null), children: "목록으로" }),
              ],
            }),
          ],
        }),
      })
    : e.jsxs("div", {
        className: "unit",
        children: [
          e.jsxs(FormSection, {
            title: "예약된 말",
            children: [
              !u.length && e.jsx(FormNotice, { children: "예약이 없어요." }),
              u.map((S) =>
                e.jsx(
                  FormItem,
                  {
                    title: S.text,
                    sub: S.when + " · " + (S.paused ? "일시정지" : "예약됨"),
                    onClick: () => x(S.id),
                  },
                  S.id,
                ),
              ),
            ],
          }),
          e.jsxs(FormSection, {
            title: "새 예약 넣기",
            children: [
              e.jsx(FormInput, { label: "보낼 말", value: l, onChange: i }),
              e.jsx(FormSelect, {
                label: "보낼 시각",
                value: r,
                options: ["오늘 18:00", "내일 09:00", "월요일 10:00"],
                onChange: c,
              }),
              j && e.jsx(FormNotice, { children: j }),
              e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: y,
                  children: "예약 넣기",
                }),
              }),
            ],
          }),
        ],
      });
}
function D3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("앱이 죽는 비율"),
    [u, d] = React.useState(!1),
    h = {
      "앱이 죽는 비율": [
        ["13:20", "2.1% · 허용 띠 초과"],
        ["13:40", "끊긴 구간 · 측정 없음"],
        ["14:00", "0.4% · 허용 띠 안"],
        ["14:20", "0.1% · 배포 후 안정"],
      ],
      "응답 시간": [
        ["13:20", "420 ms · 허용 띠 초과"],
        ["13:40", "끊긴 구간 · 측정 없음"],
        ["14:00", "112 ms · 허용 띠 안"],
        ["14:20", "86 ms · 배포 후 안정"],
      ],
    };
  return e.jsx("div", {
    className: "unit",
    children: e.jsx(FormSection, {
      title: "수치",
      children: l
        ? e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormSelect, {
                label: "지표 선택",
                value: r,
                options: ["앱이 죽는 비율", "응답 시간"],
                onChange: c,
              }),
              e.jsx(FormNotice, {
                children:
                  r === "앱이 죽는 비율"
                    ? "허용 띠 0.0% ~ 0.5% · 13:40 구간은 측정이 끊겼어요."
                    : "허용 띠 0 ~ 150 ms · 13:40 구간은 측정이 끊겼어요.",
              }),
              h[r].map(([x, j]) => e.jsx(FormItem, { title: x, sub: j }, x)),
              u &&
                e.jsx(FormItem, {
                  title: "전후 비교",
                  sub:
                    r === "앱이 죽는 비율"
                      ? "배포 전 2.1% → 배포 후 0.1%"
                      : "배포 전 420 ms → 배포 후 86 ms",
                }),
              e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  onClick: () => d((x) => !x),
                  children: u ? "비교 접기" : "전후 비교 보기",
                }),
              }),
            ],
          })
        : e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormNotice, { children: "아직 값이 없어요." }),
              e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => i(!0),
                  children: "측정값 불러오기",
                }),
              }),
            ],
          }),
    }),
  });
}
function T3() {
  const [l, i] = React.useState("전체"),
    [r, c] = React.useState([
      { id: 1, title: "배포를 멈춤", meta: "14:52 · 나", kind: "배포", undoable: !0, undone: !1 },
      { id: 2, title: "5%에게 배포함", meta: "14:20 · 나", kind: "배포", undoable: !1, undone: !1 },
      {
        id: 3,
        title: "PR #482를 만듦",
        meta: "13:41 · Codex",
        kind: "코드",
        undoable: !0,
        undone: !1,
      },
      { id: 4, title: "맡김", meta: "13:10 · 나", kind: "작업", undoable: !1, undone: !1 },
    ]),
    [u, d] = React.useState(""),
    h = (j) => {
      const p = r.find((y) => y.id === j);
      p &&
        (c((y) => [
          {
            id: y.length + 10,
            title: p.title + " 되돌림",
            meta: "방금 · 나",
            kind: p.kind,
            undoable: !1,
            undone: !1,
          },
          ...y.map((g) => (g.id === j ? { ...g, undone: !0, undoable: !1 } : g)),
        ]),
        d(p.title + " 항목을 되돌렸어요."));
    },
    x = l === "전체" ? r : r.filter((j) => j.kind === l);
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "이력",
      children: [
        e.jsx(FormSelect, {
          label: "사건 종류",
          value: l,
          options: ["전체", "배포", "코드", "작업"],
          onChange: i,
        }),
        x.map((j) =>
          e.jsx(
            FormItem,
            {
              title: j.title,
              sub: j.undone ? j.meta + " · 되돌림" : j.meta,
              children:
                j.undoable && e.jsx(NaraControls.Button, { onClick: () => h(j.id), children: "되돌리기" }),
            },
            j.id,
          ),
        ),
        u && e.jsx(FormNotice, { children: u }),
      ],
    }),
  });
}
function z3() {
  const l = "내 계정 · 62% 남음",
    [r, c] = React.useState(""),
    [u, d] = React.useState("");
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "상세",
        children: [
          e.jsx(FormItem, { title: "프로젝트", sub: "운동 기록 앱" }),
          e.jsx(FormItem, { title: "워크플로", sub: "PM이 고르기" }),
          e.jsx(FormItem, { title: "모델", sub: "자동" }),
          e.jsx(FormItem, { title: "지금 일하는 AI", sub: "Claude · 연결됨" }),
          e.jsx(FormItem, { title: "계정", sub: l }),
          e.jsx(FormItem, { title: "쓴 돈", sub: "1,900원 · 42만 토큰" }),
          e.jsx(FormItem, { title: "남은 공간", sub: "38%" }),
          e.jsx(FormItem, { title: "실행하는 곳", sub: "이 컴퓨터 · 새 작업 폴더" }),
          e.jsx(FormItem, { title: "시작한 사람", sub: "나 · Mac에서" }),
          e.jsx(FormItem, { title: "브랜치", sub: "fix/save" }),
          e.jsx(FormItem, { title: "작업 폴더", sub: "work/fitness-save" }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "관리",
        children: [
          e.jsx(NaraAccountFlow.Switch,{name:"운동 저장할 때 앱이 죽음"}),
          r === "skills" &&
            e.jsx(SkillEvidence.Context, { back: () => c("") }),
          r === "diag" &&
            e.jsx(FormNotice, {
              children: "실행 컴퓨터 연결됨 · 최근 오류 없음 · 마지막 동기화 1분 전",
            }),
          u && e.jsx(FormNotice, { children: u }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { onClick: () => c("skills"), children: "지침과 스킬 전달 기록" }),
              e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => d("PM에게 새 작업으로 알렸어요."),
                children: "PM에게 새 작업으로 알리기",
              }),
              e.jsx(NaraControls.Button, { onClick: () => c("diag"), children: "문제 해결 정보" }),
            ],
          }),
        ],
      }),
    ],
  });
}
function R3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState(""),
    [u, d] = React.useState("PM이 고르기"),
    [h, x] = React.useState(null),
    [j, p] = React.useState(""),
    y = () => {
      if (!l.trim()) {
        p("할 일 제목을 적어 주세요.");
        return;
      }
      p(""), x({ title: l.trim(), criteria: r.trim() || "기준 없음", owner: u }), i(""), c("");
    };
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "할 일 넣기",
      children: [
        e.jsx(FormInput, { label: "할 일", value: l, onChange: i }),
        e.jsx(FormInput, { label: "완료 기준", value: r, onChange: c }),
        e.jsx(FormSelect, {
          label: "맡을 사람",
          value: u,
          options: ["PM이 고르기", "Claude", "Codex", "나"],
          onChange: d,
        }),
        j && e.jsx(FormNotice, { children: j }),
        h &&
          e.jsxs(FormNotice, {
            children: ["넣었어요: ", h.title, " · 담당 ", h.owner, " · ", h.criteria],
          }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, { className: "primary", onClick: y, children: "넣기" }),
        }),
      ],
    }),
  });
}
function Z3() {
  const [l, i] = React.useState("하는 중"),
    [r, c] = React.useState(!1),
    [u, d] = React.useState(""),
    [h, x] = React.useState(""),
    [j, p] = React.useState(""),
    y = (g) => {
      if (g === "끝냄" && !h) {
        c(!0), p("끝냄으로 바꾸려면 근거를 먼저 적어 주세요.");
        return;
      }
      i(g), c(!1), p("상태를 바꿨어요: " + g);
    };
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "걸음 수 기록 바로잡기",
      children: [
        e.jsx(FormItem, { title: "지금 상태", sub: l }),
        h && e.jsx(FormItem, { title: "완료 근거", sub: h }),
        e.jsx(FormSelect, {
          label: "상태 바꾸기",
          value: l,
          options: ["할 일", "하는 중", "끝냄", "제외"],
          onChange: y,
        }),
        r &&
          e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormInput, {
                label: "무엇을 보고 확인했나요?",
                value: u,
                onChange: d,
                multiline: !0,
              }),
              e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: () => {
                      if (!u.trim()) {
                        p("근거를 한 줄 이상 적어 주세요.");
                        return;
                      }
                      x(u.trim()), i("끝냄"), c(!1), p("근거와 함께 끝냄으로 바꿨어요.");
                    },
                    children: "확인",
                  }),
                  e.jsx(NaraControls.Button, { onClick: () => c(!1), children: "취소" }),
                ],
              }),
            ],
          }),
        j && e.jsx(FormNotice, { children: j }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, { onClick: () => c(!0), children: "끝났는지 확인" }),
            e.jsx(NaraControls.Button, {
              onClick: () => {
                i("제외"), p("목록에는 줄로 남기고 뺐어요.");
              },
              children: "빼기",
            }),
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => p("이 할 일부터 이어서 하도록 열었어요."),
              children: "이것부터 이어서 하기",
            }),
          ],
        }),
      ],
    }),
  });
}
function E3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState(""),
    [u, d] = React.useState("");
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "끝났다고 볼 근거",
      hint: "걸음 수 기록 바로잡기",
      children: [
        e.jsx(FormInput, {
          label: "무엇을 보고 확인했나요?",
          value: l,
          onChange: i,
          multiline: !0,
        }),
        u && e.jsx(FormNotice, { children: u }),
        r && e.jsxs(FormNotice, { children: ["근거를 저장하고 끝냄으로 바꿨어요: ", r] }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => {
                if (!l.trim()) {
                  d("확인한 근거를 먼저 적어 주세요.");
                  return;
                }
                d(""), c(l.trim());
              },
              children: "확인",
            }),
            e.jsx(NaraControls.Button, {
              onClick: () => {
                i(""), d(""), c("저장을 취소했어요. 하는 중 상태를 유지해요.");
              },
              children: "취소",
            }),
          ],
        }),
      ],
    }),
  });
}
function P3() {
  const [l, i] = React.useState("전체"),
    [r, c] = React.useState([
      {
        id: 1,
        text: "걸음 수 기록 바로잡기를 넣음",
        meta: "14:52 · PM",
        who: "PM",
        reopenable: !1,
        reopened: !1,
      },
      {
        id: 2,
        text: "리뷰를 끝냄",
        meta: "14:10 · Antigravity",
        who: "Antigravity",
        reopenable: !0,
        reopened: !1,
      },
      {
        id: 3,
        text: "원인 찾기를 끝냄",
        meta: "13:20 · Claude",
        who: "Claude",
        reopenable: !0,
        reopened: !1,
      },
    ]),
    [u, d] = React.useState(""),
    h = (j) => {
      const p = r.find((y) => y.id === j);
      p &&
        (c((y) => [
          {
            id: y.length + 10,
            text: p.text.replace("를 끝냄", "") + " 다시 열기",
            meta: "방금 · 나",
            who: "나",
            reopenable: !1,
            reopened: !1,
          },
          ...y.map((g) => (g.id === j ? { ...g, reopenable: !1, reopened: !0 } : g)),
        ]),
        d("항목을 다시 열었어요. 기록에 남겼어요."));
    },
    x = l === "전체" ? r : r.filter((j) => j.who === l);
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "할 일이 바뀐 기록",
      children: [
        e.jsx(FormSelect, {
          label: "행위자",
          value: l,
          options: ["전체", "PM", "Claude", "Antigravity", "나"],
          onChange: i,
        }),
        x.map((j) =>
          e.jsx(
            FormItem,
            {
              title: j.text,
              sub: j.reopened ? j.meta + " · 다시 열림" : j.meta,
              children:
                j.reopenable && e.jsx(NaraControls.Button, { onClick: () => h(j.id), children: "다시 열기" }),
            },
            j.id,
          ),
        ),
        u && e.jsx(FormNotice, { children: u }),
      ],
    }),
  });
}
function ay({ mode: l }) {
  const [i, r] = React.useState(!1),
    [c, u] = React.useState(""),
    d = l === "truncated";
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: d ? "출력 결과" : "명령 3개 · 파일 2개 · 1분 12초",
      children: [
        d &&
          e.jsx(FormNotice, {
            children: i
              ? "전체 640줄을 모두 불러왔어요."
              : "일부만 남아 있어요. 앞 200줄까지 저장했어요.",
          }),
        e.jsx("pre", {
          children: i
            ? `$ ./gradlew test
212 tests passed
저장 테스트 30/30 통과
메모리 검사 통과
전체 로그 640줄 끝`
            : `$ ./gradlew test
212 tests passed`,
        }),
        c && e.jsx(FormNotice, { children: c }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => {
                r((h) => !h), u(i ? "요약 보기로 줄였어요." : "원문 전체 보기를 열었어요.");
              },
              children: i ? "요약 보기" : "전체 보기",
            }),
            !d &&
              e.jsxs(e.Fragment, {
                children: [
                  e.jsx(NaraControls.Button, {
                    onClick: () => u("출력을 복사했어요."),
                    children: "출력 복사",
                  }),
                  e.jsx(NaraControls.Button, {
                    onClick: () => u("다시 실행해 212개 모두 통과했어요."),
                    children: "다시 실행하기",
                  }),
                ],
              }),
          ],
        }),
      ],
    }),
  });
}
function B3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1);
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "가려진 출력",
      children: [
        e.jsx(FormNotice, {
          children: "비밀 값이 있어서 출력을 가렸어요. DEMO_TOKEN과 같은 글자가 있었어요.",
        }),
        e.jsx("pre", { children: "export DEMO_TOKEN=[가려짐]" }),
        l &&
          e.jsx(FormNotice, {
            children: "원문 값은 화면과 기록에 남기지 않아요. 필요하면 설정에서 키를 교체하세요.",
          }),
        r && e.jsx(FormNotice, { children: "가림 상태를 유지한 채 확인했어요." }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              onClick: () => i((u) => !u),
              children: l ? "규칙 접기" : "가린 규칙 보기",
            }),
            e.jsx(NaraControls.Button, { className: "primary", onClick: () => c(!0), children: "확인" }),
          ],
        }),
      ],
    }),
  });
}
function O3() {
  const [l, i] = React.useState(!1);
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "외부 이미지",
      children: [
        l
          ? e.jsx(FormNotice, {
              children: "외부 이미지를 불러왔어요(예시). 출처: img.example.com/screen.png",
            })
          : e.jsx(FormNotice, {
              children: "외부 이미지예요. 불러오면 그 사이트에 접속 기록이 남아요.",
            }),
        e.jsx(FormItem, { title: "출처 주소", sub: "img.example.com/screen.png" }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            className: "primary",
            onClick: () => i((r) => !r),
            children: l ? "다시 가리기" : "불러오기",
          }),
        }),
      ],
    }),
  });
}
function L3() {
  const [l, i] = React.useState("");
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "이 주소를 열까요?",
      children: [
        e.jsx(FormItem, { title: "연결할 주소", sub: "docs.example.com/save" }),
        e.jsx(FormNotice, {
          children: "누르면 바깥 브라우저로 이동해요. 주소를 확인한 뒤 열어 주세요.",
        }),
        l && e.jsx(FormNotice, { children: l }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => i("외부 브라우저 열기를 준비했어요(예시)."),
              children: "열기",
            }),
            e.jsx(NaraControls.Button, { onClick: () => i("열지 않고 취소했어요."), children: "취소" }),
          ],
        }),
      ],
    }),
  });
}
function H3() {
  const [l, i] = React.useState("정사각형"),
    [r, c] = React.useState(1),
    [u, d] = React.useState("");
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "가게 소식 배경",
      children: [
        e.jsx(FormItem, { title: "현재 결과", sub: l + " · " + r + "번째 생성" }),
        e.jsx(FormSelect, {
          label: "비율",
          value: l,
          options: ["정사각형", "가로", "세로"],
          onChange: i,
        }),
        u && e.jsx(FormNotice, { children: u }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => {
                c((h) => h + 1),
                  d(l + " 비율로 다시 만들었어요. 오늘 남은 한도 " + Math.max(0, 19 - r) + "장.");
              },
              children: "다시 만들기",
            }),
            e.jsx(NaraControls.Button, {
              onClick: () => d("가게 소식 배경 내려받기를 준비했어요."),
              children: "내려받기",
            }),
          ],
        }),
      ],
    }),
  });
}
function G3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("20장"),
    [u, d] = React.useState("20장"),
    [h, x] = React.useState("");
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "그림 한도",
      children: [
        e.jsx(FormNotice, {
          children:
            u === "20장"
              ? "오늘 만들 수 있는 그림 20장을 다 썼어요. 내일 00:00에 다시 만들 수 있어요."
              : "오늘 그림 한도를 " + u + "으로 늘렸어요. 바로 다시 만들 수 있어요.",
        }),
        l &&
          e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormSelect, {
                label: "하루 한도",
                value: r,
                options: ["20장", "40장", "60장"],
                onChange: c,
              }),
              e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: () => {
                      d(r), i(!1), x("한도를 " + r + "으로 저장했어요.");
                    },
                    children: "저장",
                  }),
                  e.jsx(NaraControls.Button, { onClick: () => i(!1), children: "취소" }),
                ],
              }),
            ],
          }),
        h && e.jsx(FormNotice, { children: h }),
        !l &&
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => i(!0),
              children: "한도 바꾸기",
            }),
          }),
      ],
    }),
  });
}
function Y3() {
  const [l, i] = React.useState(!0),
    [r, c] = React.useState("1배");
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "답 읽어 주기",
      children: [
        e.jsx(FormNotice, {
          children: l
            ? "답을 읽고 있어요. 0:08 / 0:31 · 속도 " + r
            : "읽기를 멈췄어요. 0:08 위치에서 기다려요.",
        }),
        e.jsx(FormSelect, {
          label: "읽기 속도",
          value: r,
          options: ["1배", "1.2배", "1.5배"],
          onChange: c,
        }),
        e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            className: "primary",
            onClick: () => i((u) => !u),
            children: l ? "읽기 멈추기" : "이어서 듣기",
          }),
        }),
      ],
    }),
  });
}
function W3() {
  const [l, i] = React.useState("banner"),
    [r, c] = React.useState("");
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "문서 찾기(MCP)",
      children: [
        e.jsx(FormNotice, { children: "문서 찾기(MCP)가 실패했어요. 답은 문서 없이 썼어요." }),
        e.jsx(FormItem, { title: "실패 이유", sub: "응답 시간 초과" }),
        l === "settings" &&
          e.jsx(FormItem, { title: "연결 상태", sub: "내부 문서 서버 · 응답 없음" }),
        r && e.jsx(FormNotice, { children: r }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => {
                i("settings"), c("MCP 연결 설정을 열었어요.");
              },
              children: "설정 열기",
            }),
            e.jsx(NaraControls.Button, {
              onClick: () => c("문서 없이 작성한 답으로 계속 진행해요."),
              children: "문서 없이 계속",
            }),
            l === "settings" &&
              e.jsx(NaraControls.Button, {
                onClick: () => c("다시 연결을 시도했지만 아직 응답이 없어요."),
                children: "다시 연결 확인",
              }),
          ],
        }),
      ],
    }),
  });
}
function F3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1);
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "사이드 챗 알림",
      children: [
        e.jsx(FormNotice, { children: "사이드 챗이 답했어요. 저장 실패를 막는 다른 방법이에요." }),
        l &&
          e.jsx(FormItem, {
            title: "사이드 챗 답",
            sub: "임시 파일에 먼저 쓰고 다 쓰면 이름을 바꾸는 방법을 제안했어요.",
          }),
        r && e.jsx(FormNotice, { children: "본 대화에 전했어요. 하던 일에 반영됐어요." }),
        e.jsx(FormActions, {
          children: l
            ? e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => c(!0),
                children: "본 대화에 전하기",
              })
            : e.jsx(NaraControls.Button, { className: "primary", onClick: () => i(!0), children: "보기" }),
        }),
      ],
    }),
  });
}
function op({ mode: l }) {
  const [i, r] = React.useState(""),
    [c, u] = React.useState(!1),
    [d, h] = React.useState(!1),
    x = "임시 파일에 먼저 쓰고, 다 쓰면 이름을 바꾸는 방법으로 저장해 주세요.";
  return l === "failed"
    ? e.jsx("div", {
        className: "unit",
        children: e.jsxs(FormSection, {
          title: "사이드 챗",
          children: [
            e.jsx(FormNotice, {
              children: d
                ? "본 대화를 되살리고 전하려던 말을 보냈어요."
                : c
                  ? "본 대화를 되살렸어요. 이제 전하려던 말을 보낼 수 있어요."
                  : "본 대화에 전하지 못했어요. 본 대화를 보관해서 말을 받을 수 없어요. 전하려던 말은 여기 남아 있어요.",
            }),
            e.jsx(FormItem, { title: "남아 있는 말", sub: x }),
            e.jsx(FormActions, {
              children: c
                ? e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: () => h(!0),
                    children: "전하려던 말 보내기",
                  })
                : e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: () => u(!0),
                    children: "대화 되살리기",
                  }),
            }),
          ],
        }),
      })
    : l === "incoming"
      ? e.jsx("div", {
          className: "unit",
          children: e.jsxs(FormSection, {
            title: "본 대화",
            children: [
              e.jsx(FormItem, { title: "사이드 챗에서 전함", sub: x }),
              e.jsx(FormNotice, { children: i || "저장 방식을 바꾸는 중 · 4초" }),
              e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: () => r("전한 내용을 반영 완료로 표시했어요."),
                    children: "반영 확인",
                  }),
                  e.jsx(NaraControls.Button, {
                    onClick: () => r("사이드 챗 원문으로 이동했어요."),
                    children: "전한 원문 보기",
                  }),
                ],
              }),
            ],
          }),
        })
      : e.jsx("div", {
          className: "unit",
          children: e.jsxs(FormSection, {
            title: "사이드 챗",
            children: [
              e.jsx(FormNotice, { children: "본 대화에 전했어요. 하던 일에 바로 들어갔어요." }),
              e.jsx(FormItem, { title: "전한 말", sub: x }),
              i && e.jsx(FormNotice, { children: i }),
              e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => r("본 대화의 반영 위치로 이동했어요."),
                  children: "본 대화 보기",
                }),
              }),
            ],
          }),
        });
}
function ry({ mode: l }) {
  const [i, r] = React.useState("pending"),
    c = l === "unknown";
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: c ? "휴대폰에서 보낸 말이 멈춰 있어요" : "끊은 휴대폰이 보낸 말이 멈춰 있어요",
      children: [
        i === "pending" &&
          e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormNotice, {
                children: c
                  ? "보낸 기기를 알 수 없어요. 내용을 확인한 뒤 보내거나 지워 주세요."
                  : "연결을 끊은 휴대폰이 보낸 말이에요. 보내거나 지울 수 있어요.",
              }),
              e.jsx(FormItem, { title: "멈춘 말", sub: "실제 기기에서도 실행해 봐" }),
              e.jsx(FormItem, { title: "보낸 기기", sub: c ? "알 수 없음" : "내 iPhone" }),
              e.jsx(FormItem, { title: "함께 기다리는 말", sub: "1개" }),
              e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: () => r("sent"),
                    children: "보내기",
                  }),
                  e.jsx(NaraControls.Button, { onClick: () => r("deleted"), children: "지우기" }),
                ],
              }),
            ],
          }),
        i === "sent" &&
          e.jsx(FormNotice, { children: "멈춘 말을 본 대화로 보냈어요. 남은 멈춘 말은 없어요." }),
        i === "deleted" &&
          e.jsx(FormNotice, { children: "멈춘 말을 지웠어요. 남은 멈춘 말은 없어요." }),
      ],
    }),
  });
}
function U3() {
  const [l, i] = React.useState("전체"),
    [r, c] = React.useState(!1),
    [u, d] = React.useState(!1),
    h = [
      ...(u
        ? []
        : [
            {
              id: "held",
              kind: "멈춘 말",
              title: "저장 방식 고치기",
              sub: "끊은 휴대폰이 보냈어요.",
            },
          ]),
      {
        id: "approve",
        kind: "승인",
        title: "초대장 40통을 보낼까요?",
        sub: "동의 확인 봇 · 가을 모임",
      },
      {
        id: "question",
        kind: "질문",
        title: "오래된 기기도 지원할까요?",
        sub: "저장 방식 고치기 · Codex",
      },
    ],
    x = l === "전체" ? h : h.filter((j) => j.kind === l);
  return r && !u
    ? e.jsx("div", {
        className: "unit",
        children: e.jsxs(FormSection, {
          title: "저장 방식 고치기",
          children: [
            e.jsx(FormNotice, { children: "멈춘 말이 1개 있어요. 내용을 확인하고 정해 주세요." }),
            e.jsx(FormItem, { title: "보낸 기기", sub: "내 iPhone (연결 끊김)" }),
            e.jsx(FormItem, { title: "내용", sub: "실제 기기에서도 실행해 봐" }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => {
                    d(!0), c(!1);
                  },
                  children: "보내기",
                }),
                e.jsx(NaraControls.Button, {
                  onClick: () => {
                    d(!0), c(!1);
                  },
                  children: "지우기",
                }),
              ],
            }),
          ],
        }),
      })
    : e.jsx("div", {
        className: "unit",
        children: e.jsxs(FormSection, {
          title: "확인함",
          children: [
            e.jsx(FormSelect, {
              label: "항목 필터",
              value: l,
              options: ["전체", "멈춘 말", "승인", "질문"],
              onChange: i,
            }),
            !u &&
              e.jsx(FormNotice, {
                children: "멈춘 말이 1개 있어요. 저장 방식 고치기 · 끊은 휴대폰이 보냈어요.",
              }),
            u && e.jsx(FormNotice, { children: "멈춘 말을 모두 처리했어요." }),
            x.map((j) => e.jsx(FormItem, { title: j.title, sub: j.sub }, j.id)),
            !u &&
              e.jsx(FormActions, {
                children: e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => c(!0),
                  children: "대화 열기",
                }),
              }),
          ],
        }),
      });
}
function cy({ mode: l }) {
  const [i, r] = React.useState("blocked"),
    [c, u] = React.useState(1),
    [d, h] = React.useState(!1),
    x = l === "project";
  return e.jsx("div", {
    className: "unit",
    children: e.jsx(FormSection, {
      title: x ? "프로젝트 보관" : "대화 보관",
      children: d
        ? e.jsx(FormNotice, { children: x ? "프로젝트를 보관했어요." : "대화를 보관했어요." })
        : c > 0
          ? e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, {
                  children: x
                    ? "아직 보관할 수 없어요. 저장 방식 고치기 대화에 멈춘 말이 1개 있어요."
                    : "아직 보관할 수 없어요. 멈춘 말 1개를 먼저 보내거나 지워 주세요.",
                }),
                i === "detail" &&
                  e.jsxs(e.Fragment, {
                    children: [
                      e.jsx(FormItem, {
                        title: "멈춘 말",
                        sub: "실제 기기에서도 실행해 봐 · 내 iPhone",
                      }),
                      e.jsxs(FormActions, {
                        children: [
                          e.jsx(NaraControls.Button, {
                            className: "primary",
                            onClick: () => u(0),
                            children: "보내기",
                          }),
                          e.jsx(NaraControls.Button, { onClick: () => u(0), children: "지우기" }),
                        ],
                      }),
                    ],
                  }),
                i === "blocked" &&
                  e.jsx(FormActions, {
                    children: e.jsx(NaraControls.Button, {
                      className: "primary",
                      onClick: () => r("detail"),
                      children: x ? "대화 열기" : "보기",
                    }),
                  }),
              ],
            })
          : e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, { children: "멈춘 말을 처리했어요. 이제 보관할 수 있어요." }),
                e.jsx(FormActions, {
                  children: e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: () => h(!0),
                    children: x ? "프로젝트 보관" : "대화 보관",
                  }),
                }),
              ],
            }),
    }),
  });
}
function Q3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1),
    [u, d] = React.useState(!1);
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "보관 완료",
      children: [
        e.jsx(FormNotice, {
          children: u
            ? "안 올린 커밋을 버리고 작업 폴더를 정리했어요."
            : "작업 폴더는 남겼어요. 안 올린 커밋 2개가 있어요.",
        }),
        !u && e.jsx(FormItem, { title: "남은 폴더", sub: "work/fitness-save · 안 올린 커밋 2개" }),
        l &&
          !u &&
          e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormItem, { title: "저장 파일 열기 방식 수정", sub: "안 올린 커밋" }),
              e.jsx(FormItem, { title: "반복 저장 테스트 추가", sub: "안 올린 커밋" }),
            ],
          }),
        r &&
          !u &&
          e.jsx(FormNotice, {
            children: "폴더를 지우면 안 올린 커밋 2개가 사라져요. 정말 정리할까요?",
          }),
        !u &&
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { onClick: () => i((h) => !h), children: l ? "커밋 접기" : "보기" }),
              r
                ? e.jsxs(e.Fragment, {
                    children: [
                      e.jsx(NaraControls.Button, {
                        className: "primary",
                        onClick: () => d(!0),
                        children: "커밋 버리고 정리",
                      }),
                      e.jsx(NaraControls.Button, { onClick: () => c(!1), children: "남겨두기" }),
                    ],
                  })
                : e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: () => c(!0),
                    children: "폴더 정리",
                  }),
            ],
          }),
      ],
    }),
  });
}
function V3() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("작업 끝나고 업데이트"),
    [u, d] = React.useState("");
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "앱 업데이트",
      children: [
        e.jsx(FormNotice, {
          children: "새 버전 1.9가 있어요. 진행 중인 일이 끝나면 업데이트할 수 있어요.",
        }),
        l &&
          e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormItem, { title: "바뀌는 점", sub: "저장 오류 수정 · 속도 개선" }),
              e.jsx(FormItem, { title: "진행 중인 일", sub: "1개 실행 중" }),
              e.jsx(FormSelect, {
                label: "업데이트 방식",
                value: r,
                options: ["작업 끝나고 업데이트", "지금 알림만 숨기기"],
                onChange: c,
              }),
            ],
          }),
        u && e.jsx(FormNotice, { children: u }),
        e.jsx(FormActions, {
          children: l
            ? e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => d("설정을 저장했어요: " + r),
                children: "예약 저장",
              })
            : e.jsx(NaraControls.Button, { className: "primary", onClick: () => i(!0), children: "보기" }),
        }),
      ],
    }),
  });
}
function K3() {
  const l = [
      { name: "저장 화면", detail: "새 OS에서 저장 버튼을 누른 직후 멈춘 화면" },
      { name: "오류 화면", detail: "파일 쓰기 권한 거부 안내가 뜬 화면" },
    ],
    [i, r] = React.useState(0),
    [c, u] = React.useState(!1),
    d = l[i];
  return e.jsx("div", {
    className: "unit",
    children: e.jsxs(FormSection, {
      title: "사진 첨부",
      children: [
        e.jsx(FormItem, { title: "함께 보낸 말", sub: "여기서 죽어요" }),
        e.jsx(FormItem, {
          title: d.name,
          sub: "사진 " + (i + 1) + " / " + l.length + " · " + d.detail,
        }),
        c &&
          e.jsxs(FormNotice, {
            children: ["크게 보기 중: ", d.name, ". 옆으로 넘겨 다른 사진도 볼 수 있어요."],
          }),
        e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              disabled: i === 0,
              onClick: () => r((h) => Math.max(0, h - 1)),
              children: "이전 사진",
            }),
            e.jsx(NaraControls.Button, {
              disabled: i === l.length - 1,
              onClick: () => r((h) => Math.min(l.length - 1, h + 1)),
              children: "다음 사진",
            }),
            e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => u((h) => !h),
              children: c ? "기본 크기로" : "크게 보기",
            }),
          ],
        }),
      ],
    }),
  });
}
function J3() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("");
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "새 대화",
        children: [
          e.jsx(FormNotice, { children: "무엇을 할까요? 말로 적으면 돼요." }),
          e.jsx(FormInput, { label: "메시지", value: l, onChange: i, multiline: !0 }),
          r && e.jsx(FormNotice, { children: r }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              className: "primary",
              onClick: () => {
                if (!l.trim()) {
                  c("먼저 보낼 말을 적어 주세요.");
                  return;
                }
                c("새 대화를 시작했어요: " + l.trim()), i("");
              },
              children: "보내기",
            }),
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "이어서 하기",
        children: [
          e.jsx(FormItem, {
            title: "운동 저장할 때 앱이 죽음",
            sub: "마지막 대화 · 10분 전",
            onClick: () => c("이전 대화를 열었어요: 운동 저장할 때 앱이 죽음"),
          }),
          e.jsx(FormItem, {
            title: "검색 속도 개선",
            sub: "마지막 대화 · 어제",
            onClick: () => c("이전 대화를 열었어요: 검색 속도 개선"),
          }),
        ],
      }),
    ],
  });
}
const oy = [
  "저장 실패 원인.md",
  "고친 뒤 화면.png",
  "재현 기록.txt",
  "테스트 요약.md",
  "오류 비교표.csv",
  "배포 점검표.md",
];
const dy = [
  "#482 저장 방식 고침 · 머지 가능",
  "#491 걸음 수가 두 배로 적히는 문제 · 검사 중",
  "#490 저장에 실패하면 다시 시도 · 머지 가능",
  "#488 새 OS에서 파일 여는 방식을 하나로 · 초안",
  "#487 저장 테스트를 기기마다 반복 · 머지 가능",
  "#486 오류 보고에 OS 버전 넣기 · 실패",
];
function dp({ mirror: l = "none" }) {
  const [i, r] = React.useState(!1),
    [c, u] = React.useState(!1),
    [d, h] = React.useState(!1),
    [x, j] = React.useState(!1);
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "실행 중인 서버 · 3개",
        children: [
          e.jsx(FormItem, { title: "localhost:5173", sub: "프로젝트 · 웹 개발 서버" }),
          e.jsx(FormItem, { title: "localhost:4226", sub: "에이전트 · sccache" }),
          e.jsx(FormItem, { title: "localhost:3000", sub: "호스트 · 로컬 API" }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "진행 · 결과",
        children: [
          e.jsx(FormItem, {
            title: "진행 단계",
            sub: "원인 찾기 · 고치기 · 리뷰 · 5%에게 배포하기",
          }),
          (i ? oy : oy.slice(0, 2)).map((p) => e.jsx(FormItem, { title: p, sub: "결과 파일" }, p)),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              onClick: () => r((p) => !p),
              children: i ? "결과 접기" : "결과 더 보기",
            }),
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "할 일 · 이슈",
        children: [
          e.jsx(FormItem, { title: "걸음 수 기록 바로잡기", sub: "할 일 7/12" }),
          e.jsx(FormItem, { title: "실제 기기에서 저장 확인", sub: "담당: 나" }),
          c && e.jsx(FormItem, { title: "고친 버전 다시 배포", sub: "대기 중" }),
          (d ? dy : dy.slice(0, 2)).map((p) => e.jsx(FormItem, { title: p }, p)),
          e.jsx(FormItem, { title: "Diff", sub: "+1,284 −306 · 파일 4개" }),
          e.jsx(FormItem, { title: "수치 · 이력", sub: "앱 죽는 비율 0.1% · 이력 31건" }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                onClick: () => u((p) => !p),
                children: c ? "할 일 접기" : "할 일 더 보기",
              }),
              e.jsx(NaraControls.Button, {
                onClick: () => h((p) => !p),
                children: d ? "이슈 접기" : "이슈 더 보기",
              }),
            ],
          }),
        ],
      }),
      l !== "none" &&
        e.jsxs(FormSection, {
          title: l === "android" ? "Android 에뮬레이터" : "iOS 시뮬레이터",
          children: [
            e.jsx(FormNotice, {
              children: x
                ? (l === "android" ? "Pixel 10" : "iPhone") + " 작은 실행 화면을 펼쳤어요."
                : (l === "android" ? "Pixel 10" : "iPhone") + " 작은 실행 화면 띠가 접혀 있어요.",
            }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => j((p) => !p),
                children: x ? "작은 화면 접기" : "작은 화면 펼치기",
              }),
            }),
          ],
        }),
    ],
  });
}
const uy = [
  ["localhost:5173", "프로젝트 · 웹 개발 서버"],
  ["localhost:5174", "프로젝트 · 관리자 화면"],
  ["localhost:6006", "프로젝트 · 부품 갤러리"],
  ["localhost:8081", "프로젝트 · 앱 묶음 서버"],
  ["localhost:4000", "프로젝트 · 미리보기 서버"],
  ["localhost:4226", "에이전트 · sccache"],
  ["localhost:4310", "에이전트 · 테스트용 배포 서버"],
  ["localhost:9229", "에이전트 · 디버거"],
  ["localhost:3000", "호스트 · 로컬 API"],
  ["localhost:5432", "호스트 · 데이터베이스"],
  ["localhost:6379", "호스트 · 캐시 서버"],
  ["localhost:8080", "호스트 · 문서 서버"],
];
function ld({ mode: l }) {
  const i = l === "muted" || l === "muted-disk",
    r = l === "disk" || l === "muted-disk",
    c = l === "combo-android" ? "android" : l === "combo-ios" ? "ios" : "none",
    u = c !== "none",
    [d, h] = React.useState(i),
    [x, j] = React.useState("1시간 동안 숨김"),
    [p, y] = React.useState(!1),
    [g, S] = React.useState(!1),
    [v, k] = React.useState(!1),
    [A, z] = React.useState(!1),
    w = u
      ? v
        ? uy
        : uy.slice(0, 3)
      : [
          ["localhost:5173", "프로젝트 · 웹 개발 서버"],
          ["localhost:4226", "에이전트 · sccache"],
          ["localhost:3000", "호스트 · 로컬 API"],
        ];
  return e.jsxs("div", {
    className: "unit",
    children: [
      e.jsxs(FormSection, {
        title: "실행 컴퓨터",
        children: [
          !d &&
            l !== "disk" &&
            e.jsx(FormNotice, {
              children:
                "내 MacBook Pro가 바빠요. 작업 2개가 빈 CPU를 기다리고 있어요. CPU 94% · 대기 2.",
            }),
          d &&
            e.jsxs(FormNotice, { children: ["바쁘다는 알림을 이 기기에서 숨겼어요. (", x, ")"] }),
          r &&
            !g &&
            e.jsx(FormNotice, {
              children: "저장 공간이 부족해요. 남은 공간 4.2 GB · 빌드가 멈출 수 있어요.",
            }),
          g && e.jsx(FormNotice, { children: "공간을 비웠어요. 남은 공간이 12.4 GB가 됐어요." }),
          p &&
            !g &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormItem, { title: "빌드 캐시", sub: "6.8 GB" }),
                e.jsx(FormItem, { title: "임시 파일", sub: "1.4 GB" }),
              ],
            }),
          (l === "busy" || d) &&
            e.jsx(FormSelect, {
              label: "숨김 기간",
              value: x,
              options: ["1시간 동안 숨김", "해제될 때까지 숨김"],
              onChange: j,
            }),
          e.jsxs(FormActions, {
            children: [
              r &&
                !g &&
                !p &&
                e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => y(!0),
                  children: "공간 비우기",
                }),
              r &&
                !g &&
                p &&
                e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => S(!0),
                  children: "정리 실행",
                }),
              l !== "disk" &&
                e.jsx(NaraControls.Button, {
                  onClick: () => h((N) => !N),
                  children: d ? "다시 알림 켜기" : "이 기기에서 숨기기",
                }),
            ],
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "실행 중인 서버 · " + (u ? "12개" : "3개"),
        children: [
          w.map(([N, T]) => e.jsx(FormItem, { title: N, sub: T }, N)),
          u &&
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                onClick: () => k((N) => !N),
                children: v ? "서버 접기" : "서버 더 보기",
              }),
            }),
        ],
      }),
      c !== "none" &&
        e.jsxs(FormSection, {
          title: c === "android" ? "Android 에뮬레이터" : "iOS 시뮬레이터",
          children: [
            e.jsx(FormNotice, {
              children: A
                ? (c === "android" ? "Pixel 10" : "iPhone") + " 실행 화면을 펼쳤어요."
                : (c === "android" ? "Pixel 10" : "iPhone") + " 실행 화면이 접혀 있어요.",
            }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => z((N) => !N),
                children: A ? "작은 화면 접기" : "작은 화면 펼치기",
              }),
            }),
          ],
        }),
    ],
  });
}
function q3({ index: l }) {
  switch (l) {
    case 129:
      return e.jsx(rp, {});
    case 131:
      return e.jsx(N3, {});
    case 134:
      return e.jsx(M3, {});
    case 135:
      return e.jsx(A3, {});
    case 136:
      return e.jsx(D3, {});
    case 137:
      return e.jsx(T3, {});
    case 138:
      return e.jsx(z3, {});
    case 159:
      return e.jsx(R3, {});
    case 160:
      return e.jsx(Z3, {});
    case 161:
      return e.jsx(E3, {});
    case 162:
      return e.jsx(P3, {});
    case 163:
      return e.jsx(cp, { mode: "image" });
    case 164:
      return e.jsx(cp, { mode: "doc" });
    case 346:
      return e.jsx(ay, { mode: "expanded" });
    case 347:
      return e.jsx(ay, { mode: "truncated" });
    case 348:
      return e.jsx(B3, {});
    case 349:
      return e.jsx(O3, {});
    case 350:
      return e.jsx(L3, {});
    case 351:
      return e.jsx(H3, {});
    case 352:
      return e.jsx(G3, {});
    case 353:
      return e.jsx(Y3, {});
    case 354:
      return e.jsx(W3, {});
    case 355:
      return e.jsx(F3, {});
    case 356:
      return e.jsx(ry, { mode: "disconnected" });
    case 357:
      return e.jsx(ry, { mode: "unknown" });
    case 358:
      return e.jsx(cy, { mode: "thread" });
    case 359:
      return e.jsx(cy, { mode: "project" });
    case 360:
      return e.jsx(U3, {});
    case 361:
      return e.jsx(w3, {});
    case 362:
      return e.jsx(V3, {});
    case 363:
      return e.jsx(rp, { initialRuleWarn: !0 });
    case 364:
      return e.jsx(rp, { initialPushRejected: !0 });
    case 365:
      return e.jsx(Q3, {});
    case 466:
      return e.jsx(K3, {});
    case 467:
      return e.jsx(J3, {});
    case 491:
      return e.jsx(dp, { mirror: "none" });
    case 492:
      return e.jsx(dp, { mirror: "android" });
    case 493:
      return e.jsx(dp, { mirror: "ios" });
    case 495:
      return e.jsx(ld, { mode: "busy" });
    case 497:
      return e.jsx(ld, { mode: "disk" });
    case 498:
      return e.jsx(ld, { mode: "muted" });
    case 499:
      return e.jsx(ld, { mode: "muted-disk" });
    case 500:
      return e.jsx(ld, { mode: "combo-android" });
    case 501:
      return e.jsx(ld, { mode: "combo-ios" });
    case 531:
      return e.jsx(cp, { mode: "overflow" });
    case 535:
      return e.jsx(op, { mode: "sent" });
    case 536:
      return e.jsx(op, { mode: "failed" });
    case 537:
      return e.jsx(op, { mode: "incoming" });
    default:
      return e.jsx(FormNotice, { children: "이 화면은 준비 중이에요." });
  }
}
const X3 = [
  ["검토", "변경 파일 2개 · +38 −12", "변경된 코드 줄과 테스트 결과를 확인해요."],
  ["파일", "검색 색인 파일 4개", "프로젝트 파일을 열고 내용을 읽어요."],
  ["터미널", "최근 명령 3개 · 통과 2 · 실패 1", "실행한 명령과 종료 코드를 봐요."],
  ["브라우저", "로컬 화면 연결됨", "웹 화면을 열고 동작을 확인해요."],
  ["별도 질문", "대화를 나누지 않고 질문", "현재 작업을 건드리지 않고 짧게 물어요."],
  ["백그라운드 작업", "실행 중 1개 · 대기 1개", "오래 걸리는 작업을 따로 지켜봐요."],
];
const hy = [
  {
    id: "fix-mobile",
    name: "고치고 휴대폰에서 확인하기",
    custom: !0,
    finish: "PR",
    model: "자동",
    effort: "보통",
    running: 2,
    stages: [
      { title: "원인 찾기", owner: "자동", check: "재현 경로 정리" },
      { title: "고치기", owner: "Codex · 깊게", check: "변경 범위 최소화" },
      { title: "테스트", owner: "자동", check: "실패하면 고치기로 돌아가요" },
      { title: "휴대폰에서 확인", owner: "자동", check: "사진을 남겨요" },
      { title: "머지", owner: "내가 정해요", check: "직접 확인 뒤 승인" },
    ],
  },
  {
    id: "base-dev",
    name: "기본 개발",
    custom: !1,
    finish: "PR",
    model: "자동",
    effort: "보통",
    running: 0,
    stages: [
      { title: "설계 확인", owner: "자동", check: "규칙 대조" },
      { title: "구현", owner: "자동", check: "변경 저장" },
      { title: "단위 확인", owner: "자동", check: "통과" },
      { title: "화면 확인", owner: "자동", check: "주요 흐름" },
      { title: "리뷰", owner: "자동", check: "지적 없음" },
      { title: "정리", owner: "자동", check: "임시 파일 제거" },
      { title: "머지", owner: "내가 정해요", check: "최종 확인" },
    ],
  },
  {
    id: "bug-fix",
    name: "버그 고치기",
    custom: !1,
    finish: "PR",
    model: "자동",
    effort: "보통",
    running: 0,
    stages: [
      { title: "재현", owner: "자동", check: "원인 확인" },
      { title: "실패 테스트", owner: "자동", check: "재현 확인" },
      { title: "수정", owner: "자동", check: "최소 변경" },
      { title: "재검증", owner: "자동", check: "통과" },
      { title: "보고", owner: "내가 정해요", check: "결과 공유" },
    ],
  },
  {
    id: "refactor",
    name: "코드 정리",
    custom: !1,
    finish: "PR",
    model: "자동",
    effort: "보통",
    running: 0,
    stages: [
      { title: "범위 파악", owner: "자동", check: "대상 목록" },
      { title: "안전 확인", owner: "자동", check: "기존 통과" },
      { title: "정리 적용", owner: "자동", check: "동작 유지" },
      { title: "재검사", owner: "자동", check: "통과" },
      { title: "리뷰", owner: "내가 정해요", check: "차이 확인" },
    ],
  },
  {
    id: "research",
    name: "조사해서 보고서로",
    custom: !1,
    finish: "검토 요청",
    model: "자동",
    effort: "깊게",
    running: 0,
    stages: [
      { title: "질문 정리", owner: "자동", check: "핵심 항목" },
      { title: "자료 확인", owner: "자동", check: "근거 수집" },
      { title: "비교 정리", owner: "자동", check: "표로 요약" },
      { title: "보고", owner: "내가 정해요", check: "문서 검토" },
    ],
  },
  {
    id: "docs",
    name: "문서 쓰기",
    custom: !1,
    finish: "검토 요청",
    model: "자동",
    effort: "보통",
    running: 0,
    stages: [
      { title: "개요", owner: "자동", check: "독자 기준" },
      { title: "초안", owner: "자동", check: "짧은 문장" },
      { title: "검토", owner: "자동", check: "사실 대조" },
      { title: "저장", owner: "내가 정해요", check: "최종 승인" },
    ],
  },
  {
    id: "split-run",
    name: "나눠서 한꺼번에",
    custom: !1,
    finish: "PR",
    model: "자동",
    effort: "보통",
    running: 0,
    stages: [
      { title: "작업 나누기", owner: "자동", check: "겹침 없음" },
      { title: "기기 배정", owner: "자동", check: "상태 확인" },
      { title: "병렬 진행", owner: "자동", check: "중간 보고" },
      { title: "결과 모으기", owner: "자동", check: "충돌 확인" },
      { title: "통합 검사", owner: "자동", check: "통과" },
      { title: "마무리", owner: "내가 정해요", check: "승인" },
    ],
  },
  {
    id: "survey-split",
    name: "조사한 뒤 나눠 하기",
    custom: !1,
    finish: "PR",
    model: "자동",
    effort: "깊게",
    running: 0,
    stages: [
      { title: "먼저 조사", owner: "자동", check: "영향 범위" },
      { title: "나눔 계획", owner: "자동", check: "승인 대기" },
      { title: "병렬 구현", owner: "자동", check: "완료 확인" },
      { title: "통합", owner: "자동", check: "병합" },
      { title: "검증", owner: "자동", check: "통과" },
      { title: "보고", owner: "내가 정해요", check: "마무리" },
    ],
  },
];
const xy = [
  {
    id: "morning",
    name: "아침 요약",
    day: "25",
    when: "매일 오전 9:00",
    time: "09:00",
    timezone: "Asia/Seoul",
    timezoneRule: "local",
    actor: "PM",
    what: "PM에게 말 보내기",
    prompt: "어제 끝난 일과 오늘 먼저 볼 일을 요약해 줘.",
    paused: !1,
    skipNext: !1,
    quiet: "22:00–07:00",
    missed: "켜지면 한 번만",
    overlap: "줄 세우기",
    queued: 0,
    runs: [["오늘 09:00 (한국 시간(서울))", "1분 12초", "완료"]],
    skipped: [],
    precheck: "git status --short",
    trigger: "정해진 시각에",
    watch: "",
  },
  {
    id: "remind",
    name: "재촉 메일",
    day: "25",
    when: "평일 10:00",
    time: "10:00",
    timezone: "Asia/Seoul",
    timezoneRule: "legacy",
    actor: "입금 봇",
    what: "봇의 워크플로",
    prompt: "미입금 거래처 목록을 정리해 보내기 전 초안을 만들어 줘.",
    paused: !1,
    skipNext: !1,
    quiet: "22:00–07:00",
    missed: "켜지면 한 번만",
    overlap: "줄 세우기",
    queued: 1,
    runs: [
      ["오늘 10:00 (한국 시간(서울))", "1분 2초", "완료"],
      ["어제 10:00 (한국 시간(서울))", "58초", "완료"],
    ],
    skipped: [["어제 14:00", "앞의 일이 아직 실행 중이었어요"]],
    precheck: "git diff --quiet",
    trigger: "정해진 시각에",
    watch: "",
  },
  {
    id: "pr-reply",
    name: "PR에 의견이 오면 고치기",
    day: "26",
    when: "의견이 오면",
    time: "",
    timezone: "Asia/Seoul",
    timezoneRule: "legacy",
    actor: "운동 기록 앱",
    what: "새 대화로",
    prompt: "남겨진 리뷰 의견을 읽고 수정 초안을 준비해 줘.",
    paused: !1,
    skipNext: !1,
    quiet: "꺼짐",
    missed: "건너뛰기",
    overlap: "줄 세우기",
    queued: 0,
    runs: [["24일 17:40", "2분 5초", "완료"]],
    skipped: [],
    precheck: "npm test -- --run",
    trigger: "PR이 열리거나 머지되면",
    watch: "운동 기록 앱",
  },
  {
    id: "issue-reply",
    name: "신청 글이 오면 답하기",
    day: "27",
    when: "이슈가 열리면",
    time: "",
    timezone: "Asia/Seoul",
    timezoneRule: "legacy",
    actor: "자료 정리 봇",
    what: "이슈 분류",
    prompt: "새로 올라온 신청 글을 읽고 빠진 항목을 안내할 초안을 써 줘.",
    paused: !0,
    skipNext: !1,
    quiet: "22:00–07:00",
    missed: "켜지면 한 번만",
    overlap: "이번 것 건너뛰기",
    queued: 0,
    runs: [["23일 11:20", "44초", "완료"]],
    skipped: [],
    precheck: "",
    trigger: "이슈가 열리면",
    watch: "신청 게시판",
  },
  {
    id: "weekly-clean",
    name: "주간 정리",
    day: "21",
    when: "매주 월요일 09:30",
    time: "09:30",
    timezone: "Asia/Seoul",
    timezoneRule: "local",
    actor: "PM",
    what: "새 대화로",
    prompt: "오래 열린 작업 폴더와 남은 할 일을 정리해 줘.",
    paused: !1,
    skipNext: !1,
    quiet: "23:00–08:00",
    missed: "켜지면 한 번만",
    overlap: "줄 세우기",
    queued: 0,
    runs: [["22일 09:30 (한국 시간(서울))", "1분 28초", "완료"]],
    skipped: [],
    precheck: "",
    trigger: "정해진 시각에",
    watch: "",
  },
];
const um = [
  {
    id: "p-morning",
    name: "아침 요약",
    when: "매일 09:00",
    what: "PM에게 말 보내기",
    prompt: "오늘 우선 할 일을 3줄로 정리해 줘.",
  },
  {
    id: "p-pr",
    name: "PR 의견 반영하기",
    when: "의견이 오면",
    what: "새 대화로",
    prompt: "리뷰 의견을 확인하고 고칠 내용을 정리해 줘.",
  },
  {
    id: "p-issue",
    name: "이슈 분류하기",
    when: "이슈가 열리면",
    what: "이슈 분류",
    prompt: "새 이슈의 종류와 급한 정도를 나눠 줘.",
  },
  {
    id: "p-worktree",
    name: "안 쓰는 작업 폴더 알리기",
    when: "월요일",
    what: "새 대화로",
    prompt: "7일 넘게 쉬고 있는 작업 폴더를 알려 줘.",
  },
];
const jy = [
  {
    id: "fix-check",
    name: "고치고 확인하기",
    scope: "모든 AI",
    auto: !0,
    helped: "16/18 도움 됨",
    whenText: "버그를 고칠 때 써요.",
    stepsText: "먼저 실패하는 테스트를 쓰고, 고친 뒤 다시 실행해요.",
    version: "버전 2",
  },
  {
    id: "remind-mail",
    name: "재촉 메일 쓰기",
    scope: "입금 봇",
    auto: !0,
    helped: "9/10 도움 됨",
    whenText: "입금 기한이 지난 거래처에 안내할 때 써요.",
    stepsText: "금액과 날짜를 대조하고, 보내기 전에 초안을 먼저 보여 줘요.",
    version: "버전 1",
  },
];
const $3 = [
  {
    id: "deck",
    name: "발표 자료 만들기",
    scope: "모든 AI",
    whenText: "발표 순서를 잡을 때 써요.",
    stepsText: "핵심 메시지, 근거, 결론 순으로 나눕니다.",
  },
  {
    id: "minutes",
    name: "회의록 적기",
    scope: "모든 AI",
    whenText: "회의 내용을 정리할 때 써요.",
    stepsText: "결정 사항, 담당자, 기한만 짧게 뽑아 적습니다.",
  },
];
const _3 = [
  { id: "tf-fix", name: "고치고 확인하기", kind: "스킬", detail: "모든 AI", installed: !0 },
  { id: "tf-doc", name: "문서 찾기", kind: "MCP", detail: "Claude, Antigravity", installed: !1 },
  { id: "tf-pr", name: "PR 살펴보기", kind: "하위 에이전트", detail: "리뷰 보조", installed: !1 },
  { id: "tf-mail", name: "재촉 메일 쓰기", kind: "스킬", detail: "입금 봇", installed: !0 },
  { id: "tf-issue", name: "이슈 분류 도구", kind: "MCP", detail: "Codex, Claude", installed: !1 },
];
const ew = [
  {
    id: "c1",
    cmd: "./gradlew test",
    time: "14:20",
    code: "0",
    status: "통과",
    output: "테스트 18개 통과 · 소요 12초",
  },
  {
    id: "c2",
    cmd: "git status",
    time: "14:12",
    code: "0",
    status: "통과",
    output: "수정한 파일 2개 · 스테이징 없음",
  },
  {
    id: "c3",
    cmd: "./gradlew test",
    time: "13:58",
    code: "1",
    status: "실패",
    output: "결제 검증 테스트 1건 실패 · 예상 200, 실제 422",
  },
];
const tw = [
  ["21", "월"],
  ["22", "화"],
  ["23", "수"],
  ["24", "목"],
  ["25", "금"],
  ["26", "토"],
  ["27", "일"],
];
function zm({ workflow: l, onSaveOne: i, onApplyAll: r, onBack: c }) {
  const [u, d] = React.useState(l.model || "자동"),
    [h, x] = React.useState(l.effort || "보통"),
    [j, p] = React.useState(""),
    y = () => {
      i(u, h), p("이 워크플로에만 " + u + " · " + h + " 설정을 저장했어요.");
    },
    g = () => {
      r(u, h), p("전체 워크플로 8개에 " + u + " · " + h + " 설정을 똑같이 적용했어요.");
    },
    S = () => {
      d("자동"),
        x("보통"),
        i("자동", "보통"),
        p("이 워크플로의 모델 설정을 기본값으로 되돌렸어요.");
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "이 워크플로의 기본 모델",
        hint: "단계에서 따로 정한 것이 먼저예요.",
        children: [
          e.jsx(FormSelect, {
            label: "모델",
            value: u,
            options: ["자동", "Opus", "Codex", "Sonnet"],
            onChange: d,
          }),
          e.jsx(FormSelect, {
            label: "생각하는 정도",
            value: h,
            options: ["빠르게", "보통", "깊게"],
            onChange: x,
          }),
          e.jsxs(FormItem, {
            title: "현재 적용 대상",
            sub: l.name,
            children: [l.model, " · ", l.effort],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { className: "primary", onClick: y, children: "저장" }),
              e.jsx(NaraControls.Button, { onClick: g, children: "모두 똑같이" }),
              e.jsx(NaraControls.Button, { onClick: S, children: "초기화" }),
              c && e.jsx(NaraControls.Button, { onClick: c, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      j && e.jsx(FormNotice, { children: j }),
    ],
  });
}
function dC({
  workflow: l,
  onCopy: i,
  onDelete: r,
  onOpenYaml: c,
  onOpenModel: u,
  onBack: d,
  onUpdate: h,
}) {
  const [x, j] = React.useState(""),
    [p, y] = React.useState(!1),
    [g, S] = React.useState(!1),
    [v, k] = React.useState(""),
    [A, z] = React.useState(
      "name: " +
        l.name +
        `
stages:
` +
        l.stages
          .map((D) => "  - " + D.title)
          .join(`
`),
    ),
    [w, N] = React.useState("");
  if (v === "model")
    return e.jsx(zm, {
      workflow: l,
      onSaveOne: (D, Z) => {
        h && h({ ...l, model: D, effort: Z });
      },
      onApplyAll: (D, Z) => {
        h && h({ ...l, model: D, effort: Z });
      },
      onBack: () => k(""),
    });
  if (v === "yaml")
    return e.jsxs(e.Fragment, {
      children: [
        e.jsxs(FormSection, {
          title: "YAML 보기와 고치기",
          hint: l.name,
          children: [
            e.jsx(FormInput, { label: "YAML 원문", value: A, onChange: z, multiline: !0 }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, { onClick: () => k(""), children: "돌아가기" }),
                e.jsx(NaraControls.Button, {
                  className: "primary",
                  onClick: () => {
                    if (!A.includes("name:") || !A.includes("stages:")) {
                      N("YAML에 name:과 stages: 항목이 모두 있어야 해요.");
                      return;
                    }
                    N("YAML 변경을 저장했어요."), k("");
                  },
                  children: "YAML 저장",
                }),
              ],
            }),
          ],
        }),
        w && e.jsx(FormNotice, { children: w }),
      ],
    });
  const T = () => {
    const D =
      "이름: " +
      l.name +
      `
끝내는 방식: ` +
      l.finish +
      `
단계 수: ` +
      l.stages.length;
    j(D), N("내보내기 미리보기를 만들었어요.");
  };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "이 워크플로",
        hint: g ? "삭제된 항목이에요." : l.name,
        children: [
          e.jsx(FormItem, {
            title: "복사",
            sub: "같은 단계를 가진 새 사본을 만들어요.",
            disabled: g,
            onClick: () => {
              i(), N("복사본을 만들었어요.");
            },
          }),
          e.jsx(FormItem, { title: "내보내기", sub: "설정 내용을 글로 미리 봐요.", onClick: T }),
          e.jsx(FormItem, {
            title: "YAML 보기와 고치기",
            sub: "원문을 직접 확인하고 고쳐요.",
            disabled: g,
            onClick: () => (c ? c() : k("yaml")),
          }),
          e.jsx(FormItem, {
            title: "이 워크플로의 기본 모델",
            sub: l.model + " · " + l.effort,
            disabled: g,
            onClick: () => (u ? u() : k("model")),
          }),
          e.jsxs(FormItem, { title: "지금 이 순서로 진행 중인 일", children: [l.running, "개"] }),
        ],
      }),
      x &&
        e.jsx(FormSection, { title: "내보내기 미리보기", children: e.jsx("pre", { children: x }) }),
      e.jsx(FormSection, {
        title: "삭제",
        children: g
          ? e.jsxs(FormNotice, {
              children: ["목록에서 삭제했어요. 진행 중인 일 ", l.running, "개는 그대로 이어져요."],
            })
          : p
            ? e.jsxs(e.Fragment, {
                children: [
                  e.jsxs(FormNotice, {
                    children: [
                      "진행 중인 일 ",
                      l.running,
                      "개는 계속 실행돼요. 목록에서만 빠져요.",
                    ],
                  }),
                  e.jsxs(FormActions, {
                    children: [
                      e.jsx(NaraControls.Button, { onClick: () => y(!1), children: "취소" }),
                      e.jsx(NaraControls.Button, {
                        className: "primary",
                        onClick: () => {
                          r(),
                            y(!1),
                            S(!0),
                            N(
                              "목록에서 삭제했어요. 진행 중인 일 " +
                                l.running +
                                "개는 그대로 이어져요.",
                            );
                        },
                        children: "삭제 확인",
                      }),
                    ],
                  }),
                ],
              })
            : e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, { onClick: () => y(!0), children: "삭제" }),
                  d && e.jsx(NaraControls.Button, { onClick: d, children: "돌아가기" }),
                ],
              }),
      }),
      w && !g && e.jsx(FormNotice, { children: w }),
    ],
  });
}
function uC({ workflows: l, onCreate: i, onBack: r }) {
  const [c, u] = React.useState("초안 만들기"),
    [d, h] = React.useState(""),
    [x, j] = React.useState(""),
    [p, y] = React.useState(l[0].name),
    [g, S] = React.useState("deploy-check.yaml"),
    [v, k] = React.useState(`name: custom-flow
stages:
  - 원인 찾기
  - 수정
  - 확인`),
    [A, z] = React.useState(""),
    [w, N] = React.useState(""),
    T = () => {
      if (!x.trim()) {
        N("원하는 작업 순서를 한 줄 이상 적어 주세요.");
        return;
      }
      const W = d.trim() || x.trim().slice(0, 12),
        q = [
          { title: "자료 확인", owner: "자동", check: x.trim().slice(0, 18) },
          { title: "작업 실행", owner: "자동", check: "중간 결과 저장" },
          { title: "확인", owner: "내가 정해요", check: "최종 승인" },
        ];
      i({
        id: "new-" + W,
        name: W,
        custom: !0,
        finish: "PR",
        model: "자동",
        effort: "보통",
        running: 0,
        stages: q,
      }),
        z("초안 생성 완료 · " + W + " · 3단계"),
        N("새 워크플로 초안을 목록에 추가했어요.");
    },
    D = () => {
      const W = l.find((oe) => oe.name === p) || l[0],
        q = d.trim() || W.name + " 복사본";
      i({ ...W, id: "clone-" + q, name: q, custom: !0, running: 0 }),
        z("복제 완료 · " + q + " · " + W.stages.length + "단계"),
        N("기존 워크플로를 복제했어요.");
    },
    Z = () => {
      z("가져오기 미리보기 · " + g + " · 3단계 확인됨"),
        N("파일 내용을 확인했어요. 목록에 추가하려면 저장하세요.");
    },
    H = () => {
      const W = d.trim() || g.replace(".yaml", "");
      i({
        id: "file-" + W,
        name: W,
        custom: !0,
        finish: "PR",
        model: "자동",
        effort: "보통",
        running: 0,
        stages: [
          { title: "준비", owner: "자동", check: "환경 확인" },
          { title: "실행", owner: "자동", check: "결과 기록" },
          { title: "검증", owner: "내가 정해요", check: "완료 확인" },
        ],
      }),
        z("파일 추가 완료 · " + W + " · 3단계"),
        N("가져온 워크플로를 저장했어요.");
    },
    U = () => {
      if (!v.includes("name:") || !v.includes("stages:")) {
        N("YAML에 name:과 stages: 항목이 모두 있어야 해요.");
        return;
      }
      const W = d.trim() || "직접 만든 흐름";
      i({
        id: "yaml-" + W,
        name: W,
        custom: !0,
        finish: "PR",
        model: "자동",
        effort: "보통",
        running: 0,
        stages: [
          { title: "원인 찾기", owner: "자동", check: "원인 요약" },
          { title: "수정", owner: "자동", check: "코드 변경" },
          { title: "확인", owner: "내가 정해요", check: "검증" },
        ],
      }),
        z("YAML 저장 완료 · " + W + " · 검사 통과"),
        N("문법 검사를 통과해 워크플로를 만들었어요.");
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormSection, {
        title: "어떤 순서로 할까요?",
        children: e.jsx("div", {
          className: "bar",
          children: ["초안 만들기", "기존 워크플로 복제하기", "파일에서 가져오기", "YAML"].map(
            (W) =>
              e.jsx(
                NaraControls.Button,
                {
                  "aria-pressed": c === W,
                  onClick: () => {
                    u(W), N("");
                  },
                  children: W,
                },
                W,
              ),
          ),
        }),
      }),
      e.jsxs(FormSection, {
        title: c,
        children: [
          e.jsx(FormInput, { label: "워크플로 이름", value: d, onChange: h }),
          c === "초안 만들기" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "원하는 순서", value: x, onChange: j, multiline: !0 }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      className: "primary",
                      onClick: T,
                      children: "초안 생성하기",
                    }),
                    r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
                  ],
                }),
              ],
            }),
          c === "기존 워크플로 복제하기" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormSelect, {
                  label: "복제할 워크플로",
                  value: p,
                  options: l.map((W) => W.name),
                  onChange: y,
                }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      className: "primary",
                      onClick: D,
                      children: "복제해서 만들기",
                    }),
                    r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
                  ],
                }),
              ],
            }),
          c === "파일에서 가져오기" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormSelect, {
                  label: "예시 파일",
                  value: g,
                  options: ["deploy-check.yaml", "release-qa.yaml"],
                  onChange: S,
                }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, { onClick: Z, children: "파일 미리보기" }),
                    e.jsx(NaraControls.Button, {
                      className: "primary",
                      onClick: H,
                      children: "가져오기 저장",
                    }),
                    r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
                  ],
                }),
              ],
            }),
          c === "YAML" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "YAML 원문", value: v, onChange: k, multiline: !0 }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      className: "primary",
                      onClick: U,
                      children: "검사하고 저장",
                    }),
                    r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
                  ],
                }),
              ],
            }),
        ],
      }),
      A && e.jsx(FormNotice, { children: A }),
      w && e.jsx(FormNotice, { children: w }),
    ],
  });
}
function hC({ workflow: l, onUpdate: i, onApplyAllModels: r, onCopy: c, onDelete: u, onBack: d }) {
  const [h, x] = React.useState("stages"),
    [j, p] = React.useState(null),
    [y, g] = React.useState(""),
    [S, v] = React.useState("자동"),
    [k, A] = React.useState(""),
    [z, w] = React.useState(!1),
    [N, T] = React.useState(""),
    [D, Z] = React.useState("자동"),
    [H, U] = React.useState(
      "name: " +
        l.name +
        `
stages:
` +
        l.stages
          .map((Q) => "  - " + Q.title)
          .join(`
`),
    ),
    [W, q] = React.useState("이 순서로 실행할 수 있어요"),
    [oe, J] = React.useState("");
  if (h === "model")
    return e.jsx(zm, {
      workflow: l,
      onSaveOne: (Q, ee) => i({ ...l, model: Q, effort: ee }),
      onApplyAll: (Q, ee) => (r ? r(Q, ee) : i({ ...l, model: Q, effort: ee })),
      onBack: () => x("stages"),
    });
  if (h === "more")
    return e.jsx(dC, {
      workflow: l,
      onCopy: c,
      onDelete: u,
      onOpenYaml: () => x("yaml"),
      onOpenModel: () => x("model"),
      onBack: () => x("stages"),
    });
  const se = (Q) => {
      const ee = l.stages[Q];
      p(Q), g(ee.title), v(ee.owner), A(ee.check);
    },
    X = () => {
      if (!y.trim()) {
        J("단계 이름을 입력해 주세요.");
        return;
      }
      const Q = l.stages.map((ee, ce) =>
        ce === j ? { title: y.trim(), owner: S, check: k.trim() || "결과 확인" } : ee,
      );
      i({ ...l, stages: Q }), p(null), J("단계를 수정했어요.");
    },
    F = () => {
      if (!N.trim()) {
        J("추가할 단계 이름을 입력해 주세요.");
        return;
      }
      i({ ...l, stages: [...l.stages, { title: N.trim(), owner: D, check: "확인 완료" }] }),
        T(""),
        w(!1),
        J("새 단계를 추가했어요.");
    },
    de = () => {
      J("연습 실행 완료 · " + l.stages.length + "단계 통과 · 실제 변경 없음");
    },
    B = () => {
      q("저장하기 전에 검사했어요. 이 순서로 실행할 수 있어요."), J("워크플로를 저장했어요.");
    },
    Y = () => {
      if (!H.includes("name:") || !H.includes("stages:")) {
        J("YAML 문법 오류를 먼저 고쳐 주세요.");
        return;
      }
      J("YAML 변경을 저장했어요."), x("stages");
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: l.name,
        hint: "단계를 누르면 누가 할지, 무엇을 볼지 바꿀 수 있어요.",
        children: [
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsxs(NaraControls.Button, {
                "aria-pressed": h === "stages",
                onClick: () => x("stages"),
                children: ["단계 ", l.stages.length],
              }),
              e.jsx(NaraControls.Button, {
                "aria-pressed": h === "yaml",
                onClick: () => x("yaml"),
                children: "YAML",
              }),
              e.jsx(NaraControls.Button, { onClick: () => w(!z), children: "단계 넣기" }),
            ],
          }),
          h === "stages" &&
            l.stages.map((Q, ee) =>
              e.jsx(
                FormItem,
                { title: Q.title, sub: Q.owner + " · " + Q.check, onClick: () => se(ee) },
                Q.title + ee,
              ),
            ),
          h === "yaml" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "YAML 원문", value: H, onChange: U, multiline: !0 }),
                e.jsx(FormActions, {
                  children: e.jsx(NaraControls.Button, {
                    className: "primary",
                    onClick: Y,
                    children: "YAML 저장",
                  }),
                }),
              ],
            }),
        ],
      }),
      z &&
        e.jsxs(FormSection, {
          title: "새 단계 넣기",
          children: [
            e.jsx(FormInput, { label: "새 단계 이름", value: N, onChange: T }),
            e.jsx(FormSelect, {
              label: "담당",
              value: D,
              options: ["자동", "Codex · 깊게", "Claude", "내가 정해요"],
              onChange: Z,
            }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, { onClick: () => w(!1), children: "취소" }),
                e.jsx(NaraControls.Button, { className: "primary", onClick: F, children: "단계 추가" }),
              ],
            }),
          ],
        }),
      j !== null &&
        e.jsxs(FormSection, {
          title: "단계 고치기",
          children: [
            e.jsx(FormInput, { label: "단계 이름", value: y, onChange: g }),
            e.jsx(FormSelect, {
              label: "담당",
              value: S,
              options: ["자동", "Codex · 깊게", "Claude", "내가 정해요"],
              onChange: v,
            }),
            e.jsx(FormInput, { label: "확인 기준", value: k, onChange: A }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, { onClick: () => p(null), children: "취소" }),
                e.jsx(NaraControls.Button, { className: "primary", onClick: X, children: "단계 저장" }),
              ],
            }),
          ],
        }),
      e.jsxs(FormSection, {
        title: "실행 설정",
        children: [
          e.jsx(FormSelect, {
            label: "끝내는 방식",
            value: l.finish,
            options: ["PR", "브랜치 저장", "검토 요청"],
            onChange: (Q) => i({ ...l, finish: Q }),
          }),
          e.jsx(FormItem, {
            title: "이 워크플로의 기본 모델",
            sub: l.model + " · " + l.effort,
            onClick: () => x("model"),
          }),
          e.jsx(FormItem, {
            title: "더 관리하기",
            sub: "복사 · 내보내기 · 삭제",
            onClick: () => x("more"),
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { className: "primary", onClick: B, children: "저장" }),
              e.jsx(NaraControls.Button, { onClick: de, children: "연습으로 실행하기" }),
              d && e.jsx(NaraControls.Button, { onClick: d, children: "목록으로" }),
            ],
          }),
        ],
      }),
      e.jsx(FormNotice, { children: oe || W }),
    ],
  });
}
function xC({ workflows: l, setWorkflows: i, onBack: r }) {
  const [c, u] = React.useState("list"),
    [d, h] = React.useState(null),
    x = l.find((y) => y.id === d) || l[0];
  if (c === "create")
    return e.jsx(uC, {
      workflows: l,
      onCreate: (y) => {
        i((g) => [y, ...g]), h(y.id), u("list");
      },
      onBack: () => u("list"),
    });
  if (c === "detail" && x)
    return e.jsx(hC, {
      workflow: x,
      onUpdate: (y) => i((g) => g.map((S) => (S.id === y.id ? y : S))),
      onApplyAllModels: (y, g) => i((S) => S.map((v) => ({ ...v, model: y, effort: g }))),
      onCopy: () => {
        i((y) => [
          {
            ...x,
            id: x.id + "-copy-" + y.length,
            name: x.name + " 복사본",
            custom: !0,
            running: 0,
          },
          ...y,
        ]);
      },
      onDelete: () => {
        i((y) => y.filter((g) => g.id !== x.id)), u("list");
      },
      onBack: () => u("list"),
    });
  const j = l.filter((y) => y.custom),
    p = l.filter((y) => !y.custom);
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "내가 만든 것",
        children: [
          j.map((y) =>
            e.jsx(
              FormItem,
              {
                title: y.name,
                sub: y.stages.length + "단계",
                onClick: () => {
                  h(y.id), u("detail");
                },
              },
              y.id,
            ),
          ),
          !j.length &&
            e.jsx(FormItem, {
              title: "만든 워크플로가 없어요",
              sub: "새로 만들거나 기본 제공을 복제하세요.",
            }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => u("create"),
                children: "워크플로 만들기",
              }),
              r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "처음부터 있는 것",
        children: p.map((y) =>
          e.jsx(
            FormItem,
            {
              title: y.name,
              sub: y.stages.length + "단계",
              onClick: () => {
                h(y.id), u("detail");
              },
            },
            y.id,
          ),
        ),
      }),
    ],
  });
}
function jC({ schedule: l, onApply: i, onBack: r }) {
  const [c, u] = React.useState(l.trigger || "정해진 시각에"),
    [d, h] = React.useState("평일"),
    [x, j] = React.useState(l.time || "10:00"),
    [g, S] = React.useState(l.watch || ""),
    [v, k] = React.useState(""),
    A = [
      "PR이 열리거나 머지되면",
      "이슈가 열리면",
      "밖에서 신호가 오면",
      "저장소나 파일이 바뀌면",
    ].includes(c),
    z = () => {
      if (A && !g.trim()) {
        k("지켜볼 곳을 입력해 주세요.");
        return;
      }
      const w = c === "정해진 시각에" ? d + " " + x : A ? c + " · " + g.trim() : c;
      i(c, w, g.trim()), k("실행 조건 적용됨 · " + w);
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "언제 할까요?",
        hint: "정해진 시각이나 사건을 고를 수 있어요.",
        children: [
          e.jsx(FormSelect, {
            label: "실행 조건",
            value: c,
            options: [
              "정해진 시각에",
              "직접",
              "대화가 끝나거나 실패하면",
              "PR이 열리거나 머지되면",
              "이슈가 열리면",
              "밖에서 신호가 오면",
              "저장소나 파일이 바뀌면",
            ],
            onChange: (w) => {
              u(w), k("");
            },
          }),
          c === "정해진 시각에" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormSelect, {
                  label: "반복 주기",
                  value: d,
                  options: ["매일", "평일", "매주 월요일"],
                  onChange: h,
                }),
                e.jsx(FormInput, { label: "시각", value: x, onChange: j }),
                e.jsx(FormItem, {
                  title: "시간대 기준",
                  sub: `${naraZoneLabel(l.timezone || "Asia/Seoul")} (${naraCanonicalZone(l.timezone || "Asia/Seoul")}) · 상세 화면의 시간대 칸에서 변경해요.`,
                }),
              ],
            }),
          A &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "지켜볼 곳", value: g, onChange: S }),
                c === "밖에서 신호가 오면" &&
                  e.jsx(FormNotice, { children: "신호를 받을 주소는 저장한 뒤 따로 발급돼요." }),
              ],
            }),
          c === "직접" && e.jsx(FormNotice, { children: "누를 때만 실행돼요." }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { className: "primary", onClick: z, children: "적용하기" }),
              r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      v && e.jsx(FormNotice, { children: v }),
    ],
  });
}
function pC({ schedule: l, onApply: i, onBack: r }) {
  const [c, u] = React.useState(l.what || "새 대화로"),
    [d, h] = React.useState("운동 기록 앱"),
    [x, j] = React.useState("입금 봇"),
    [p, y] = React.useState("고치고 휴대폰에서 확인하기"),
    [g, S] = React.useState(l.prompt || ""),
    [v, k] = React.useState(""),
    A = () => {
      const z =
        c === "봇의 워크플로"
          ? x + " · " + p
          : c === "새 대화로"
            ? d + " 새 대화"
            : c === "PM에게 말 보내기"
              ? "PM 전달"
              : d + " 이슈 분류";
      i(c, z, g), k("실행 행동 설정됨 · " + z);
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "무엇을 할까요?",
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["새 대화로", "PM에게 말 보내기", "이슈 분류", "봇의 워크플로"].map((z) =>
              e.jsx(NaraControls.Button, { "aria-pressed": c === z, onClick: () => u(z), children: z }, z),
            ),
          }),
          (c === "새 대화로" || c === "이슈 분류") &&
            e.jsx(FormSelect, {
              label: "대상 프로젝트",
              value: d,
              options: ["운동 기록 앱", "정산 도우미", "없음"],
              onChange: h,
            }),
          c === "봇의 워크플로" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormSelect, {
                  label: "담당 봇",
                  value: x,
                  options: ["입금 봇", "자료 정리 봇", "리뷰 봇"],
                  onChange: j,
                }),
                e.jsx(FormSelect, {
                  label: "실행할 워크플로",
                  value: p,
                  options: ["고치고 휴대폰에서 확인하기", "기본 개발", "버그 고치기"],
                  onChange: y,
                }),
              ],
            }),
          e.jsx(FormInput, { label: "전달할 내용", value: g, onChange: S, multiline: !0 }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { className: "primary", onClick: A, children: "이걸로 하기" }),
              r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      v && e.jsx(FormNotice, { children: v }),
    ],
  });
}
function mC({ schedule: l, onSave: i, onBack: r }) {
  const [c, u] = React.useState(l.precheck || "git diff --quiet"),
    [d, h] = React.useState("통과 · 오늘 10:00"),
    [x, j] = React.useState(""),
    p = () => {
      if (!c.trim()) {
        h("실패 · 명령이 비어 있어요"), j("검사할 명령을 입력해 주세요.");
        return;
      }
      if (c.includes("fail") || c.includes("exit 1")) {
        h("실패 · 종료 코드 1 · 예약을 건너뛰어요"),
          j("검사에서 실패해 다음 예약을 멈추도록 확인했어요.");
        return;
      }
      h("통과 · 종료 코드 0 · 예약을 실행할 수 있어요"), j("사전 검사를 통과했어요.");
    },
    y = () => {
      if (!c.trim()) {
        j("저장할 명령을 입력해 주세요.");
        return;
      }
      i(c.trim()), j("실행 전 검사 명령을 저장했어요.");
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "실행 전 검사",
        hint: "실패하면 이번 예약을 건너뛰어요.",
        children: [
          e.jsx(FormInput, { label: "명령", value: c, onChange: u }),
          e.jsx(FormItem, { title: "마지막 결과", children: d }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { onClick: p, children: "검사해 보기" }),
              e.jsx(NaraControls.Button, { className: "primary", onClick: y, children: "저장" }),
              r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      x && e.jsx(FormNotice, { children: x }),
    ],
  });
}
function bC({ schedule: l, onCopy: i, onDelete: r, onBack: c }) {
  const [u, d] = React.useState(""),
    [h, x] = React.useState(!1),
    [j, p] = React.useState(!1),
    [y, g] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: l.name,
        hint: j ? "삭제된 항목이에요." : "이 예약에만 적용돼요.",
        children: [
          e.jsx(FormItem, {
            title: "복사",
            sub: "꺼진 상태로 사본을 만들어요.",
            disabled: j,
            onClick: () => {
              i(), g("예약 복사본을 꺼진 상태로 추가했어요.");
            },
          }),
          e.jsx(FormItem, {
            title: "내보내기",
            sub: "설정을 글로 미리 봐요.",
            onClick: () => {
              d(
                "이름: " +
                  l.name +
                  `
언제: ` +
                  l.when +
                  `
무엇을: ` +
                  l.what,
              ),
                g("내보내기 미리보기를 만들었어요.");
            },
          }),
        ],
      }),
      u &&
        e.jsx(FormSection, { title: "내보내기 미리보기", children: e.jsx("pre", { children: u }) }),
      e.jsx(FormSection, {
        title: "삭제",
        children: j
          ? e.jsx(FormNotice, { children: "예약을 삭제했어요. 지난 기록은 남아요." })
          : h
            ? e.jsxs(e.Fragment, {
                children: [
                  e.jsx(FormNotice, { children: "실행한 대화 기록은 남고 예약만 지워져요." }),
                  e.jsxs(FormActions, {
                    children: [
                      e.jsx(NaraControls.Button, { onClick: () => x(!1), children: "취소" }),
                      e.jsx(NaraControls.Button, {
                        className: "primary",
                        onClick: () => {
                          r(), x(!1), p(!0), g("예약을 삭제했어요. 지난 기록은 남아요.");
                        },
                        children: "삭제 확인",
                      }),
                    ],
                  }),
                ],
              })
            : e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, { onClick: () => x(!0), children: "삭제" }),
                  c && e.jsx(NaraControls.Button, { onClick: c, children: "돌아가기" }),
                ],
              }),
      }),
      y && !j && e.jsx(FormNotice, { children: y }),
    ],
  });
}
function gC({ onAddMany: l, onBack: i }) {
  const [r, c] = React.useState(["p-morning"]),
    [u, d] = React.useState(""),
    h = (j) => {
      c((p) => (p.includes(j) ? p.filter((y) => y !== j) : [...p, j]));
    },
    x = () => {
      if (!r.length) {
        d("넣을 자동화를 하나 이상 골라 주세요.");
        return;
      }
      const j = um.filter((p) => r.includes(p.id));
      l(j), d(j.map((p) => p.name).join(", ") + " 항목을 꺼진 상태로 추가했어요.");
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "추천 자동화",
        hint: "넣어도 켜기 전에는 돌지 않아요.",
        children: [
          um.map((j) => {
            const p = r.includes(j.id);
            return e.jsx(
              FormItem,
              {
                title: j.name,
                sub: j.when,
                onClick: () => h(j.id),
                children: p ? "선택됨" : "선택 안 함",
              },
              j.id,
            );
          }),
          e.jsxs(FormItem, { title: "고른 개수", children: [r.length, "개 선택됨"] }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                className: "primary",
                disabled: !r.length,
                onClick: x,
                children: "고른 것 넣기",
              }),
              i && e.jsx(NaraControls.Button, { onClick: i, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      u && e.jsx(FormNotice, { children: u }),
    ],
  });
}
function fC({ onCreate: l, onBack: i }) {
  const [r, c] = React.useState("말로 만들기"),
    [u, d] = React.useState(""),
    [h, x] = React.useState(""),
    [j, p] = React.useState("매일 오전 9:00"),
    [y, g] = React.useState("새 대화로"),
    [S, v] = React.useState(""),
    [k, A] = React.useState("morning-brief.json"),
    [z, w] = React.useState(""),
    [N, T] = React.useState(""),
    [D, Z] = React.useState(""),
    [tz, setTz] = React.useState(() => naraDeviceZone());
  const isTime = !j.includes("의견");
  const modeFromWhen = (wv) =>
    wv.includes("평일") ? "weekday" : wv.includes("월요일") ? "weeklyMon" : "daily";
  const timeFromWhen = (wv) => {
    const m = String(wv).match(/(\d{1,2}:\d{2})/);
    return m ? m[1] : "09:00";
  };
  const pv = isTime
    ? naraNextRunsV2(
        { mode: modeFromWhen(j), time: timeFromWhen(j), timezone: tz, timezoneRule: "local" },
        Date.now(),
      )
    : { error: "", runs: [] };
  const H = () => {
    if (!u.trim()) {
      Z("언제 무엇을 할지 먼저 적어 주세요.");
      return;
    }
    const J = u.includes("PR")
      ? "PR 의견이 오면"
      : u.includes("월")
        ? "매주 월요일 09:00"
        : u.includes("매일")
          ? "매일 09:00"
          : "평일 09:00";
    x(u.trim().slice(0, 14)), p(J), v(u.trim()), Z("아래 칸을 채웠어요. 확인한 뒤 저장하세요.");
  };
  const U = (J) => {
    x(J.name),
      p(J.when),
      g(J.what),
      v(J.prompt),
      Z("틀 내용을 채웠어요. 저장하면 꺼진 상태로 추가돼요.");
  };
  const W = () => {
    T("파일 확인 완료 · " + k + " · 매일 09:00"),
      x("아침 브리핑"),
      p("매일 09:00"),
      v("오늘 일정을 간단히 정리해 줘."),
      Z("넣기 전에 내용을 먼저 보여 줘요.");
  };
  const q = () => {
    if (!z.trim()) {
      Z("확인할 주소를 입력해 주세요.");
      return;
    }
    T("링크 미리보기 완료 · " + z.trim()),
      x("가져온 자동화"),
      p("평일 09:00"),
      v("링크에서 불러온 예약 예시예요."),
      Z("넣기 전에 내용을 먼저 확인했어요.");
  };
  const oe = () => {
    if (!h.trim()) {
      Z("예약 이름을 입력해 주세요.");
      return;
    }
    if (isTime && !naraZoneValid(tz)) {
      Z("알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.");
      return;
    }
    l({
      id: "sc-" + h.trim(),
      name: h.trim(),
      day: "26",
      when: j,
      time: isTime ? timeFromWhen(j) : "",
      timezone: naraCanonicalZone(tz),
      timezoneRule: "local",
      actor: "PM",
      what: y,
      prompt: S.trim() || h.trim(),
      paused: !0,
      skipNext: !1,
      quiet: "22:00–07:00",
      missed: "켜지면 한 번만",
      overlap: "줄 세우기",
      queued: 0,
      runs: [],
      skipped: [],
      precheck: "",
      trigger: isTime ? "정해진 시각에" : "PR이 열리거나 머지되면",
      watch: "",
    }),
      Z("예약을 꺼진 상태로 저장했어요 · " + h.trim() + (isTime ? " · " + naraZoneLabel(tz) : ""));
  };
  const dstNote = isTime ? naraZoneDstNote(tz) : "";
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "예약 만들기",
        hint: "목표 시안(#4398 A) · 새 예약은 기기 시간대를 기본 제안하며 한국어 설정만으로 지역을 강제하지 않아요.",
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["말로 만들기", "자주 쓰는 틀", "파일", "링크"].map((J) =>
              e.jsx(NaraControls.Button, { "aria-pressed": r === J, onClick: () => c(J), children: J }, J),
            ),
          }),
          r === "말로 만들기" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "언제 무엇을 할까요?", value: u, onChange: d }),
                e.jsx(FormActions, {
                  children: e.jsx(NaraControls.Button, { onClick: H, children: "칸 채우기" }),
                }),
              ],
            }),
          r === "자주 쓰는 틀" &&
            um
              .slice(0, 2)
              .map((J) =>
                e.jsx(FormItem, { title: J.name, sub: J.when, onClick: () => U(J) }, J.id),
              ),
          r === "파일" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormSelect, {
                  label: "가져올 파일",
                  value: k,
                  options: ["morning-brief.json", "pr-check.json"],
                  onChange: A,
                }),
                e.jsx(FormActions, {
                  children: e.jsx(NaraControls.Button, { onClick: W, children: "파일 미리보기" }),
                }),
              ],
            }),
          r === "링크" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormInput, { label: "링크 주소", value: z, onChange: w }),
                e.jsx(FormActions, {
                  children: e.jsx(NaraControls.Button, { onClick: q, children: "미리보기" }),
                }),
              ],
            }),
        ],
      }),
      N && e.jsx(FormNotice, { children: N }),
      e.jsxs(FormSection, {
        title: "직접 정하기",
        hint: isTime
          ? "새 예약은 지역 시간대 규칙으로 저장돼요 · 서버 값 " + naraCanonicalZone(tz)
          : "조건: PR에 새 의견이 달리면 실행",
        children: [
          e.jsx(FormInput, { label: "이름", value: h, onChange: x }),
          e.jsx(FormSelect, {
            label: "언제",
            value: j,
            options: [
              "매일 오전 9:00",
              "평일 09:00",
              "매일 09:00",
              "매주 월요일 09:00",
              "PR 의견이 오면",
            ],
            onChange: p,
          }),
          isTime &&
            e.jsx(FormSelect, {
              label: "시간대",
              value: tz,
              options: naraZoneOpts(tz),
              onChange: (val) => {
                setTz(val), Z("");
              },
            }),
          isTime &&
            e.jsx(FormItem, {
              title: "계산 기준",
              sub: `${naraZoneLabel(tz)} (${naraCanonicalZone(tz)}) · 지역 시간대 · 다른 지역 기기에서도 이 지역 시각 기준이에요.`,
            }),
          dstNote && e.jsx(FormNotice, { children: dstNote }),
          e.jsx(FormSelect, {
            label: "무엇을",
            value: y,
            options: ["새 대화로", "PM에게 말 보내기", "이슈 분류", "봇의 워크플로"],
            onChange: g,
          }),
          e.jsx(FormInput, { label: "할 말", value: S, onChange: v, multiline: !0 }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { className: "primary", onClick: oe, children: "저장" }),
              i && e.jsx(NaraControls.Button, { onClick: i, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      isTime &&
        e.jsxs(FormSection, {
          title: "다음 3회 미리보기",
          children: [
            pv.error
              ? e.jsx(FormNotice, { children: pv.error })
              : pv.runs.map((rn, idx) => e.jsx(FormItem, { title: `${idx + 1}회`, sub: rn }, rn)),
          ],
        }),
      D && e.jsx(FormNotice, { children: D }),
    ],
  });
}
function yC({ schedule: l, onUpdate: i, onCopy: r, onDelete: c, onBack: u }) {
  const [d, h] = React.useState("detail"),
    [x, j] = React.useState(l.name),
    [p, y] = React.useState(l.prompt),
    [g, S] = React.useState(""),
    [tz, setTz] = React.useState(() => naraCanonicalZone(l.timezone || "Asia/Seoul")),
    [rule, setRule] = React.useState(l.timezoneRule === "local" ? "local" : "legacy");
  if (d === "when")
    return e.jsx(jC, {
      schedule: l,
      onApply: (T, D, Z) => {
        const m = String(D || "").match(/(\d{1,2}:\d{2})/);
        i({
          ...l,
          trigger: T,
          when: D,
          watch: Z,
          time: T === "정해진 시각에" ? (m ? m[1] : l.time || "09:00") : "",
        }),
          h("detail"),
          S("실행 조건을 바꿨어요.");
      },
      onBack: () => h("detail"),
    });
  if (d === "do")
    return e.jsx(pC, {
      schedule: l,
      onApply: (T, D, Z) => {
        i({ ...l, what: T, actor: D, prompt: Z }), y(Z), h("detail"), S("실행 행동을 바꿨어요.");
      },
      onBack: () => h("detail"),
    });
  if (d === "pre")
    return e.jsx(mC, {
      schedule: l,
      onSave: (T) => {
        i({ ...l, precheck: T }), h("detail"), S("실행 전 검사를 저장했어요.");
      },
      onBack: () => h("detail"),
    });
  if (d === "more")
    return e.jsx(bC, { schedule: l, onCopy: r, onDelete: c, onBack: () => h("detail") });
  const isTime = l.trigger === "정해진 시각에";
  const v = () => {
    const T = !l.paused;
    i({ ...l, paused: T }), S(T ? "이 일정을 일시정지했어요." : "이 일정을 다시 켰어요.");
  };
  const k = () => {
    i({ ...l, skipNext: !0 }), S("다음 1회 실행만 쉬어요.");
  };
  const A = () => {
    i({ ...l, runs: [["방금", "12초", "완료"], ...l.runs] }),
      S("지금 실행 예시 완료 · 최근 기록에 추가했어요.");
  };
  const z = () => {
    S("연습 실행 완료 · 보낼 메일 2건 미리보기 · 실제 전송 없음");
  };
  const w = () => {
    i({ ...l, queued: 0 }), S("기다리는 실행을 취소했어요.");
  };
  const N = () => {
    if (!x.trim()) {
      S("이름을 입력해 주세요.");
      return;
    }
    if (isTime && !naraZoneValid(tz)) {
      S("알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.");
      return;
    }
    i({
      ...l,
      name: x.trim(),
      prompt: p,
      ...(isTime ? { timezone: naraCanonicalZone(tz), timezoneRule: rule } : {}),
    }),
      S("이 일정의 내용을 저장했어요.");
  };
  const toggleRule = () => {
    const next = rule === "legacy" ? "local" : "legacy";
    setRule(next),
      i({ ...l, timezoneRule: next }),
      S(
        next === "local"
          ? "지역 시간대 규칙으로 전환했어요. 원문과 실행 이력을 유지하고 다음 실행을 현재 시각 이후로 맞췄어요(놓친 실행 재실행 없음)."
          : "기존 규칙으로 되돌렸어요. 원문과 실행 이력을 유지하고 다음 실행을 현재 시각 이후로 맞췄어요(놓친 실행 재실행 없음).",
      );
  };
  const modeFromWhen = (wv) =>
    String(wv || "").includes("평일")
      ? "weekday"
      : String(wv || "").includes("월요일")
        ? "weeklyMon"
        : "daily";
  const timeFromWhen = (wv) => {
    const m = String(wv || "").match(/(\d{1,2}:\d{2})/);
    return m ? m[1] : l.time || "09:00";
  };
  const pv = isTime
    ? naraNextRunsV2(
        {
          mode: modeFromWhen(l.when),
          time: timeFromWhen(l.when),
          timezone: tz,
          timezoneRule: rule,
        },
        Date.now(),
      )
    : { error: "", runs: [] };
  const dstNote = isTime && rule === "local" ? naraZoneDstNote(tz) : "";
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: l.name,
        hint: "목표 시안(#4398 A) · 이 일정에서만 켜거나 멈출 수 있어요.",
        children: [
          e.jsx(FormItem, {
            title: l.paused ? "일시정지됨" : l.skipNext ? "다음 1회 쉬기 예약됨" : "예약 실행 켜짐",
            sub: l.paused ? "다시 켜면 다음 시각부터 돌아요." : "멈춰도 진행 중인 작업은 이어져요.",
          }),
          isTime &&
            e.jsx(FormItem, {
              title: "기준 시간대",
              sub: `${l.when} · ${naraZoneLabel(tz)} (${naraCanonicalZone(tz)}) · ${naraRuleLabel(rule)}`,
            }),
          isTime &&
            e.jsx(FormNotice, {
              children:
                naraCanonicalZone(tz) === "Asia/Seoul"
                  ? "다른 지역의 컴퓨터·브라우저에서도 한국 시간(서울) 기준으로 실행돼요."
                  : "다른 지역의 컴퓨터·브라우저에서도 선택한 지역 시각 기준으로 실행돼요.",
            }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: v,
                children: l.paused ? "다시 켜기" : "일시정지",
              }),
              e.jsx(NaraControls.Button, { onClick: k, children: "한 번 쉬기" }),
              e.jsx(NaraControls.Button, { onClick: () => h("more"), children: "더 관리하기" }),
              u && e.jsx(NaraControls.Button, { onClick: u, children: "목록으로" }),
            ],
          }),
        ],
      }),
      isTime &&
        e.jsxs(FormSection, {
          title: "시간대 계산 규칙",
          hint: "기존 예약의 원문·실행 이력·커서는 자동 변경하지 않아요.",
          children: [
            e.jsx(FormSelect, {
              label: "시간대",
              value: tz,
              options: naraZoneOpts(tz),
              onChange: (val) => {
                setTz(val), S("시간대 미리보기가 바뀌었어요. 아래 저장을 눌러 적용하세요.");
              },
            }),
            e.jsx(FormItem, {
              title: "현재 규칙",
              sub:
                rule === "legacy"
                  ? "기존 규칙 (원문·이력·커서 보존 중)"
                  : "지역 시간대 (공통 지역 시각 사용 중)",
            }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  onClick: toggleRule,
                  children: rule === "legacy" ? "지역 시간대로 전환" : "기존 규칙으로 되돌리기",
                }),
              ],
            }),
            dstNote && e.jsx(FormNotice, { children: dstNote }),
          ],
        }),
      isTime &&
        e.jsxs(FormSection, {
          title: "다음 3회 미리보기",
          children: [
            pv.error
              ? e.jsx(FormNotice, { children: pv.error })
              : pv.runs.map((rn, idx) => e.jsx(FormItem, { title: `${idx + 1}회`, sub: rn }, rn)),
          ],
        }),
      e.jsxs(FormSection, {
        title: "규칙",
        children: [
          e.jsx(FormItem, { title: "언제", sub: l.when, onClick: () => h("when") }),
          e.jsx(FormItem, {
            title: "무엇을",
            sub: l.actor + " · " + l.what,
            onClick: () => h("do"),
          }),
          e.jsx(FormItem, {
            title: "실행 전 검사",
            sub: l.precheck || "설정 없음",
            onClick: () => h("pre"),
          }),
          e.jsx(FormSelect, {
            label: "조용한 시간",
            value: l.quiet,
            options: ["꺼짐", "22:00–07:00", "23:00–08:00"],
            onChange: (T) => i({ ...l, quiet: T }),
          }),
          e.jsx(FormSelect, {
            label: "놓친 실행",
            value: l.missed,
            options: ["켜지면 한 번만", "건너뛰기", "모두 순서대로"],
            onChange: (T) => i({ ...l, missed: T }),
          }),
          e.jsx(FormSelect, {
            label: "겹치면",
            value: l.overlap,
            options: ["줄 세우기", "이번 것 건너뛰기", "앞의 일 멈추고 새로"],
            onChange: (T) => i({ ...l, overlap: T }),
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "실행과 기록",
        children: [
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { onClick: A, children: "지금 실행하기" }),
              e.jsx(NaraControls.Button, { onClick: z, children: "연습 실행" }),
              l.queued > 0 && e.jsx(NaraControls.Button, { onClick: w, children: "기다리는 실행 취소" }),
            ],
          }),
          e.jsxs(FormItem, { title: "기다리는 실행", children: [l.queued, "개"] }),
          l.runs.map(([T, D, Z], H) => e.jsx(FormItem, { title: T, sub: D, children: Z }, T + H)),
          l.skipped.map(([T, D], Z) =>
            e.jsx(FormItem, { title: "건너뛴 실행 · " + T, sub: D }, T + Z),
          ),
        ],
      }),
      e.jsxs(FormSection, {
        title: "내용 고치기",
        children: [
          e.jsx(FormInput, { label: "이름", value: x, onChange: j }),
          e.jsx(FormInput, { label: "할 말", value: p, onChange: y, multiline: !0 }),
          e.jsxs(FormActions, {
            children: [e.jsx(NaraControls.Button, { className: "primary", onClick: N, children: "저장" })],
          }),
        ],
      }),
      g && e.jsx(FormNotice, { children: g }),
    ],
  });
}
function vC({ schedules: l, setSchedules: i, onBack: r }) {
  const [c, u] = React.useState("목록"),
    [d, h] = React.useState("25"),
    [x, j] = React.useState("list"),
    [p, y] = React.useState(null),
    g = l.find((v) => v.id === p) || l[0];
  if (x === "create")
    return e.jsx(fC, {
      onCreate: (v) => {
        i((k) => [v, ...k]), y(v.id), j("detail");
      },
      onBack: () => j("list"),
    });
  if (x === "pack")
    return e.jsx(gC, {
      onAddMany: (v) => {
        const k = v.map((A) => {
          const ev = A.when.includes("오면") || A.when.includes("열리면");
          return {
            id: A.id + "-added",
            name: A.name,
            day: "25",
            when: A.when,
            time: ev ? "" : "09:00",
            timezone: naraDeviceZone(),
            timezoneRule: "local",
            actor: "PM",
            what: A.what,
            prompt: A.prompt,
            paused: !0,
            skipNext: !1,
            quiet: "22:00–07:00",
            missed: "켜지면 한 번만",
            overlap: "줄 세우기",
            queued: 0,
            runs: [],
            skipped: [],
            precheck: "",
            trigger: ev ? A.when : "정해진 시각에",
            watch: "",
          };
        });
        i((A) => [...k, ...A]), j("list");
      },
      onBack: () => j("list"),
    });
  if (x === "detail" && g)
    return e.jsx(yC, {
      schedule: g,
      onUpdate: (v) => i((k) => k.map((A) => (A.id === v.id ? v : A))),
      onCopy: () =>
        i((v) => [
          {
            ...g,
            id: g.id + "-copy",
            name: g.name + " 복사본",
            paused: !0,
            runs: [],
            skipped: [],
            queued: 0,
          },
          ...v,
        ]),
      onDelete: () => {
        i((v) => v.filter((k) => k.id !== g.id)), j("list");
      },
      onBack: () => j("list"),
    });
  const S = c === "주간" ? l.filter((v) => v.day === d) : l;
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "예약과 자동화",
        hint: "목표 시안(#4398 A) · 매일 오전 9:00 · 한국 시간(서울) 예시 기준. 각 일정의 상세 화면에서만 켜거나 멈출 수 있어요.",
        children: [
          e.jsx(FormNotice, {
            children:
              "다른 지역의 컴퓨터·브라우저에서도 직접 고른 한국 시간(서울) 오전 9:00 기준으로 실행돼요. 기존 미전환 예약은 기존 규칙을 유지해요.",
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsxs(NaraControls.Button, {
                "aria-pressed": c === "목록",
                onClick: () => u("목록"),
                children: ["모두 ", l.length],
              }),
              e.jsx(NaraControls.Button, {
                "aria-pressed": c === "주간",
                onClick: () => u("주간"),
                children: "주간 보기",
              }),
            ],
          }),
          c === "주간" &&
            e.jsx("div", {
              className: "bar",
              children: tw.map(([v, k]) =>
                e.jsxs(
                  NaraControls.Button,
                  { "aria-pressed": d === v, onClick: () => h(v), children: [k, " ", v] },
                  v,
                ),
              ),
            }),
          S.map((v) =>
            e.jsx(
              FormItem,
              {
                title: v.name,
                sub:
                  v.trigger === "정해진 시각에"
                    ? `${v.when} · ${naraZoneLabel(v.timezone || "Asia/Seoul")} · ${naraRuleLabel(v.timezoneRule || "legacy")} · ${v.actor}`
                    : `${v.when} · ${v.actor}`,
                onClick: () => {
                  y(v.id), j("detail");
                },
                children: v.paused ? "일시정지" : "켜짐",
              },
              v.id,
            ),
          ),
          !S.length &&
            e.jsx(FormItem, {
              title: "이 날짜에 예정된 일이 없어요",
              sub: "다른 날짜나 모두 보기를 선택하세요.",
            }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => j("create"),
                children: "예약 만들기",
              }),
              e.jsx(NaraControls.Button, { onClick: () => j("pack"), children: "추천 자동화 넣기" }),
              r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
            ],
          }),
        ],
      }),
    ],
  });
}
function IC({ onCreate: l, onBack: i }) {
  const [r, c] = React.useState(""),
    [u, d] = React.useState(""),
    [h, x] = React.useState(null),
    [j, p] = React.useState(""),
    y = () => {
      if (!u.trim()) {
        p("자주 하는 일을 한 줄 이상 적어 주세요.");
        return;
      }
      const S = r.trim() || u.trim().slice(0, 12);
      x({
        name: S,
        whenText: u.trim(),
        stepsText: "먼저 필요한 자료를 모으고, 결과를 정리해 확인받아요.",
      }),
        p("스킬 초안을 만들었어요. 확인한 뒤 저장하세요.");
    },
    g = () => {
      h &&
        (l({
          id: "sk-" + h.name,
          name: h.name,
          scope: "모든 AI",
          auto: !0,
          helped: "새 스킬",
          whenText: h.whenText,
          stepsText: h.stepsText,
          version: "버전 1",
        }),
        p("새 스킬을 저장했어요 · " + h.name));
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "스킬 만들기",
        children: [
          e.jsx(FormInput, { label: "스킬 이름", value: r, onChange: c }),
          e.jsx(FormInput, { label: "자주 하는 일", value: u, onChange: d, multiline: !0 }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { className: "primary", onClick: y, children: "초안 만들기" }),
              i && e.jsx(NaraControls.Button, { onClick: i, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      h &&
        e.jsxs(FormSection, {
          title: "만든 초안",
          children: [
            e.jsx(FormItem, { title: "이름", sub: h.name }),
            e.jsx(FormItem, { title: "언제 쓰나요", sub: h.whenText }),
            e.jsx(FormItem, { title: "순서", sub: h.stepsText }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: g,
                children: "스킬 저장",
              }),
            }),
          ],
        }),
      j && e.jsx(FormNotice, { children: j }),
    ],
  });
}
function CC({ onApply: l, onBack: i }) {
  const [r, c] = React.useState("3번"),
    [u, d] = React.useState("10개"),
    [h, x] = React.useState([
      ["지금", "7/10", ""],
      ["1번째", "8/10", "나아짐"],
      ["2번째", "8/10", "그대로"],
      ["3번째", "6/10", "버림"],
    ]),
    [j, p] = React.useState(""),
    y = () => {
      const S = u === "5개" ? 5 : 10,
        v = Number(r.replace("번", "")),
        k = S === 5 ? 3 : 7,
        A = [["지금", k + "/" + S, ""]];
      for (let z = 1; z <= v; z += 1)
        z === 1
          ? A.push(["1번째", k + 1 + "/" + S, "나아짐"])
          : z === 2
            ? A.push(["2번째", k + 1 + "/" + S, "그대로"])
            : A.push(["3번째", k - 1 + "/" + S, "버림"]);
      x(A), p("테스트를 다시 마쳤어요. 가장 나은 결과를 고르세요.");
    },
    g = () => {
      const S = h.find((k) => k[2] === "나아짐"),
        v = S ? S[1] : h[0][1];
      l && l("버전 3 (개선본)"), p("개선한 버전을 적용했어요 · 점수 " + v + " · 버전 3");
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "스킬 개선 테스트",
        hint: "같은 문제를 다시 풀어 보고, 나아진 것만 남겨요.",
        children: [
          e.jsx(FormSelect, {
            label: "몇 번 고쳐 볼까요",
            value: r,
            options: ["1번", "2번", "3번"],
            onChange: c,
          }),
          e.jsx(FormSelect, {
            label: "테스트 문제",
            value: u,
            options: ["5개", "10개"],
            onChange: d,
          }),
          e.jsxs("table", {
            role: "grid",
            children: [
              e.jsx("thead", {
                children: e.jsxs("tr", {
                  children: [
                    e.jsx("th", { children: "버전" }),
                    e.jsx("th", { children: "맞은 답" }),
                    e.jsx("th", { children: "결과" }),
                  ],
                }),
              }),
              e.jsx("tbody", {
                children: h.map(([S, v, k]) =>
                  e.jsxs(
                    "tr",
                    {
                      children: [
                        e.jsx("td", { children: S }),
                        e.jsx("td", { children: v }),
                        e.jsx("td", { children: k || "-" }),
                      ],
                    },
                    S,
                  ),
                ),
              }),
            ],
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { onClick: y, children: "테스트하기" }),
              e.jsx(NaraControls.Button, { className: "primary", onClick: g, children: "개선한 버전 쓰기" }),
              i && e.jsx(NaraControls.Button, { onClick: i, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      j && e.jsx(FormNotice, { children: j }),
    ],
  });
}
function SC({ skill: l, onUpdate: i, onBack: r }) {
  const [c, u] = React.useState(!1),
    [d, h] = React.useState(!1),
    [x, j] = React.useState(l.whenText),
    [p, y] = React.useState(l.stepsText),
    [g, S] = React.useState("");
  if (d)
    return e.jsx(CC, {
      onApply: (A) => {
        i({ ...l, version: A, helped: "17/18 도움 됨" }), h(!1), S(A + " 으로 적용했어요.");
      },
      onBack: () => h(!1),
    });
  const v = () => {
      i({ ...l, whenText: x.trim() || l.whenText, stepsText: p.trim() || l.stepsText }),
        u(!1),
        S("설명을 저장했어요.");
    },
    k = () => {
      i({ ...l, helped: "17/18 도움 됨" }), S("가져온 기록으로 다시 평가했어요 · 17/18 도움 됨");
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: l.name,
        children: [
          e.jsx(FormItem, { title: "언제 쓰나요", sub: l.whenText }),
          e.jsx(FormItem, { title: "순서", sub: l.stepsText }),
          e.jsx(FormItem, { title: "도움 된 일", sub: "지난 30일", children: l.helped }),
          e.jsx(FormItem, {
            title: "자동으로 적용하기",
            sub: l.auto ? "켜짐" : "꺼짐",
            onClick: () => {
              i({ ...l, auto: !l.auto }), S(l.auto ? "자동 적용을 껐어요." : "자동 적용을 켰어요.");
            },
            children: l.auto ? "켜짐" : "꺼짐",
          }),
          e.jsx(FormSelect, {
            label: "버전 고정",
            value: l.version,
            options:
              l.version === "버전 3 (개선본)"
                ? ["버전 3 (개선본)", "버전 2", "버전 1", "자동 갱신"]
                : ["버전 2", "버전 1", "자동 갱신"],
            onChange: (A) => {
              i({ ...l, version: A }), S("버전을 " + A + "로 고정했어요.");
            },
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, { onClick: () => u(!c), children: "직접 고치기" }),
              e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: () => h(!0),
                children: "스킬 개선 테스트",
              }),
              e.jsx(NaraControls.Button, { onClick: k, children: "새 모델로 다시 평가하기" }),
              r && e.jsx(NaraControls.Button, { onClick: r, children: "목록으로" }),
            ],
          }),
        ],
      }),
      c &&
        e.jsxs(FormSection, {
          title: "직접 고치기",
          children: [
            e.jsx(FormInput, { label: "언제 쓰나요", value: x, onChange: j, multiline: !0 }),
            e.jsx(FormInput, { label: "순서", value: p, onChange: y, multiline: !0 }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, { onClick: () => u(!1), children: "취소" }),
                e.jsx(NaraControls.Button, { className: "primary", onClick: v, children: "설명 저장" }),
              ],
            }),
          ],
        }),
      g && e.jsx(FormNotice, { children: g }),
    ],
  });
}
function kC({ onBack: l }) {
  const [i, r] = React.useState(!1),
    [c, u] = React.useState(!1),
    [d, h] = React.useState(""),
    x = () => {
      r(!0), h("Antigravity에 고치고 확인하기를 넣었어요. 빠진 스킬이 없어요.");
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "빠진 스킬 설치하기",
        hint: "맞추기 전에 바뀌는 줄을 보여 줘요.",
        children: [
          e.jsx(FormItem, { title: "Claude", sub: "고치고 확인하기 · 설치됨" }),
          e.jsx(FormItem, {
            title: "Antigravity",
            sub: i ? "고치고 확인하기 · 설치됨" : "고치고 확인하기 · 넣을 수 있어요",
          }),
          e.jsx(FormItem, { title: "Codex", sub: "이 버전에서는 쓸 수 없어요" }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                onClick: () => u(!c),
                children: c ? "바뀌는 줄 접기" : "바뀌는 줄 보기",
              }),
              e.jsx(NaraControls.Button, {
                className: "primary",
                disabled: i,
                onClick: x,
                children: i ? "설치 완료" : "넣기",
              }),
              e.jsx(NaraControls.Button, {
                onClick: () => h("상태를 다시 확인했어요."),
                children: "새로고침",
              }),
              l && e.jsx(NaraControls.Button, { onClick: l, children: "돌아가기" }),
            ],
          }),
        ],
      }),
      c &&
        e.jsx(FormSection, {
          title: "바뀌는 줄 미리보기",
          children: e.jsx("pre", {
            children: `+ 스킬: 고치고 확인하기
+ 적용 범위: Antigravity
+ 버전: 2`,
          }),
        }),
      e.jsx(FormNotice, { children: d || "다른 컴퓨터와 동기화는 이 버전에서 지원하지 않아요." }),
    ],
  });
}
function NC({ skills: l, setSkills: i, onBack: r }) {
  const [c, u] = React.useState("스킬"),
    [d, h] = React.useState("list"),
    [x, j] = React.useState(null),
    [v, k] = React.useState([]),
    [A, z] = React.useState(""),
    w = l.find((T) => T.id === x) || l[0];
  if (d === "detail" && w)
    return e.jsx(SC, {
      skill: w,
      onUpdate: (T) => i((D) => D.map((Z) => (Z.id === T.id ? T : Z))),
      onBack: () => h("list"),
    });
  if (d === "create")
    return e.jsx(IC, {
      onCreate: (T) => {
        i((D) => [T, ...D]), h("list"), z("새 스킬을 추가했어요 · " + T.name);
      },
      onBack: () => h("list"),
    });
  if (d === "sync") return e.jsx(kC, { onBack: () => h("list") });
  const N = (T) => {
    k((D) => [...D, T.id]),
      i((D) => [
        ...D,
        {
          id: T.id,
          name: T.name,
          scope: T.scope,
          auto: !0,
          helped: "새 스킬",
          whenText: T.whenText,
          stepsText: T.stepsText,
          version: "버전 1",
        },
      ]),
      z(T.name + " 스킬을 넣었어요.");
  };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "스킬",
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["스킬", "하위 에이전트", "명령", "쓰는 것"].map((T) =>
              e.jsx(NaraControls.Button, { "aria-pressed": c === T, onClick: () => u(T), children: T }, T),
            ),
          }),
          c === "스킬" &&
            l.map((T) =>
              e.jsx(
                FormItem,
                {
                  title: T.name,
                  sub: T.scope + " · " + T.helped,
                  onClick: () => {
                    j(T.id), h("detail");
                  },
                  children: T.auto ? "켜짐" : "꺼짐",
                },
                T.id,
              ),
            ),
          c === "하위 에이전트" &&
            e.jsx(FormItem, { title: "PR 살펴보기", sub: "리뷰 보조 · 필요할 때만 실행" }),
          c === "명령" &&
            e.jsx(FormItem, { title: "테스트 다시 실행", sub: "실패한 항목만 골라 확인" }),
          c === "쓰는 것" &&
            e.jsx(FormItem, { title: "문서 찾기 MCP", sub: "읽기 전용으로 연결됨" }),
        ],
      }),
      c === "스킬" &&
        e.jsxs(e.Fragment, {
          children: [
            e.jsxs(FormSection, {
              title: "맞추기와 설정",
              children: [
                e.jsx(FormItem, {
                  title: "도구마다 똑같이 맞추기",
                  sub: "Antigravity에 1개 모자라요",
                  onClick: () => h("sync"),
                }),
                e.jsx(SkillAccess.Row, {}),
                e.jsx(SkillEvaluation.Entry, {}),
                e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      className: "primary",
                      onClick: () => h("create"),
                      children: "스킬 만들기",
                    }),
                    r && e.jsx(NaraControls.Button, { onClick: r, children: "돌아가기" }),
                  ],
                }),
              ],
            }),
            e.jsx(FormSection, {
              title: "더 찾기",
              children: $3
                .filter((T) => !v.includes(T.id))
                .map((T) =>
                  e.jsx(
                    FormItem,
                    { title: T.name, sub: T.whenText, onClick: () => N(T), children: "넣기" },
                    T.id,
                  ),
                ),
            }),
          ],
        }),
      A && e.jsx(FormNotice, { children: A }),
    ],
  });
}
function wC({ onBack: l }) {
  const [i, r] = React.useState(""),
    [c, u] = React.useState("전체"),
    [d, h] = React.useState(_3),
    [x, j] = React.useState(""),
    p = d.filter(
      (g) =>
        (c === "전체" || g.kind === c) &&
        (g.name + " " + g.kind + " " + g.detail).toLowerCase().includes(i.trim().toLowerCase()),
    ),
    y = (g) => {
      h((S) =>
        S.map((v) =>
          v.id !== g
            ? v
            : (j(v.name + (v.installed ? " 도구를 뺐어요." : " 도구를 추가했어요.")),
              { ...v, installed: !v.installed }),
        ),
      );
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "도구 찾기",
        hint: "스킬, MCP, 하위 에이전트를 한 번에 찾아요.",
        children: [
          e.jsx(FormInput, { label: "도구 이름 검색", value: i, onChange: r }),
          e.jsx("div", {
            className: "bar",
            children: ["전체", "스킬", "MCP", "하위 에이전트"].map((g) =>
              e.jsx(NaraControls.Button, { "aria-pressed": c === g, onClick: () => u(g), children: g }, g),
            ),
          }),
          p.map((g) =>
            e.jsx(
              FormItem,
              {
                title: g.name,
                sub: g.kind + " · " + g.detail,
                onClick: () => y(g.id),
                children: g.installed ? "사용 중" : "추가 가능",
              },
              g.id,
            ),
          ),
          !p.length &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormNotice, { children: "일치하는 도구가 없어요." }),
                e.jsx(FormActions, {
                  children: e.jsx(NaraControls.Button, {
                    onClick: () => {
                      r(""), u("전체");
                    },
                    children: "검색 지우기",
                  }),
                }),
              ],
            }),
          l &&
            e.jsx(FormActions, { children: e.jsx(NaraControls.Button, { onClick: l, children: "돌아가기" }) }),
        ],
      }),
      x && e.jsx(FormNotice, { children: x }),
    ],
  });
}
function nw() {
  const [l, i] = React.useState("봇"),
    [r, c] = React.useState(!1),
    [u, d] = React.useState(!1),
    [h, x] = React.useState([
      ["“정렬”을 누름", "14:21 · 입금 봇"],
      ["표 도구를 엶", "14:20 · 입금 봇"],
    ]),
    [j, p] = React.useState(""),
    y = u
      ? [
          ["없음", "-"],
          ["늘봄", "21만"],
          ["새벽서점", "132만"],
        ]
      : [
          ["늘봄", "21만"],
          ["새벽서점", "132만"],
          ["없음", "-"],
        ],
    g = () => {
      const k = l === "봇" ? "나" : "봇";
      i(k),
        c(!1),
        x((A) => [[k === "나" ? "화면을 넘겨받음" : "봇에게 다시 맡김", "방금 · 나"], ...A]),
        p(k === "나" ? "내가 직접 화면을 다뤄요." : "입금 봇이 화면을 다시 다뤄요.");
    },
    S = () => {
      const k = !r;
      c(k),
        x((A) => [[k ? "바로 멈춤" : "다시 허용", "방금 · 나"], ...A]),
        p(k ? "봇 조작을 바로 멈췄어요." : "봇 조작을 다시 허용했어요.");
    },
    v = () => {
      d(!u), x((k) => [["금액순 정렬 바꿈", "방금 · " + (l === "나" ? "나" : "입금 봇")], ...k]);
    };
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "봇이 다루는 화면",
        hint: "누르고 적는 과정이 이 화면에 실시간으로 보여요.",
        children: [
          e.jsx(FormItem, {
            title: r
              ? "멈춤 · 조작 중단됨"
              : l === "나"
                ? "내가 직접 다루는 중"
                : "입금 봇이 표 도구를 다루고 있어요",
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                className: "primary",
                onClick: g,
                children: l === "나" ? "봇에게 돌려주기" : "넘겨받기",
              }),
              e.jsx(NaraControls.Button, { onClick: S, children: r ? "다시 허용" : "바로 멈추기" }),
              e.jsx(NaraControls.Button, { onClick: v, children: "정렬 바꾸기" }),
            ],
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "표 도구",
        children: e.jsxs("table", {
          role: "grid",
          children: [
            e.jsx("thead", {
              children: e.jsxs("tr", {
                children: [e.jsx("th", { children: "거래처" }), e.jsx("th", { children: "금액" })],
              }),
            }),
            e.jsx("tbody", {
              children: y.map(([k, A]) =>
                e.jsxs(
                  "tr",
                  { children: [e.jsx("td", { children: k }), e.jsx("td", { children: A })] },
                  k,
                ),
              ),
            }),
          ],
        }),
      }),
      e.jsx(FormSection, {
        title: "행동 기록",
        children: h.map(([k, A], z) => e.jsx(FormItem, { title: k, sub: A }, k + z)),
      }),
      j && e.jsx(FormNotice, { children: j }),
    ],
  });
}
function lw() {
  const [l, i] = React.useState("전체"),
    [r, c] = React.useState(null),
    u = ew.filter((d) => l === "전체" || d.status === l);
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "명령 기록",
        hint: "휴대폰에서는 보기만 해요.",
        children: [
          e.jsx(FormSelect, {
            label: "결과 거르기",
            value: l,
            options: ["전체", "통과", "실패"],
            onChange: i,
          }),
          u.map((d) =>
            e.jsx(
              FormItem,
              {
                title: d.cmd,
                sub: d.time + " · " + d.code + " · " + d.status,
                onClick: () => c(d),
              },
              d.id,
            ),
          ),
        ],
      }),
      r &&
        e.jsxs(FormSection, {
          title: "선택한 명령 결과",
          children: [
            e.jsx(FormItem, { title: r.cmd, sub: "종료 코드 " + r.code }),
            e.jsx(FormNotice, { children: r.output }),
          ],
        }),
    ],
  });
}
function iw({
  workflows: l,
  setWorkflows: i,
  schedules: r,
  setSchedules: c,
  skills: u,
  setSkills: d,
}) {
  const [h, x] = React.useState("hub"),
    [j, p] = React.useState(null);
  return h === "wf"
    ? e.jsx(xC, { workflows: l, setWorkflows: i, onBack: () => x("hub") })
    : h === "sc"
      ? e.jsx(vC, { schedules: r, setSchedules: c, onBack: () => x("hub") })
      : h === "skill"
        ? e.jsx(NC, { skills: u, setSkills: d, onBack: () => x("hub") })
        : h === "find"
          ? e.jsx(wC, { onBack: () => x("hub") })
          : e.jsxs(e.Fragment, {
              children: [
                e.jsxs(FormSection, {
                  title: "작업 도구",
                  hint: "필요한 도구를 골라 바로 열어요.",
                  children: [
                    e.jsx(FormItem, {
                      title: "워크플로",
                      sub: "일하는 순서를 정해요",
                      onClick: () => x("wf"),
                      children: l.length,
                    }),
                    e.jsx(FormItem, {
                      title: "예약과 자동화",
                      sub: "다음 09:00",
                      onClick: () => x("sc"),
                      children: r.length,
                    }),
                    e.jsx(FormItem, {
                      title: "스킬",
                      sub: "반복하는 일을 저장해요",
                      onClick: () => x("skill"),
                      children: u.length,
                    }),
                    e.jsx(FormItem, {
                      title: "함께 쓰는 도구 찾기",
                      sub: "스킬과 도구 찾기",
                      onClick: () => x("find"),
                    }),
                  ],
                }),
                e.jsx(FormSection, {
                  title: "현재 작업 패널 도구",
                  children: X3.map(([y, g, S]) =>
                    e.jsx(FormItem, { title: y, sub: g, onClick: () => p([y, S]) }, y),
                  ),
                }),
                e.jsxs(FormSection, {
                  title: "기타 도구",
                  children: [
                    e.jsx(FormItem, { title: "실행 화면", sub: "브라우저, 앱, 개발 서버" }),
                    e.jsx(FormItem, { title: "기기에서 확인하기", sub: "테스트 요청 1개" }),
                    e.jsx(FormItem, { title: "스튜디오", sub: "글과 영상을 틀로 만들어요" }),
                    e.jsx(FormItem, { title: "문제 기록", sub: "보는 중 2개" }),
                    e.jsx(FormItem, { title: "자동 개발", sub: "프로젝트마다 켜요" }),
                    e.jsx(FormItem, { title: "생각 정리", sub: "코드를 고치지 않는 대화와 메모" }),
                  ],
                }),
                j && e.jsx(FormNotice, { children: j[0] + " · " + j[1] }),
              ],
            });
}
function aw({ index: l }) {
  const [i, r] = React.useState(hy),
    [c, u] = React.useState(xy),
    [d, h] = React.useState(jy),
    x = (v) => r((k) => k.map((A) => (A.id === v.id ? v : A))),
    j = (v) => u((k) => k.map((A) => (A.id === v.id ? v : A))),
    p = (v) => h((k) => k.map((A) => (A.id === v.id ? v : A))),
    y = i.find((v) => v.id === "fix-mobile") || hy[0],
    g = c.find((v) => v.id === "remind") || xy[1],
    S = d.find((v) => v.id === "fix-check") || jy[0];
  return l === 58
    ? e.jsx(iw, {
        workflows: i,
        setWorkflows: r,
        schedules: c,
        setSchedules: u,
        skills: d,
        setSkills: h,
      })
    : l === 59
      ? e.jsx(xC, { workflows: i, setWorkflows: r })
      : l === 60
        ? e.jsx(uC, { workflows: i, onCreate: (v) => r((k) => [v, ...k]) })
        : l === 61
          ? e.jsx(hC, {
              workflow: y,
              onUpdate: x,
              onApplyAllModels: (v, k) => r((A) => A.map((z) => ({ ...z, model: v, effort: k }))),
              onCopy: () =>
                r((v) => [
                  ...v,
                  { ...y, id: "wf-copy-" + v.length, name: y.name + " 복사본", running: 0 },
                ]),
              onDelete: () => r((v) => v.filter((k) => k.id !== y.id)),
            })
          : l === 62
            ? e.jsx(dC, {
                workflow: y,
                onUpdate: x,
                onCopy: () =>
                  r((v) => [
                    ...v,
                    { ...y, id: "wf-copy-" + v.length, name: y.name + " 복사본", running: 0 },
                  ]),
                onDelete: () => r((v) => v.filter((k) => k.id !== y.id)),
              })
            : l === 64
              ? e.jsx(vC, { schedules: c, setSchedules: u })
              : l === 65
                ? e.jsx(fC, { onCreate: (v) => u((k) => [v, ...k]) })
                : l === 66
                  ? e.jsx(yC, {
                      schedule: g,
                      onUpdate: j,
                      onCopy: () =>
                        u((v) => [
                          ...v,
                          {
                            ...g,
                            id: "sc-copy-" + v.length,
                            name: g.name + " 복사본",
                            paused: !0,
                            runs: [],
                            skipped: [],
                            queued: 0,
                          },
                        ]),
                      onDelete: () => u((v) => v.filter((k) => k.id !== g.id)),
                    })
                  : l === 67
                    ? e.jsx(bC, {
                        schedule: g,
                        onCopy: () =>
                          u((v) => [
                            ...v,
                            {
                              ...g,
                              id: "sc-copy-" + v.length,
                              name: g.name + " 복사본",
                              paused: !0,
                              runs: [],
                              skipped: [],
                              queued: 0,
                            },
                          ]),
                        onDelete: () => u((v) => v.filter((k) => k.id !== g.id)),
                      })
                    : l === 68
                      ? e.jsx(NC, { skills: d, setSkills: h })
                      : l === 69
                        ? e.jsx(IC, { onCreate: (v) => h((k) => [v, ...k]) })
                        : l === 70
                          ? e.jsx(SC, { skill: S, onUpdate: p })
                          : l === 209
                            ? e.jsx(NaraFlows.Example, { flow: AgentSkills, initial: "scriptReview" })
                            : l === 210
                              ? e.jsx(CC, {})
                              : l === 217
                                ? e.jsx(wC, {})
                                : l === 218
                                  ? e.jsx(zm, {
                                      workflow: y,
                                      onSaveOne: (v, k) => x({ ...y, model: v, effort: k }),
                                      onApplyAll: (v, k) =>
                                        r((A) => A.map((z) => ({ ...z, model: v, effort: k }))),
                                    })
                                  : l === 220
                                    ? e.jsx(gC, {
                                        onAddMany: (v) =>
                                          u((k) => [
                                            ...v.map((A) => {
                                              const ev =
                                                A.when.includes("오면") ||
                                                A.when.includes("열리면");
                                              return {
                                                id: A.id + "-add",
                                                name: A.name,
                                                day: "25",
                                                when: A.when,
                                                time: ev ? "" : "09:00",
                                                timezone: naraDeviceZone(),
                                                timezoneRule: "local",
                                                actor: "PM",
                                                what: A.what,
                                                prompt: A.prompt,
                                                paused: !0,
                                                skipNext: !1,
                                                quiet: "22:00–07:00",
                                                missed: "켜지면 한 번만",
                                                overlap: "줄 세우기",
                                                queued: 0,
                                                runs: [],
                                                skipped: [],
                                                precheck: "",
                                                trigger: ev ? A.when : "정해진 시각에",
                                                watch: "",
                                              };
                                            }),
                                            ...k,
                                          ]),
                                      })
                                    : l === 221
                                      ? e.jsx(jC, {
                                          schedule: g,
                                          onApply: (v, k, A) =>
                                            j({ ...g, trigger: v, when: k, watch: A }),
                                        })
                                      : l === 222
                                        ? e.jsx(mC, {
                                            schedule: g,
                                            onSave: (v) => j({ ...g, precheck: v }),
                                          })
                                        : l === 223
                                          ? e.jsx(kC, {})
                                          : l === 224
                                            ? e.jsx(nw, {})
                                            : l === 225
                                              ? e.jsx(lw, {})
                                              : l === 293
                                                ? e.jsx(pC, {
                                                    schedule: g,
                                                    onApply: (v, k, A) =>
                                                      j({ ...g, what: v, actor: k, prompt: A }),
                                                  })
                                                : e.jsx(FormNotice, {
                                                    children: "선택한 도구 화면이 없어요.",
                                                  });
}
function rw() {
  const [l, i] = React.useState([
      { id: "workout", name: "운동 기록 앱", sub: "작업 2개가 진행 중", pinned: !0 },
      { id: "shop", name: "가게 정산", sub: "입금 봇이 기다려요", pinned: !1 },
      { id: "video", name: "마을 이야기 영상", sub: "어제 끝난 일 3개", pinned: !1 },
    ]),
    [r, c] = React.useState(""),
    [u, d] = React.useState(!1),
    h = l.filter((y) => y.pinned),
    x = l.filter((y) => !y.pinned);
  function j(y) {
    i((S) => S.map((v) => (v.id === y ? { ...v, pinned: !v.pinned } : v)));
    const g = l.find((S) => S.id === y);
    g && c(g.pinned ? `${g.name} 고정을 풀었어요.` : `${g.name}을 위에 고정했어요.`);
  }
  function p(y) {
    i((g) => {
      const S = g.findIndex((A) => A.id === y);
      if (S <= 0) return g;
      const v = g.slice(),
        k = v[S - 1];
      return ((v[S - 1] = v[S]), (v[S] = k), v);
    }),
      c("프로젝트 순서를 바꿨어요.");
  }
  return e.jsxs(e.Fragment, {
    children: [
      r && e.jsx(FormNotice, { children: r }),
      e.jsxs(FormSection, {
        title: "고정한 프로젝트",
        hint: "순서 버튼으로 위아래를 바꿀 수 있어요.",
        children: [
          h.length === 0 &&
            e.jsx(FormItem, {
              title: "고정한 프로젝트가 없어요",
              sub: "아래 최근 항목에서 고정할 수 있어요.",
            }),
          h.map((y) =>
            e.jsxs(
              "div",
              {
                className: "unit",
                children: [
                  e.jsx(FormItem, { title: y.name, sub: y.sub }),
                  e.jsxs(FormActions, {
                    children: [
                      e.jsxs(NaraControls.Button, {
                        type: "button",
                        onClick: () => p(y.id),
                        children: [y.name, " 위로 이동"],
                      }),
                      e.jsxs(NaraControls.Button, {
                        type: "button",
                        onClick: () => j(y.id),
                        children: [y.name, " 고정 해제"],
                      }),
                    ],
                  }),
                ],
              },
              y.id,
            ),
          ),
        ],
      }),
      e.jsx(FormSection, {
        title: "최근",
        children: x.map((y) =>
          e.jsxs(
            "div",
            {
              className: "unit",
              children: [
                e.jsx(FormItem, { title: y.name, sub: y.sub }),
                e.jsxs(FormActions, {
                  children: [
                    e.jsxs(NaraControls.Button, {
                      type: "button",
                      onClick: () => p(y.id),
                      children: [y.name, " 위로 이동"],
                    }),
                    e.jsxs(NaraControls.Button, {
                      type: "button",
                      onClick: () => j(y.id),
                      children: [y.name, " 위에 고정"],
                    }),
                  ],
                }),
              ],
            },
            y.id,
          ),
        ),
      }),
      e.jsxs(FormSection, {
        title: "보관",
        children: [
          e.jsx(FormItem, { title: "보관한 프로젝트", sub: "4개", onClick: () => d((y) => !y) }),
          u &&
            e.jsx(FormNotice, {
              children:
                "보관한 프로젝트 목록을 열었어요. 지난 블로그, 예전 쇼핑몰 등 4개가 있어요.",
            }),
        ],
      }),
    ],
  });
}
function cw() {
  const [l, i] = React.useState("empty"),
    [r, c] = React.useState(""),
    [u, d] = React.useState(""),
    [h, x] = React.useState(""),
    [j, p] = React.useState("");
  function y() {
    if (!r.trim()) {
      p("프로젝트 이름을 입력해 주세요.");
      return;
    }
    p(`${r.trim()} 빈 프로젝트를 만들었어요.`);
  }
  function g() {
    if (!u.trim()) {
      p("저장소 주소를 넣거나 목록에서 골라 주세요.");
      return;
    }
    p(`${u.trim()} 저장소 가져오기를 준비했어요.`);
  }
  function S() {
    if (!h.trim()) {
      p("추가할 폴더 경로를 입력해 주세요.");
      return;
    }
    p(`${h.trim()} 폴더를 프로젝트로 추가했어요.`);
  }
  return e.jsxs(e.Fragment, {
    children: [
      j && e.jsx(FormNotice, { children: j }),
      e.jsx(FormSection, {
        title: "시작 방식",
        children: e.jsxs("div", {
          className: "bar",
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              "aria-pressed": l === "empty",
              onClick: () => i("empty"),
              children: "빈 프로젝트 만들기",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              "aria-pressed": l === "repo",
              onClick: () => i("repo"),
              children: "GitHub 저장소 받기",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              "aria-pressed": l === "folder",
              onClick: () => i("folder"),
              children: "이 컴퓨터의 폴더",
            }),
          ],
        }),
      }),
      l === "empty" &&
        e.jsxs(FormSection, {
          title: "빈 프로젝트",
          children: [
            e.jsx(FormInput, { label: "이름", value: r, onChange: c }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: y,
                children: "프로젝트 추가",
              }),
            }),
          ],
        }),
      l === "repo" &&
        e.jsxs(FormSection, {
          title: "GitHub 저장소 받기",
          hint: "주소를 넣거나 목록에서 골라요.",
          children: [
            e.jsx(FormInput, { label: "저장소 주소", value: u, onChange: d }),
            e.jsx(FormItem, {
              title: "workout-org/workout-app",
              sub: "최근에 본 저장소",
              onClick: () => d("workout-org/workout-app"),
            }),
            e.jsx(FormItem, {
              title: "village-team/story-video",
              sub: "팀 저장소",
              onClick: () => d("village-team/story-video"),
            }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: g,
                children: "저장소 가져오기",
              }),
            }),
          ],
        }),
      l === "folder" &&
        e.jsxs(FormSection, {
          title: "이 컴퓨터의 폴더",
          hint: "폴더를 골라 프로젝트로 등록해요.",
          children: [
            e.jsx(FormInput, { label: "폴더 경로", value: h, onChange: x }),
            e.jsx(FormItem, {
              title: "workout-app",
              sub: "선택하면 경로를 채워요",
              onClick: () => x("projects/workout-app"),
            }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: S,
                children: "폴더 추가",
              }),
            }),
          ],
        }),
    ],
  });
}
function ow() {
  const [l, i] = React.useState([
      { id: "blog", name: "지난 블로그", when: "3월에 보관" },
      { id: "mall", name: "예전 쇼핑몰", when: "1월에 보관" },
    ]),
    [r, c] = React.useState("");
  function u(d) {
    i((h) => h.filter((x) => x.id !== d.id)), c(`${d.name}을 프로젝트 목록으로 되살렸어요.`);
  }
  return e.jsxs(e.Fragment, {
    children: [
      r && e.jsx(FormNotice, { children: r }),
      e.jsxs(FormSection, {
        title: "보관한 프로젝트",
        hint: "되살리면 최근 프로젝트 목록에 다시 보여요.",
        children: [
          l.length === 0 &&
            e.jsx(FormItem, { title: "보관한 프로젝트가 없어요", sub: "모두 되살렸어요." }),
          l.map((d) =>
            e.jsxs(
              "div",
              {
                className: "unit",
                children: [
                  e.jsx(FormItem, { title: d.name, sub: d.when }),
                  e.jsx(FormActions, {
                    children: e.jsxs(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => u(d),
                      children: [d.name, " 되살리기"],
                    }),
                  }),
                ],
              },
              d.id,
            ),
          ),
        ],
      }),
    ],
  });
}
function py({ offlineMode: l }) {
  const [i, r] = React.useState("overview"),
    [c, u] = React.useState(!!l),
    [d, h] = React.useState(l ? "20분 전에 받은 내용이에요." : "2분 전에 동기화함");
  function x() {
    u(!1), h("방금 GitHub와 다시 맞췄어요.");
  }
  return e.jsxs(e.Fragment, {
    children: [
      c &&
        e.jsx(FormSection, {
          title: "GitHub에 연결할 수 없어요",
          hint: d,
          children: e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: x,
              children: "다시 확인",
            }),
          }),
        }),
      !c && l && e.jsx(FormNotice, { children: d }),
      e.jsx(FormSection, {
        title: "담당 PM",
        children: e.jsx(FormItem, {
          title: "이 프로젝트의 일을 나눠 맡겨요",
          sub: "Claude",
          onClick: () => r("pm"),
        }),
      }),
      e.jsxs(FormSection, {
        title: "대화",
        children: [
          e.jsx(FormItem, { title: "새 대화", onClick: () => r("new") }),
          e.jsx(FormItem, {
            title: "운동 저장할 때 앱이 죽음",
            sub: "PM · 고치는 중",
            onClick: () => r("chat"),
          }),
          e.jsx(FormItem, { title: "첫 화면 문구 다듬기", sub: "어제", onClick: () => r("chat") }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "하는 일",
        children: [
          e.jsx(FormItem, { title: "작업", sub: "진행 중 2 · 기다림 1", onClick: () => r("work") }),
          e.jsx(FormItem, {
            title: "이슈와 PR",
            sub: "열린 PR 2 · 이슈 7",
            onClick: () => r("gh"),
          }),
          e.jsx(FormItem, { title: "검토 결과", sub: "고칠 것 1", onClick: () => r("review") }),
          e.jsx(FormItem, { title: "예약", sub: "다음 09:00", onClick: () => r("schedule") }),
          e.jsx(FormItem, { title: "자동 개발", sub: "쉬는 중", onClick: () => r("auto") }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "가진 것",
        children: [
          e.jsx(FormItem, { title: "파일", onClick: () => r("files") }),
          e.jsx(FormItem, { title: "배운 것", sub: "6개", onClick: () => r("learned") }),
          e.jsx(FormItem, { title: "프로젝트 설정", onClick: () => r("settings") }),
        ],
      }),
      i === "work" &&
        e.jsx(FormNotice, {
          children: "작업 목록을 열었어요: 저장 방식 고치고 확인하기, 글자 크기 맞추기.",
        }),
      i === "gh" &&
        e.jsx(FormNotice, { children: "이슈와 PR 목록을 열었어요. 열린 PR 2개, 이슈 7개." }),
      i === "review" &&
        e.jsx(FormNotice, { children: "검토 결과를 열었어요. 글자 크기 PR에 고칠 것 1개." }),
      i === "pm" && e.jsx(FormNotice, { children: "담당 PM 대화를 열었어요." }),
      i === "new" && e.jsx(FormNotice, { children: "이 프로젝트의 새 대화 초안을 열었어요." }),
      i === "chat" && e.jsx(FormNotice, { children: "선택한 대화를 열었어요." }),
      i === "schedule" && e.jsx(FormNotice, { children: "다음 예약은 09:00에 실행돼요." }),
      i === "auto" && e.jsx(FormNotice, { children: "자동 개발은 지금 쉬는 중이에요." }),
      i === "files" && e.jsx(FormNotice, { children: "프로젝트 파일 목록을 열었어요." }),
      i === "learned" && e.jsx(FormNotice, { children: "배운 것 6개를 열었어요." }),
      i === "settings" && e.jsx(FormNotice, { children: "프로젝트 설정을 열었어요." }),
    ],
  });
}
function dw() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1),
    [u, d] = React.useState("2분 전에 동기화함"),
    [h, x] = React.useState("");
  function j() {
    d("방금 동기화함"), x("GitHub 상태를 다시 확인했어요.");
  }
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "운동 기록 앱",
        children: [
          e.jsx(FormItem, {
            title: l ? "고정 해제" : "위에 고정",
            sub: l ? "지금 맨 위에 고정됨" : "프로젝트 목록 위에 둬요",
            onClick: () => {
              i((p) => !p), x(l ? "상단 고정을 풀었어요." : "프로젝트를 맨 위에 고정했어요.");
            },
          }),
          e.jsx(FormItem, {
            title: r ? "잠김 해제" : "자동 작업 잠금",
            sub: r ? "새 자동 작업을 받지 않아요" : "진행 중인 작업은 계속해요",
            onClick: () => {
              c((p) => !p), x(r ? "자동 작업 잠금을 풀었어요." : "자동 작업을 잠갔어요.");
            },
          }),
          e.jsx(FormItem, { title: "GitHub 다시 확인", sub: u, onClick: j }),
          e.jsx(FormItem, {
            title: "보관한 대화",
            sub: "이 프로젝트 것만",
            onClick: () => x("이 프로젝트의 보관한 대화 3개를 열었어요."),
          }),
          e.jsx(FormItem, {
            title: "프로젝트 설정",
            onClick: () => x("운동 기록 앱 설정으로 이동해요."),
          }),
        ],
      }),
    ],
  });
}
function uw() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("모두"),
    [u, d] = React.useState("목록"),
    [h, x] = React.useState(""),
    p = [
      { id: "pic", title: "고치기 전과 후", kind: "사진", sub: "사진 2장" },
      { id: "tbl", title: "오류 보고 모음", kind: "표", sub: "표 40줄" },
      { id: "doc", title: "제품 방향", kind: "문서", sub: "문서" },
    ].filter((y) => {
      const g = r === "모두" || y.kind === r,
        S = !l.trim() || y.title.includes(l.trim()) || y.sub.includes(l.trim());
      return g && S;
    });
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "자료 검색과 분류",
        hint: "이 프로젝트의 대화가 만든 것이 모여요.",
        children: [
          e.jsx(FormInput, { label: "자료 찾기", value: l, onChange: i }),
          e.jsx("div", {
            className: "bar",
            children: ["모두", "사진", "표", "문서"].map((y) =>
              e.jsx(
                NaraControls.Button,
                { type: "button", "aria-pressed": r === y, onClick: () => c(y), children: y },
                y,
              ),
            ),
          }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": u === "목록",
                onClick: () => d("목록"),
                children: "목록 보기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": u === "격자",
                onClick: () => d("격자"),
                children: "격자 보기",
              }),
            ],
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: `검색 결과 ${p.length}개`,
        hint: `현재 보기: ${u}`,
        children: [
          p.length === 0 &&
            e.jsx(FormItem, { title: "맞는 자료가 없어요", sub: "검색어나 분류를 바꿔 보세요." }),
          p.map((y) =>
            e.jsx(
              FormItem,
              { title: y.title, sub: y.sub, onClick: () => x(`${y.title} (${y.sub})을 열었어요.`) },
              y.id,
            ),
          ),
        ],
      }),
      h && e.jsx(FormNotice, { children: h }),
    ],
  });
}
function hw() {
  const l = "테스트를 먼저 써요.",
    [i, r] = React.useState("테스트를 먼저 쓰고, 날짜는 한국 시간으로 적어요."),
    [c, u] = React.useState(l),
    [d, h] = React.useState(""),
    [x, j] = React.useState(!1),
    [p, y] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      d && e.jsx(FormNotice, { children: d }),
      p
        ? e.jsx(FormSection, {
            title: "휴지통으로 옮겼어요",
            hint: "AGENTS.md가 삭제됐어요.",
            children: e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  y(!1), j(!1), h("AGENTS.md를 되살렸어요.");
                },
                children: "되살리기",
              }),
            }),
          })
        : e.jsxs(e.Fragment, {
            children: [
              e.jsx(FormSection, {
                title: "AGENTS.md",
                children: e.jsx(FormInput, {
                  label: "지침 내용",
                  value: i,
                  onChange: r,
                  multiline: !0,
                }),
              }),
              e.jsxs(FormSection, {
                title: "바뀌는 줄",
                children: [
                  e.jsx(FormItem, { title: "이전", sub: c }),
                  e.jsx(FormItem, { title: "바뀜", sub: i || "내용 없음" }),
                  e.jsxs(FormActions, {
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          u(i), h("지침을 저장했어요.");
                        },
                        children: "저장",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => {
                          r(c), h("고치던 내용을 취소했어요.");
                        },
                        children: "취소",
                      }),
                      e.jsx(NaraControls.Button, { type: "button", onClick: () => j(!0), children: "삭제" }),
                    ],
                  }),
                ],
              }),
              x &&
                e.jsx(FormSection, {
                  title: "지침을 휴지통으로 옮길까요?",
                  children: e.jsxs(FormActions, {
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          y(!0), h("AGENTS.md를 휴지통으로 옮겼어요.");
                        },
                        children: "삭제 확인",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => j(!1),
                        children: "유지하기",
                      }),
                    ],
                  }),
                }),
            ],
          }),
    ],
  });
}
function xw() {
  const [l, i] = React.useState(!0),
    [r, c] = React.useState("하는 중");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormSection, {
        title: l ? "이 프로젝트는 멈춰 있어요" : "새 작업을 다시 받아요",
        hint: l
          ? "진행 중인 작업 1개는 끝까지 해요."
          : "대기하던 작업과 새 요청을 이어서 처리해요.",
        children: e.jsx(FormActions, {
          children: l
            ? e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => i(!1),
                children: "멈춤 풀기",
              })
            : e.jsx(NaraControls.Button, { type: "button", onClick: () => i(!0), children: "다시 멈추기" }),
        }),
      }),
      e.jsxs(FormSection, {
        title: "작업",
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["하는 중", "끝남", "모두"].map((u) =>
              e.jsx(
                NaraControls.Button,
                { type: "button", "aria-pressed": r === u, onClick: () => c(u), children: u },
                u,
              ),
            ),
          }),
          (r === "하는 중" || r === "모두") &&
            e.jsx(FormItem, {
              title: "저장 방식 고치고 확인하기",
              sub: "셋이 나눠 하는 중 · 약 12분 남음",
            }),
          (r === "끝남" || r === "모두") &&
            e.jsx(FormItem, { title: "PR #471", sub: "GitHub에서 바로 머지됐어요" }),
        ],
      }),
    ],
  });
}
function jw() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("test, lint"),
    [u, d] = React.useState(!1),
    [h, x] = React.useState("");
  function j() {
    if (r.includes("lint")) {
      d(!1), x("검사 명령 lint를 아직 찾지 못했어요.");
      return;
    }
    if (!r.trim()) {
      d(!1), x("검사 명령을 한 개 이상 입력해 주세요.");
      return;
    }
    d(!0), i(!1), x("설정 검사 완료: 규칙에 맞아요.");
  }
  return e.jsxs(e.Fragment, {
    children: [
      u
        ? e.jsx(FormNotice, { children: h })
        : e.jsx(FormSection, {
            title: "틀린 곳이 1개 있어요",
            hint: "검사 명령 lint를 찾지 못했어요.",
            children: e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => i(!0),
                children: "고치기",
              }),
            }),
          }),
      l &&
        e.jsxs(FormSection, {
          title: "검사 명령 수정",
          children: [
            e.jsx(FormInput, { label: "검사 명령", value: r, onChange: c }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: j,
                children: "저장하고 검사",
              }),
            }),
          ],
        }),
      !u && h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "프로젝트 설정",
        children: [
          e.jsx(FormItem, { title: "이름", sub: "운동 기록 앱" }),
          e.jsx(FormItem, { title: "기본 워크플로", sub: "고치고 확인하기" }),
          e.jsx(FormItem, { title: "검사 명령", sub: r }),
          e.jsx(FormItem, { title: "설정 검사", sub: u ? "규칙에 맞아요" : "수정이 필요해요" }),
        ],
      }),
    ],
  });
}
function pw() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormSection, {
        title: "아직 뺄 수 없어요",
        hint: "끝나지 않은 작업 2개가 있어요. 각 작업 화면에서 마무리한 뒤 다시 빼 주세요.",
        children: e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => i(!0),
              children: "작업 보기",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => c("다시 확인했어요. 끝나지 않은 작업 2개가 아직 남아 있어요."),
              children: "다시 확인",
            }),
          ],
        }),
      }),
      l &&
        e.jsxs(FormSection, {
          title: "끝나지 않은 작업",
          children: [
            e.jsx(FormItem, { title: "저장 방식 고치고 확인하기", sub: "진행 중 · 2/3" }),
            e.jsx(FormItem, { title: "글자 크기 맞추기", sub: "앞의 일이 끝나면 시작해요" }),
          ],
        }),
      r && e.jsx(FormNotice, { children: r }),
    ],
  });
}
function mw() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("오프라인에서도 운동 기록을 먼저 저장해요."),
    [u, d] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      u
        ? e.jsx(FormNotice, { children: u })
        : e.jsx(FormSection, {
            title: "다른 곳에서 먼저 바꿨어요",
            hint: "내가 쓴 글은 남아 있어요.",
            children: e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => i(!0),
                children: "비교해 보기",
              }),
            }),
          }),
      l &&
        e.jsxs(FormSection, {
          title: "제품 방향 비교",
          children: [
            e.jsx(FormItem, {
              title: "내가 쓴 글",
              sub: "오프라인에서도 운동 기록을 먼저 저장해요.",
            }),
            e.jsx(FormItem, {
              title: "최신 문서",
              sub: "오프라인 저장과 함께 자동 되돌리기를 지원해요.",
            }),
            e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => {
                    c("오프라인 저장과 함께 자동 되돌리기를 지원해요."),
                      i(!1),
                      d("최신 제품 방향으로 맞췄어요.");
                  },
                  children: "최신 내용 불러오기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => {
                    i(!1), d("내가 쓴 글을 그대로 유지했어요.");
                  },
                  children: "내 글 유지",
                }),
              ],
            }),
          ],
        }),
      e.jsx(FormSection, {
        title: "현재 초안",
        children: e.jsx(FormItem, { title: "제품 방향", sub: r }),
      }),
    ],
  });
}
function bw() {
  const [l, i] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      l
        ? e.jsx(FormNotice, { children: "내용을 그대로 두고 AGENTS.md로 옮겼어요." })
        : e.jsx(FormSection, {
            title: "예전 이름의 지침 파일이 있어요",
            hint: "내용은 그대로 두고 지금 파일로 옮겨요.",
            children: e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => i(!0),
                children: "옮기기",
              }),
            }),
          }),
      e.jsxs(FormSection, {
        title: "지침과 규칙",
        children: [
          e.jsx(FormItem, {
            title: "현재 지침 파일",
            sub: l ? "AGENTS.md · 옮김 완료" : "예전 이름 파일 감지됨",
          }),
          e.jsx(FormItem, {
            title: "내용",
            sub: "테스트를 먼저 쓰고, 날짜는 한국 시간으로 적어요.",
          }),
          e.jsx(FormItem, { title: "세 도구에 맞추기", sub: "Claude, Codex, Antigravity" }),
        ],
      }),
    ],
  });
}
function gw() {
  const [l, i] = React.useState("C"),
    [r, c] = React.useState("");
  function u() {
    i("A"), c("격리 점검 A 등급으로 통과했어요.");
  }
  return e.jsxs(e.Fragment, {
    children: [
      l === "C"
        ? e.jsx(FormSection, {
            title: "격리 점검 C 등급이에요",
            hint: "멈춘 뒤에도 남는 일이 있을 수 있어요. 어제 점검했어요.",
            children: e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: u,
                children: "다시 점검",
              }),
            }),
          })
        : e.jsx(FormNotice, { children: r }),
      e.jsxs(FormSection, {
        title: "점검 항목",
        children: [
          e.jsx(FormItem, {
            title: "격리 점검",
            sub: `${l} 등급 · ${l === "A" ? "방금 통과" : "어제 점검"}`,
          }),
          e.jsx(FormItem, {
            title: "남은 작업 정리",
            sub: l === "A" ? "문제 없음" : "정리 확인 필요",
          }),
        ],
      }),
    ],
  });
}
function fw() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState("질문을 던져 주기"),
    [u, d] = React.useState([
      { title: "자동 저장으로 바꾸기", when: "어제" },
      { title: "첫 화면 글", when: "12월 20일" },
    ]),
    [h, x] = React.useState("");
  function j() {
    if (!l.trim()) {
      x("적어 둘 내용을 먼저 입력해 주세요.");
      return;
    }
    d((y) => [{ title: l.trim(), when: "방금" }, ...y]),
      x(`"${l.trim()}"을 임시 메모로 남겼어요. (${r})`);
  }
  function p() {
    if (!l.trim()) {
      x("대화할 생각을 먼저 적어 주세요.");
      return;
    }
    x(`"${r}" 방식으로 새 대화를 시작했어요. 코드를 고치지 않아요.`);
  }
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "생각 정리",
        hint: "코드를 고치지 않는 대화예요.",
        children: [
          e.jsx(FormInput, { label: "적어 두기", value: l, onChange: i, multiline: !0 }),
          e.jsx(FormSelect, {
            label: "어떻게 도와줄까요",
            value: r,
            options: ["질문을 던져 주기", "정리만 하기", "반대 의견 듣기"],
            onChange: c,
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: p,
                children: "이걸로 대화 시작",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: j, children: "임시 메모 저장" }),
            ],
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: "지난 것",
        children: u.map((y, g) =>
          e.jsx(FormItem, { title: y.title, sub: y.when }, `${y.title}-${g}`),
        ),
      }),
    ],
  });
}
function yw() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState(!1),
    [u, d] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      l && e.jsx(FormNotice, { children: l }),
      u
        ? e.jsx(FormSection, {
            title: "메모를 지웠어요",
            children: e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  d(!1), c(!1), i("메모를 되살렸어요.");
                },
                children: "되살리기",
              }),
            }),
          })
        : e.jsx(FormSection, {
            title: "정리",
            hint: "저장 버튼을 없애면 되돌리기가 꼭 있어야 해요.",
            children: e.jsxs(FormActions, {
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  onClick: () => i("이어서 이야기할 대화를 열었어요."),
                  children: "이어서 이야기하기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => i("문서로 저장했어요."),
                  children: "문서로 저장",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  onClick: () => i("이슈 초안으로 저장했어요."),
                  children: "이슈로 저장",
                }),
                e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!0), children: "삭제" }),
              ],
            }),
          }),
      r &&
        !u &&
        e.jsx(FormSection, {
          title: "이 메모를 지울까요?",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  d(!0), i("자동 저장으로 바꾸기 메모를 지웠어요.");
                },
                children: "삭제 확인",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!1), children: "취소" }),
            ],
          }),
        }),
    ],
  });
}
function vw() {
  const [l, i] = React.useState("하는 중"),
    [r, c] = React.useState(""),
    [u, d] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormSection, {
        title: "보기",
        children: e.jsx("div", {
          className: "bar",
          children: ["하는 중", "끝남", "모두"].map((h) =>
            e.jsx(
              NaraControls.Button,
              { type: "button", "aria-pressed": l === h, onClick: () => i(h), children: h },
              h,
            ),
          ),
        }),
      }),
      (l === "하는 중" || l === "모두") &&
        e.jsxs(e.Fragment, {
          children: [
            e.jsxs(FormSection, {
              title: "지금 정할 것 2",
              children: [
                e.jsx(FormItem, { title: "나눠 할 계획", sub: "시작 전에 정해 주세요" }),
                e.jsx(FormItem, {
                  title: "Settings.kt를 두 작업이 고쳤어요",
                  sub: u || "어느 쪽을 남길지 정해 주세요",
                  onClick: () => d("겹친 파일 풀기를 열었어요."),
                }),
              ],
            }),
            e.jsxs(FormSection, {
              title: "진행 중",
              children: [
                e.jsx(FormItem, {
                  title: "저장 방식 고치고 확인하기",
                  sub: "셋이 나눠 하는 중 · 약 12분 남음 · 2/3",
                }),
                e.jsx(FormItem, { title: "글자 크기 맞추기", sub: "앞의 일이 끝나면 시작해요" }),
              ],
            }),
            e.jsxs(FormSection, {
              title: "기다리는 것",
              children: [
                e.jsx(FormItem, {
                  title: "아이콘 바꾸기",
                  sub: r ? `${r}가 맡기로 했어요` : "맡은 AI가 없어요",
                  onClick: () => c("Claude"),
                }),
                e.jsx(FormItem, { title: "배포 권한 갱신", sub: "23분째 기다려요" }),
              ],
            }),
          ],
        }),
      (l === "끝남" || l === "모두") &&
        e.jsxs(FormSection, {
          title: "PR 상태",
          children: [
            e.jsx(FormItem, { title: "PR #471", sub: "GitHub에서 바로 머지됐어요" }),
            e.jsx(FormItem, { title: "어제 끝낸 저장 오류 수정", sub: "완료 · 검사 통과" }),
          ],
        }),
      u && e.jsx(FormNotice, { children: u }),
    ],
  });
}
function go({ variant: l }) {
  const [i, r] = React.useState(""),
    [c, u] = React.useState(l || "running"),
    [d, h] = React.useState(""),
    [x, j] = React.useState("먼저 묻기"),
    [p, y] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      c === "stopped" &&
        e.jsx(FormSection, {
          title: "작업이 멈췄어요",
          hint: "테스트 단계에서 직접 멈췄어요. 고친 것은 남아 있어요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  u("running"), h("테스트 단계부터 이어서 시작했어요.");
                },
                children: "이어서 하기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  u("running"), h("처음 단계부터 다시 시작했어요.");
                },
                children: "처음부터 다시",
              }),
            ],
          }),
        }),
      c === "stopping" &&
        e.jsx(FormSection, {
          title: "멈춤 요청을 보냈어요",
          hint: "저장하고 멈추면 알려 드려요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  u("stopped"), h("저장을 마치고 멈췄어요.");
                },
                children: "상태 다시 확인",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => h("작업판을 다시 읽었어요. 아직 저장 중이에요."),
                children: "보드 다시 읽기",
              }),
            ],
          }),
        }),
      c === "no_perm" &&
        e.jsx(FormSection, {
          title: "혼자 할 권한이 없어서 멈췄어요",
          hint: "먼저 묻기로 되어 있는데 물어볼 사람이 없었어요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  u("running"), h("확인이 필요할 때 알림으로 물을게요.");
                },
                children: "물어보면서 하기",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => y(!0), children: "권한 바꾸기" }),
            ],
          }),
        }),
      p &&
        e.jsxs(FormSection, {
          title: "실행 권한 바꾸기",
          children: [
            e.jsx(FormSelect, {
              label: "권한",
              value: x,
              options: ["먼저 묻기", "자동", "읽기 전용"],
              onChange: j,
            }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  y(!1), u("running"), h(`${x} 권한으로 바꿨어요.`);
                },
                children: "적용하기",
              }),
            }),
          ],
        }),
      c === "wrong_file" &&
        e.jsx(FormSection, {
          title: "맡지 않은 파일을 고쳐서 막았어요",
          hint: "Settings.kt · 다른 작업이 맡고 있어요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  u("running"), h("Settings.kt 변경을 되돌리고 이어서 시작했어요.");
                },
                children: "되돌리고 이어서 하기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => r("wrongfile"),
                children: "파일 보기",
              }),
            ],
          }),
        }),
      c === "rework" &&
        e.jsx(FormSection, {
          title: "검토에서 나온 것을 고치는 중",
          hint: "2번째 · 3분 10초 · 3번까지 고치고, 그래도 안 되면 물어봐요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => r("rework"),
                children: "고칠 것 보기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => r("history"),
                children: "진행 기록 보기",
              }),
            ],
          }),
        }),
      c === "no_pr" &&
        e.jsx(FormSection, {
          title: "PR을 만들까요?",
          hint: "검사 12개를 통과했어요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  u("pr_requested"), h("PR 작성을 요청했어요.");
                },
                children: "PR 만들기",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => r("diff"), children: "Diff 보기" }),
            ],
          }),
        }),
      d && e.jsx(FormNotice, { children: d }),
      e.jsxs(FormSection, {
        title: "단계",
        children: [
          e.jsx(FormItem, { title: "원인 찾기", sub: "완료 · 6분 20초" }),
          e.jsx(FormItem, { title: "고치기", sub: "완료 · 4분 12초" }),
          e.jsx(FormItem, {
            title: "테스트",
            sub: c === "running" ? "진행 중 · 2분 14초" : "대기",
          }),
          e.jsx(FormItem, { title: "검토 · 머지 · 나", sub: "앞 단계가 끝나면 열려요" }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "결과",
        children: [
          e.jsx(FormItem, { title: "Diff", sub: "파일 3개", onClick: () => r("diff") }),
          e.jsx(FormItem, { title: "고치기 전과 후", sub: "사진 2장", onClick: () => r("photos") }),
          l !== "no_pr" &&
            e.jsx(FormItem, { title: "PR #482", sub: "검사 통과", onClick: () => r("pr") }),
        ],
      }),
      i === "diff" &&
        e.jsx(FormNotice, { children: "바뀐 줄: +42 −17 (store/WorkoutStore.kt 외 2개)" }),
      i === "photos" && e.jsx(FormNotice, { children: "고치기 전과 후 사진 2장을 열었어요." }),
      i === "pr" && e.jsx(FormNotice, { children: "PR #482: 모든 검사를 통과했어요." }),
      i === "wrongfile" &&
        e.jsx(FormNotice, { children: "Settings.kt 42줄 변경이 차단돼 대기 중이에요." }),
      i === "rework" &&
        e.jsx(FormNotice, { children: "고칠 것 1개: 빈 목록일 때 저장 버튼이 꺼지지 않아요." }),
      i === "history" && e.jsx(FormNotice, { children: "1번째 수정 완료, 2번째 수정 진행 중." }),
      e.jsxs(FormSection, {
        title: "요약",
        children: [
          e.jsx(FormItem, { title: "쓴 돈과 시간", sub: "320원 · 14분" }),
          e.jsx(FormItem, { title: "지난 시도 2", sub: "지금 작업은 3번째 시도예요" }),
          e.jsx(FormItem, { title: "맡은 AI", sub: "고치기 · Codex · 연결됨" }),
          e.jsx(FormItem, { title: "검토 2개", sub: "하나는 승인, 하나는 기다리는 중" }),
          e.jsx(FormItem, { title: "기기에서 확인하기", sub: "iPhone 17, Pixel 10" }),
          e.jsx(FormItem, { title: "머지 뒤 지켜보기", sub: "CI와 배포를 24시간 봐요" }),
          e.jsx(FormItem, { title: "사람이 볼 점검표", sub: "3개" }),
        ],
      }),
    ],
  });
}
function Iw() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      l && e.jsx(FormNotice, { children: l }),
      e.jsxs(FormSection, {
        title: "이 작업",
        children: [
          e.jsx(FormItem, {
            title: "막힌 곳 자세히 보기",
            sub: "단계마다 걸린 시간",
            onClick: () => i("검토 기다림이 평소보다 5분 길었어요."),
          }),
          e.jsx(FormItem, {
            title: "이 일 돌아보기",
            sub: "고칠 점을 찾아요",
            onClick: () => i("회고 초안을 정리했어요."),
          }),
          e.jsx(FormItem, {
            title: "같은 내용으로 다시 시작",
            onClick: () => i("같은 내용으로 새 작업을 준비했어요."),
          }),
          e.jsx(FormItem, {
            title: "실제 상태와 맞추기",
            sub: "남은 폴더와 기록을 정리해요",
            onClick: () => i("실제 상태와 다시 맞췄어요."),
          }),
          e.jsx(FormItem, {
            title: "진단 기록",
            sub: "시작과 멈춤이 늦은 이유",
            onClick: () => i("진단 기록을 열었어요."),
          }),
          e.jsx(FormItem, {
            title: "지금까지 요약",
            onClick: () => i("원인 찾기·고치기 완료, 테스트 진행 중."),
          }),
          e.jsx(FormItem, {
            title: "카드 글 복사",
            sub: "묻는 카드는 길게 눌러도 돼요",
            onClick: () => i("카드 글을 복사했어요."),
          }),
          e.jsx(FormItem, { title: "작업 끝내기", onClick: () => c(!0) }),
        ],
      }),
      r &&
        e.jsx(FormSection, {
          title: "작업을 끝낼까요?",
          hint: "되돌릴 수 없어요. PR과 기록은 남아요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  c(!1), i("작업을 끝냈어요. PR과 기록은 남겨 뒀어요.");
                },
                children: "끝내기 확인",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => c(!1), children: "취소" }),
            ],
          }),
        }),
    ],
  });
}
function Cw() {
  const [l, i] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      l && e.jsx(FormNotice, { children: l }),
      e.jsxs(FormSection, {
        title: "누가 맡을까요?",
        children: [
          e.jsx(FormItem, {
            title: "Claude",
            sub: "설계와 원인 찾기에 강해요",
            onClick: () => i("Claude가 맡도록 넘겼어요."),
          }),
          e.jsx(FormItem, {
            title: "Codex",
            sub: "코드 수정과 테스트에 강해요",
            onClick: () => i("Codex가 맡도록 넘겼어요."),
          }),
          e.jsx(FormItem, {
            title: "나",
            sub: "내가 할게요",
            onClick: () => i("내가 직접 맡기로 했어요."),
          }),
        ],
      }),
    ],
  });
}
function Sw() {
  const [l, i] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "작업하는 대화 3",
        children: [
          e.jsx(FormItem, {
            title: "저장 방식 고치기",
            sub: "하는 중 · 6분",
            onClick: () => i("저장 방식 고치기: 파일 3개를 수정하고 있어요."),
          }),
          e.jsx(FormItem, {
            title: "테스트 쓰기",
            sub: "하는 중 · 2분",
            onClick: () => i("테스트 쓰기: 테스트 3개 중 2개 통과했어요."),
          }),
          e.jsx(FormItem, {
            title: "오래된 기기 확인",
            sub: "기다리는 중",
            onClick: () => i("오래된 기기 확인: 앞 작업이 끝나길 기다려요."),
          }),
        ],
      }),
      l && e.jsx(FormNotice, { children: l }),
    ],
  });
}
function kw() {
  const [l, i] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "왜 늦었나요?",
        hint: "검토하는 AI의 한도가 차서 기다렸어요.",
        children: [
          e.jsx(FormItem, { title: "시작까지", sub: "이 작업 12초 · 보통 4초" }),
          e.jsx(FormItem, { title: "테스트", sub: "이 작업 2분 10초 · 보통 1분 40초" }),
          e.jsx(FormItem, { title: "검토 기다림", sub: "이 작업 6분 · 보통 1분 (한도 초과)" }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => i("한도 회복까지 약 4분 남았어요. 다른 계정으로 이어 볼 수 있어요."),
              children: "검토 기다림 상세",
            }),
          }),
        ],
      }),
      l && e.jsx(FormNotice, { children: l }),
    ],
  });
}
function Nw() {
  const [l, i] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "지난 시도 2",
        hint: "지금 작업은 3번째 시도예요.",
        children: [
          e.jsx(FormItem, {
            title: "1번째 시도",
            sub: "실패 · 테스트가 계속 실패함 · 어제 21:10–21:34",
            onClick: () => i(!0),
          }),
          e.jsx(FormItem, {
            title: "2번째 시도",
            sub: "내가 멈춤 · 대화를 지워서 볼 수 없어요 · 오늘 09:02–09:05",
          }),
        ],
      }),
      l &&
        e.jsx(FormSection, {
          title: "1번째 시도 기록",
          hint: "읽기만 하는 기록이에요. 말을 보내거나 이어 할 수 없어요.",
          children: e.jsx(FormItem, { title: "원인", sub: "테스트 3개가 계속 실패해서 멈췄어요." }),
        }),
    ],
  });
}
function ww() {
  const [l, i] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      l && e.jsx(FormNotice, { children: l }),
      e.jsxs(FormSection, {
        title: "1번째 시도",
        children: [
          e.jsx(FormItem, { title: "결과", sub: "실패" }),
          e.jsx(FormItem, { title: "이유", sub: "테스트가 계속 실패함" }),
          e.jsx(FormItem, { title: "걸린 시간", sub: "24분 · 어제 21:10–21:34" }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "그때 대화",
        hint: "지난 시도는 읽기만 해요. 말을 보내거나 이어 할 수 없어요.",
        children: [
          e.jsx(FormItem, { title: "나", sub: "운동을 저장할 때 앱이 죽어요. 고쳐 주세요." }),
          e.jsx(FormItem, { title: "저장 방식을 고침", sub: "9분 3초 · Codex" }),
          e.jsx(FormItem, { title: "결과 안내", sub: "테스트 3개가 계속 실패해서 멈췄어요." }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => i("3번째 시도 뒤 새 초안을 준비했어요."),
              children: "같은 내용으로 새 작업 열기",
            }),
          }),
        ],
      }),
    ],
  });
}
function Mw() {
  const [l, i] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      l && e.jsx(FormNotice, { children: l }),
      e.jsxs(FormSection, {
        title: "겹친 파일 풀기",
        hint: "두 작업이 같은 줄을 고쳤어요.",
        children: [
          e.jsx(FormItem, { title: "파일", sub: "Settings.kt · 42줄" }),
          e.jsx(FormItem, {
            title: "저장 방식 고치기",
            sub: "자동 저장 켜기 · 바꾼 줄 12줄 · 테스트 통과",
          }),
          e.jsx(FormItem, {
            title: "글자 크기 맞추기",
            sub: "글자 크기 16 · 바꾼 줄 4줄 · 테스트 통과",
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => i("두 변경을 함께 합친 초안을 만들었어요. 확인 후 반영해요."),
                children: "AI로 합치기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => i("저장 방식 고치기 변경만 남겼어요."),
                children: "왼쪽만 남기기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => i("글자 크기 맞추기 변경만 남겼어요."),
                children: "오른쪽만 남기기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => i("한 작업이 먼저 끝날 때까지 기다려요."),
                children: "하나 기다리기",
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function Aw() {
  const [l, i] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormSection, {
        title: "맡긴 대화 3개 소식",
        hint: "끝남 2, 실패 1, PR 1",
        children: e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => i(!0),
            children: "보기",
          }),
        }),
      }),
      l &&
        e.jsxs(FormSection, {
          title: "대화별 결과",
          children: [
            e.jsx(FormItem, { title: "원인 찾기", sub: "끝남 · 6분 20초" }),
            e.jsx(FormItem, { title: "고치기", sub: "끝남 · PR #482 열림" }),
            e.jsx(FormItem, { title: "오래된 기기 확인", sub: "실패 · 도구 연결 끊김" }),
          ],
        }),
    ],
  });
}
function Dw() {
  const [l, i] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormSection, {
        title: "PM에게 보냈어요",
        hint: "PM이 보고 나눌지 정해요.",
        children: e.jsx(FormActions, {
          children: e.jsx(NaraControls.Button, {
            type: "button",
            className: "primary",
            onClick: () => i(!0),
            children: "PM 대화 열기",
          }),
        }),
      }),
      l &&
        e.jsx(FormNotice, {
          children: "PM이 새 작업을 확인하고 있어요. 잠시 뒤 나눠 할 계획을 올려 드려요.",
        }),
    ],
  });
}
function Tw() {
  const [l, i] = React.useState("ask");
  return e.jsxs(e.Fragment, {
    children: [
      l === "ask" &&
        e.jsx(FormSection, {
          title: "작업을 끝낼까요?",
          hint: "되돌릴 수 없어요. PR과 기록은 남아요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => i("done"),
                children: "끝내기",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => i("cancel"), children: "취소" }),
            ],
          }),
        }),
      l === "done" && e.jsx(FormNotice, { children: "작업을 끝냈어요. PR과 기록은 남겨 뒀어요." }),
      l === "cancel" && e.jsx(FormNotice, { children: "끝내지 않고 그대로 뒀어요." }),
    ],
  });
}
function up({ variant: l }) {
  const [i, r] = React.useState(""),
    [c, u] = React.useState(!1),
    [d, h] = React.useState(!1),
    [x, j] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      l === "failed" &&
        !d &&
        e.jsx(FormSection, {
          title: "나눈 일 하나가 실패했어요",
          hint: "테스트 쓰기 · 도구를 찾지 못함",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  h(!0), r("테스트 쓰기만 다시 시작했어요.");
                },
                children: "실패한 것만 다시",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  h(!0), r("세 작업을 처음부터 모두 다시 시작했어요.");
                },
                children: "모두 다시",
              }),
            ],
          }),
        }),
      l === "stale" &&
        e.jsx(FormSection, {
          title: "승인한 뒤에 워크플로가 바뀌었어요",
          hint: "그래서 시작하지 않았어요. 새 계획을 다시 봐 주세요.",
          children: e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => r("바뀐 워크플로로 새 계획을 만들었어요."),
                children: "새 계획 받기",
              }),
              e.jsx(NaraControls.Button, { type: "button", onClick: () => j(!0), children: "바뀐 곳 보기" }),
            ],
          }),
        }),
      x && e.jsx(FormNotice, { children: "검토 단계에 기기 확인이 새로 추가됐어요." }),
      i && e.jsx(FormNotice, { children: i }),
      e.jsxs(FormSection, {
        title: "나눈 일 3",
        hint: "셋이 나눠 하면 서로 같은 파일을 고치지 않아요.",
        children: [
          e.jsx(FormItem, {
            title: "저장 방식 고치기",
            sub: "store/ 폴더만 · 고치고 확인하기 · 파일 3개",
          }),
          e.jsx(FormItem, {
            title: "테스트 쓰기",
            sub: l === "failed" && !d ? "실패 · 도구를 찾지 못함" : "test/ 폴더만 · 보고서로 끝남",
          }),
          e.jsx(FormItem, { title: "오래된 기기 확인", sub: "고치지 않고 보기만" }),
        ],
      }),
      !l &&
        e.jsxs(e.Fragment, {
          children: [
            e.jsx(FormSection, {
              title: "이 계획으로 시작할까요?",
              hint: "걸리는 시간 약 20분 · 동시에 하는 일 3개",
              children: e.jsxs(FormActions, {
                children: [
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    className: "primary",
                    onClick: () => r("세 작업을 함께 시작했어요."),
                    children: "시작하기",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => r("계획 수정 화면을 열었어요."),
                    children: "고치기",
                  }),
                  e.jsx(NaraControls.Button, { type: "button", onClick: () => u(!0), children: "거절" }),
                ],
              }),
            }),
            c &&
              e.jsx(FormSection, {
                title: "이 계획을 거절할까요?",
                children: e.jsxs(FormActions, {
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: () => {
                        u(!1), r("이 계획을 거절했어요.");
                      },
                      children: "거절 확인",
                    }),
                    e.jsx(NaraControls.Button, { type: "button", onClick: () => u(!1), children: "취소" }),
                  ],
                }),
              }),
            e.jsx(FormSection, {
              title: "지난 계획",
              children: e.jsx(FormItem, {
                title: "지난 계획 2개",
                sub: "어제 거절함 · 지난주 완료",
              }),
            }),
          ],
        }),
    ],
  });
}
function zw() {
  const [l, i] = React.useState("PM이 고르기"),
    [r, c] = React.useState("고치고 확인하기"),
    [u, d] = React.useState("없음"),
    [h, x] = React.useState("store/"),
    [j, p] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      j && e.jsx(FormNotice, { children: j }),
      e.jsxs(FormSection, {
        title: "저장 방식 고치기",
        hint: "저장 코드는 Codex가 고친 적이 있어요.",
        children: [
          e.jsx(FormSelect, {
            label: "맡을 AI",
            value: l,
            options: ["PM이 고르기", "Claude", "Codex"],
            onChange: i,
          }),
          e.jsx(FormSelect, {
            label: "워크플로",
            value: r,
            options: ["고치고 확인하기", "버그 고치기", "보고서로 끝내기"],
            onChange: c,
          }),
          e.jsx(FormSelect, {
            label: "먼저 끝나야 할 일",
            value: u,
            options: ["없음", "오래된 기기 확인"],
            onChange: d,
          }),
          e.jsx(FormInput, { label: "고칠 폴더", value: h, onChange: x }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => p(`${l} · ${r} · ${h}로 바꿨어요.`),
              children: "바꾸기",
            }),
          }),
        ],
      }),
    ],
  });
}
function my({ externalMerged: l }) {
  const [i, r] = React.useState("모두"),
    [c, u] = React.useState("2분 전에 동기화함"),
    [d, h] = React.useState("모두"),
    [x, j] = React.useState(""),
    [p, y] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      l &&
        e.jsx(FormSection, {
          title: "PR #471은 GitHub에서 머지됐어요",
          hint: "작업도 끝난 것으로 처리했어요.",
          children: e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => y(!0),
              children: "보기",
            }),
          }),
        }),
      p &&
        e.jsx(FormNotice, {
          children: "GitHub에서 직접 머지한 시각: 오늘 11:20 · 커밋 c81f4a2 · 작업 자동 종료됨.",
        }),
      x && e.jsx(FormNotice, { children: x }),
      e.jsxs(FormSection, {
        title: "좁혀 보기",
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["모두", "PR", "이슈"].map((g) =>
              e.jsx(
                NaraControls.Button,
                { type: "button", "aria-pressed": i === g, onClick: () => r(g), children: g },
                g,
              ),
            ),
          }),
          e.jsx(FormSelect, {
            label: "분류",
            value: d,
            options: ["모두", "내가 볼 것", "버그"],
            onChange: h,
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => {
                  u("방금 동기화함"), j("GitHub에서 새로 가져왔어요.");
                },
                children: "GitHub에서 새로 가져오기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => j("새 이슈 만들기 시트를 열었어요."),
                children: "이슈 만들기",
              }),
            ],
          }),
        ],
      }),
      e.jsxs(FormSection, {
        title: i === "모두" ? "전체 항목" : i === "PR" ? "PR 목록" : "이슈 목록",
        hint: c,
        children: [
          (i === "모두" || i === "PR") &&
            d !== "버그" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormItem, {
                  title: "PR #482 저장할 때 죽는 문제",
                  sub: "검사 통과 · 머지 기다림",
                }),
                e.jsx(FormItem, { title: "PR #480 글자 크기", sub: "검토에서 고칠 것 1" }),
              ],
            }),
          (i === "모두" || i === "이슈") &&
            e.jsx(FormItem, {
              title: "이슈 #118 어두운 화면에서 글자가 안 보임",
              sub: "버그 · 연결된 PR 없음",
            }),
        ],
      }),
    ],
  });
}
function Rw() {
  const [l, i] = React.useState(""),
    [r, c] = React.useState(""),
    [u, d] = React.useState("버그"),
    [h, x] = React.useState("");
  function j() {
    if (!l.trim()) {
      x("이슈 제목을 입력해 주세요.");
      return;
    }
    x(`새 이슈를 등록했어요: ${l.trim()} (${u})`);
  }
  return e.jsxs(e.Fragment, {
    children: [
      h && e.jsx(FormNotice, { children: h }),
      e.jsxs(FormSection, {
        title: "이슈 만들기",
        children: [
          e.jsx(FormInput, { label: "제목", value: l, onChange: i }),
          e.jsx(FormInput, { label: "설명", value: r, onChange: c, multiline: !0 }),
          e.jsx(FormSelect, {
            label: "라벨",
            value: u,
            options: ["버그", "개선", "질문"],
            onChange: d,
          }),
          e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: j,
              children: "만들기",
            }),
          }),
        ],
      }),
    ],
  });
}
function hp({ variant: l }) {
  const [i, r] = React.useState("한눈에"),
    [c, u] = React.useState("Squash"),
    [d, h] = React.useState("a91c2f0"),
    [x] = React.useState(l === "new_commit" ? "b07de11" : "a91c2f0"),
    [j, p] = React.useState(""),
    [y, g] = React.useState(l === "pending"),
    S = d !== x;
  return e.jsxs(e.Fragment, {
    children: [
      l === "new_commit" &&
        S &&
        e.jsxs(FormSection, {
          title: "본 뒤에 새 커밋이 생겼어요",
          hint: "그래서 머지하지 않았어요.",
          children: [
            e.jsx(FormItem, { title: "본 커밋", sub: d }),
            e.jsx(FormItem, { title: "지금 커밋", sub: x }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  h(x), p(`${x} 변경 내용을 확인했어요. 이제 머지할 수 있어요.`);
                },
                children: "다시 보기",
              }),
            }),
          ],
        }),
      y &&
        e.jsx(FormSection, {
          title: "머지됐는지 확인하는 중이에요",
          hint: "GitHub이 아직 답하지 않았어요. 다시 누르지 않아도 돼요.",
          children: e.jsx(FormActions, {
            children: e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => {
                g(!1), p("확인했어요. PR #482가 main에 머지됐어요.");
              },
              children: "다시 확인",
            }),
          }),
        }),
      j && e.jsx(FormNotice, { children: j }),
      e.jsxs(FormSection, {
        title: "PR #482",
        hint: "저장할 때 죽는 문제",
        children: [
          e.jsx("div", {
            className: "bar",
            children: ["한눈에", "Diff", "검토"].map((v) =>
              e.jsx(
                NaraControls.Button,
                { type: "button", "aria-pressed": i === v, onClick: () => r(v), children: v },
                v,
              ),
            ),
          }),
          i === "한눈에" &&
            e.jsxs(e.Fragment, {
              children: [
                e.jsx(FormItem, { title: "바뀐 것", sub: "파일 3개 · +42 −17" }),
                e.jsx(FormItem, { title: "검사", sub: "12개 통과" }),
                e.jsx(FormItem, { title: "검토", sub: "Claude, Antigravity 모두 승인" }),
                e.jsx(FormItem, { title: "이슈", sub: "#112가 닫혀요" }),
              ],
            }),
          i === "Diff" &&
            e.jsx(FormItem, {
              title: "store/WorkoutStore.kt",
              sub: "파일 열기 방식 변경 (+42 −17)",
            }),
          i === "검토" && e.jsx(FormItem, { title: "승인 2개", sub: "남은 수정 요청 없음" }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "main에 머지할까요?",
        hint: "본 뒤에 새 커밋이 생기면 머지하지 않고 다시 보여 줘요.",
        children: [
          e.jsx(FormSelect, {
            label: "머지 방식",
            value: c,
            options: ["Squash", "Rebase", "Merge"],
            onChange: u,
          }),
          e.jsx(FormItem, {
            title: "커밋 대조",
            sub: `내가 본 커밋 ${d} · 지금 커밋 ${x}${S ? " · 다름" : " · 같아요"}`,
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                disabled: S || y,
                onClick: () => p(`${c} 방식으로 머지를 요청했어요. 머지 뒤 브랜치를 지워요.`),
                children: "머지하기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => p("머지를 미루고 열어 뒀어요."),
                children: "아직",
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function Zw() {
  const [l, i] = React.useState("PM이 고르기"),
    [r, c] = React.useState("먼저 묻기"),
    [u, d] = React.useState(""),
    [h, x] = React.useState("없음");
  return e.jsxs(e.Fragment, {
    children: [
      u && e.jsx(FormNotice, { children: u }),
      e.jsxs(FormSection, {
        title: "이슈 #118",
        hint: "어두운 화면에서 글자가 안 보임 · 설정 화면의 회색 글자가 바탕과 비슷해요.",
        children: [
          e.jsx(FormItem, { title: "만든 사람", sub: "나 · 어제" }),
          e.jsx(FormItem, { title: "연결된 PR", sub: "없음" }),
          e.jsx(FormItem, { title: "연결된 대화", sub: h }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "맡기기 전에",
        children: [
          e.jsx(FormSelect, {
            label: "모델",
            value: l,
            options: ["PM이 고르기", "Claude", "Codex"],
            onChange: i,
          }),
          e.jsx(FormSelect, {
            label: "권한",
            value: r,
            options: ["먼저 묻기", "자동", "읽기 전용"],
            onChange: c,
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  x("진행 중 대화 1개"), d(`${l}에게 이슈 #118을 맡겼어요. (${r})`);
                },
                children: "이 이슈 맡기기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => d("고치지 않고 물어보기 초안을 만들었어요."),
                children: "고치지 않고 물어보기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => d("이슈 내용을 입력창에 넣었어요."),
                children: "입력창에 넣기",
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function Ew() {
  const [l, i] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormSection, {
        title: "고칠 것 1",
        children: e.jsx(FormItem, {
          title: "글자 크기 PR의 빈 화면",
          sub: "PR #480",
          onClick: () => i("PR #480: 빈 상태에서 안내 문구가 잘려요."),
        }),
      }),
      e.jsxs(FormSection, {
        title: "좋아요 5",
        children: [
          e.jsx(FormItem, { title: "저장 순서", sub: "PR #482" }),
          e.jsx(FormItem, { title: "날짜 표시", sub: "PR #479" }),
        ],
      }),
      e.jsx(FormSection, {
        title: "겹친 파일",
        children: e.jsx(FormItem, {
          title: "Settings.kt를 두 작업이 고쳐요",
          sub: "먼저 끝난 것부터 합쳐요",
        }),
      }),
      l && e.jsx(FormNotice, { children: l }),
    ],
  });
}
function Pw() {
  const [l, i] = React.useState("모두"),
    [r, c] = React.useState(""),
    [u, d] = React.useState(!1),
    [h, x] = React.useState(""),
    j = [
      { path: "store/WorkoutStore.kt", changed: !0, sub: "오늘 고침" },
      { path: "test/WorkoutStoreTest.kt", changed: !1, sub: "어제 확인" },
      { path: "README.md", changed: !1, sub: "기본 문서" },
    ].filter((p) => {
      const y = l === "모두" || p.changed,
        g = !r.trim() || p.path.toLowerCase().includes(r.trim().toLowerCase());
      return y && g;
    });
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "파일",
        children: [
          e.jsx(FormInput, { label: "파일 찾기", value: r, onChange: c }),
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": l === "모두",
                onClick: () => i("모두"),
                children: "모두",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": l === "바뀐 것만",
                onClick: () => i("바뀐 것만"),
                children: "바뀐 것만",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": u,
                onClick: () => {
                  d((p) => !p), x(u ? "파일 따라가기를 껐어요." : "AI가 고치는 파일을 따라가요.");
                },
                children: "AI가 고치는 파일 따라가기",
              }),
            ],
          }),
        ],
      }),
      e.jsx(FormSection, {
        title: l === "바뀐 것만" ? `바뀐 파일 ${j.length}개` : `전체 파일 ${j.length}개`,
        children: j.map((p) =>
          e.jsx(
            FormItem,
            { title: p.path, sub: p.sub, onClick: () => x(`${p.path} 파일을 열었어요.`) },
            p.path,
          ),
        ),
      }),
      h && e.jsx(FormNotice, { children: h }),
    ],
  });
}
function Bw() {
  const [l, i] = React.useState("코드"),
    [r, c] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsxs(FormSection, {
        title: "WorkoutStore.kt",
        children: [
          e.jsxs("div", {
            className: "bar",
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": l === "코드",
                onClick: () => i("코드"),
                children: "코드",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-pressed": l === "미리보기",
                onClick: () => i("미리보기"),
                children: "미리보기",
              }),
            ],
          }),
          l === "코드"
            ? e.jsxs("pre", {
                children: [
                  "41 fun save(w: Workout) ",
                  "{",
                  `
`,
                  "42   file.write(w.toJson())",
                  `
`,
                  "43   history.add(w.id)",
                  `
`,
                  "44 ",
                  "}",
                ],
              })
            : e.jsx(FormItem, { title: "미리보기", sub: "저장 함수 1개와 기록 추가 동작 요약" }),
        ],
      }),
      e.jsxs(FormSection, {
        title: "이동과 점검",
        children: [
          e.jsx(FormItem, {
            title: "쓰이는 곳 찾기",
            sub: "4곳",
            onClick: () =>
              c("쓰이는 곳: WorkoutView.kt, HomeList.kt, SyncWorker.kt, BackupTask.kt"),
          }),
          e.jsx(FormItem, {
            title: "정의로 가기",
            onClick: () => c("Workout 정의(model/Workout.kt 12줄)로 이동했어요."),
          }),
          e.jsx(FormItem, {
            title: "오류 1개",
            sub: "43줄 · 이름이 틀려요",
            onClick: () => c("43줄: history 대신 records를 써야 해요."),
          }),
          e.jsx(FormItem, {
            title: "이 파일의 함수와 구성",
            sub: "함수 4개",
            onClick: () => c("save, load, delete, clear"),
          }),
        ],
      }),
      r && e.jsx(FormNotice, { children: r }),
    ],
  });
}
function Ow() {
  const [l, i] = React.useState("");
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormSection, {
        title: "다른 곳에서 먼저 바꿨어요",
        hint: "지금 고친 것은 남아 있어요.",
        children: e.jsxs(FormActions, {
          children: [
            e.jsx(NaraControls.Button, {
              type: "button",
              className: "primary",
              onClick: () => i("내 수정본을 복사본으로 따로 저장했어요."),
              children: "복사본으로 저장",
            }),
            e.jsx(NaraControls.Button, {
              type: "button",
              onClick: () => i("다른 곳에서 바뀐 최신 워크플로를 다시 읽었어요."),
              children: "새로 읽기",
            }),
          ],
        }),
      }),
      l && e.jsx(FormNotice, { children: l }),
      e.jsxs(FormSection, {
        title: "고치고 휴대폰에서 확인하기",
        children: [
          e.jsx(FormItem, { title: "원인 찾기", sub: "자동" }),
          e.jsx(FormItem, { title: "고치기", sub: "Codex · 깊게" }),
          e.jsx(FormItem, { title: "테스트", sub: "실패하면 고치기로 돌아가요" }),
          e.jsx(FormItem, { title: "휴대폰에서 확인", sub: "사진을 남겨요" }),
          e.jsx(FormItem, { title: "머지", sub: "내가 정해요" }),
        ],
      }),
    ],
  });
}
function Lw() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState("비어 있음"),
    [u, d] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      u
        ? e.jsx(FormNotice, { children: "이 순서로 실행할 수 있어요. 저장하기 전에 검사했어요." })
        : e.jsx(FormSection, {
            title: "2번 단계 다음이 비어 있어요",
            hint: "저장하지 않았어요.",
            children: e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => i(!0),
                children: "고칠 곳 보기",
              }),
            }),
          }),
      l &&
        e.jsxs(FormSection, {
          title: "2번 단계 · 고치기",
          children: [
            e.jsx(FormSelect, {
              label: "다음 단계",
              value: r,
              options: ["비어 있음", "테스트", "검토", "머지"],
              onChange: c,
            }),
            e.jsx(FormActions, {
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => {
                  r !== "비어 있음" && (d(!0), i(!1));
                },
                children: "검사하기",
              }),
            }),
          ],
        }),
      e.jsxs(FormSection, {
        title: "단계 5",
        children: [
          e.jsx(FormItem, { title: "1. 원인 찾기", sub: "자동" }),
          e.jsx(FormItem, { title: "2. 고치기", sub: `다음: ${r}` }),
          e.jsx(FormItem, { title: "3. 테스트", sub: "실패하면 고치기로 돌아가요" }),
        ],
      }),
    ],
  });
}
function Hw() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1);
  return e.jsxs(e.Fragment, {
    children: [
      e.jsx(FormNotice, { children: "읽기만 하는 대화라 권한을 바꿀 수 없어요." }),
      e.jsxs(FormSection, {
        title: "실행 권한",
        children: [
          e.jsx(FormItem, { title: "읽기 전용", sub: "현재 적용 · 고치거나 보내지 않아요" }),
          e.jsx(FormItem, {
            title: "먼저 묻기",
            sub: "고치거나 보내기 전에 물어요",
            disabled: !0,
            onClick: () => {},
          }),
          e.jsx(FormItem, {
            title: "자동",
            sub: "머지와 보내기만 물어요",
            disabled: !0,
            onClick: () => {},
          }),
          e.jsx(FormItem, {
            title: "전체 허용",
            sub: "확인과 제한을 모두 건너뛰어요",
            disabled: !0,
            onClick: () => {},
          }),
          e.jsx(FormItem, {
            title: "계획만 하기",
            sub: "파일은 고치지 않고 계획만 세워요",
            disabled: !0,
            onClick: () => {},
          }),
          e.jsxs(FormActions, {
            children: [
              e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: () => c(!0),
                children: "새 대화로 열기",
              }),
              e.jsx(NaraControls.Button, {
                type: "button",
                onClick: () => i(!0),
                children: "왜 바꿀 수 없나요?",
              }),
            ],
          }),
        ],
      }),
      l &&
        e.jsx(FormNotice, {
          children:
            "지난 시도나 공유받은 읽기 전용 대화는 기록을 보호하기 위해 권한이 잠겨 있어요.",
        }),
      r && e.jsx(FormNotice, { children: "권한을 고를 수 있는 새 대화 초안을 준비했어요." }),
    ],
  });
}
function Gw({ index: l }) {
  switch (l) {
    case 4:
      return e.jsx(rw, {});
    case 5:
      return e.jsx(cw, {});
    case 6:
      return e.jsx(ow, {});
    case 7:
      return e.jsx(py, { offlineMode: !1 });
    case 8:
      return e.jsx(vw, {});
    case 10:
      return e.jsx(go, { variant: "running" });
    case 11:
      return e.jsx(Iw, {});
    case 12:
      return e.jsx(up, {});
    case 13:
      return e.jsx(my, { externalMerged: !1 });
    case 14:
      return e.jsx(Rw, {});
    case 15:
      return e.jsx(hp, {});
    case 16:
      return e.jsx(Zw, {});
    case 17:
      return e.jsx(Ew, {});
    case 18:
      return e.jsx(Pw, {});
    case 19:
      return e.jsx(Bw, {});
    case 168:
      return e.jsx(dw, {});
    case 169:
      return e.jsx(fw, {});
    case 170:
      return e.jsx(yw, {});
    case 171:
      return e.jsx(uw, {});
    case 172:
      return e.jsx(Cw, {});
    case 173:
      return e.jsx(Sw, {});
    case 174:
      return e.jsx(kw, {});
    case 175:
      return e.jsx(Nw, {});
    case 176:
      return e.jsx(ww, {});
    case 178:
      return e.jsx(Mw, {});
    case 179:
      return e.jsx(zw, {});
    case 189:
      return e.jsx(hw, {});
    case 408:
      return e.jsx(xw, {});
    case 410:
      return e.jsx(go, { variant: "stopped" });
    case 411:
      return e.jsx(go, { variant: "stopping" });
    case 412:
      return e.jsx(go, { variant: "no_perm" });
    case 413:
      return e.jsx(go, { variant: "wrong_file" });
    case 414:
      return e.jsx(go, { variant: "rework" });
    case 415:
      return e.jsx(go, { variant: "no_pr" });
    case 416:
      return e.jsx(up, { variant: "failed" });
    case 417:
      return e.jsx(up, { variant: "stale" });
    case 418:
      return e.jsx(hp, { variant: "new_commit" });
    case 419:
      return e.jsx(hp, { variant: "pending" });
    case 420:
      return e.jsx(my, { externalMerged: !0 });
    case 421:
      return e.jsx(py, { offlineMode: !0 });
    case 423:
      return e.jsx(Ow, {});
    case 424:
      return e.jsx(Lw, {});
    case 425:
      return e.jsx(jw, {});
    case 426:
      return e.jsx(pw, {});
    case 428:
      return e.jsx(mw, {});
    case 429:
      return e.jsx(Hw, {});
    case 473:
      return e.jsx(Aw, {});
    case 474:
      return e.jsx(Dw, {});
    case 475:
      return e.jsx(Tw, {});
    case 476:
      return e.jsx(bw, {});
    case 477:
      return e.jsx(gw, {});
    default:
      return e.jsx(FormNotice, { children: "준비되지 않은 항목이에요." });
  }
}
const Yw = [
  {
    id: "standard",
    name: "표준 개발 흐름",
    group: "기본 흐름",
    builtin: !0,
    defaultModel: "claude-sonnet-4",
    defaultEffort: "medium",
    stages: [
      {
        id: "st-plan",
        name: "계획 수립",
        kind: "작업",
        promptRef: "prompts/plan.md",
        disposition: "PR 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 3,
        minApprovals: 1,
      },
      {
        id: "st-review",
        name: "코드 리뷰",
        kind: "리뷰",
        promptRef: "prompts/review.md",
        disposition: "PR 완료",
        collector: !0,
        roundsPolicy: !0,
        roundsMax: 3,
        minApprovals: 2,
      },
      {
        id: "st-done",
        name: "완료 정리",
        kind: "완료",
        promptRef: "",
        disposition: "PR 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 3,
        minApprovals: 1,
      },
    ],
  },
  {
    id: "hotfix",
    name: "빠른 버그 수정",
    group: "기본 흐름",
    builtin: !0,
    defaultModel: "codex-5.4-mini",
    defaultEffort: "low",
    stages: [
      {
        id: "hf-work",
        name: "원인 수정",
        kind: "작업",
        promptRef: "prompts/hotfix.md",
        disposition: "PR 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 2,
        minApprovals: 1,
      },
      {
        id: "hf-done",
        name: "PR 마감",
        kind: "완료",
        promptRef: "",
        disposition: "PR 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 2,
        minApprovals: 1,
      },
    ],
  },
  {
    id: "review-guard",
    name: "리뷰 강화 배포",
    group: "이 저장소의 흐름",
    builtin: !1,
    defaultModel: "claude-opus-4.6",
    defaultEffort: "high",
    stages: [
      {
        id: "rg-work",
        name: "변경 구현",
        kind: "작업",
        promptRef: "docs/prompts/implement.md",
        disposition: "PR 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 3,
        minApprovals: 1,
      },
      {
        id: "rg-review",
        name: "보안·품질 리뷰",
        kind: "리뷰",
        promptRef: "docs/prompts/review-strict.md",
        disposition: "PR 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 3,
        minApprovals: 2,
      },
      {
        id: "rg-done",
        name: "배포 마감",
        kind: "완료",
        promptRef: "",
        disposition: "PR 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 3,
        minApprovals: 1,
      },
    ],
  },
  {
    id: "report-close",
    name: "문서·보고서 마감",
    group: "이 저장소의 흐름",
    builtin: !1,
    defaultModel: "gemini-3-pro",
    defaultEffort: "medium",
    stages: [
      {
        id: "rp-work",
        name: "초안 정리",
        kind: "작업",
        promptRef: "docs/prompts/report.md",
        disposition: "보고서 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 3,
        minApprovals: 1,
      },
      {
        id: "rp-done",
        name: "보고서 발행",
        kind: "완료",
        promptRef: "",
        disposition: "보고서 완료",
        collector: !1,
        roundsPolicy: !0,
        roundsMax: 3,
        minApprovals: 1,
      },
    ],
  },
];
const Oh = {
  작업: {
    promptRef: "docs/prompts/work.md",
    disposition: "PR 완료",
    minApprovals: 1,
    collector: !1,
  },
  리뷰: {
    promptRef: "docs/prompts/review.md",
    disposition: "PR 완료",
    minApprovals: 2,
    collector: !1,
  },
  검증: {
    promptRef: "docs/prompts/verify.md",
    disposition: "PR 완료",
    minApprovals: 1,
    collector: !1,
  },
  완료: { promptRef: "", disposition: "PR 완료", minApprovals: 1, collector: !1 },
};
const id = [
  { id: "claude", label: "Claude", readOnly: !0, models: ["claude-opus-4.6", "claude-sonnet-4"] },
  { id: "codex", label: "Codex", readOnly: !1, models: ["codex-5.4", "codex-5.4-mini"] },
  { id: "gemini", label: "Gemini", readOnly: !0, models: ["gemini-3-pro", "gemini-3-flash"] },
];
const Ww = [
  {
    key: "AF-412",
    title: "결제 영수증 PDF 출력 수정",
    status: "PAUSED",
    runId: "run-412",
    reqId: "",
    host: "mac-mini-02",
    cleanupPending: !1,
    verified: !0,
    worktree: ".worktrees/af-412",
    commit: "",
    prUrl: "",
    prLabel: "",
    mergeUncertain: !1,
  },
  {
    key: "AF-418",
    title: "알림 재전송 큐 정리",
    status: "PAUSED",
    runId: "run-418",
    reqId: "",
    host: "mac-mini-02",
    cleanupPending: !0,
    verified: !0,
    worktree: ".worktrees/af-418",
    commit: "",
    prUrl: "",
    prLabel: "",
    mergeUncertain: !1,
  },
  {
    key: "AF-409",
    title: "모바일 탭 바 여백 보정",
    status: "CANCELLED",
    runId: "",
    reqId: "req-409",
    host: "이 호스트",
    cleanupPending: !1,
    verified: !0,
    worktree: "",
    commit: "",
    prUrl: "",
    prLabel: "",
    mergeUncertain: !1,
  },
  {
    key: "AF-421",
    title: "세션 만료 안내 문구 정리",
    status: "READY_TO_MERGE",
    runId: "run-421",
    reqId: "",
    host: "mac-mini-02",
    cleanupPending: !1,
    verified: !0,
    worktree: ".worktrees/af-421",
    commit: "a91c4e2f03b81d",
    prUrl: "",
    prLabel: "",
    mergeUncertain: !1,
  },
  {
    key: "AF-423",
    title: "검색 결과 하이라이트 개선",
    status: "PR_OPEN",
    runId: "run-423",
    reqId: "",
    host: "이 호스트",
    cleanupPending: !1,
    verified: !0,
    worktree: ".worktrees/af-423",
    commit: "3f8b12d9a4c601",
    prUrl: "https://github.com/nara-demo/nara-web/pull/482",
    prLabel: "PR #482",
    mergeUncertain: !1,
  },
  {
    key: "AF-425",
    title: "동기화 충돌 로그 보강",
    status: "PR_OPEN",
    runId: "run-425",
    reqId: "",
    host: "이 호스트",
    cleanupPending: !1,
    verified: !0,
    worktree: ".worktrees/af-425",
    commit: "7d2e901a5b2410",
    prUrl: "https://github.com/nara-demo/nara-web/pull/485",
    prLabel: "PR #485",
    mergeUncertain: !0,
  },
  {
    key: "AF-426",
    title: "사내 링크 스키마 점검",
    status: "PR_OPEN",
    runId: "run-426",
    reqId: "",
    host: "이 호스트",
    cleanupPending: !1,
    verified: !0,
    worktree: "",
    commit: "5c0a883f91b22e",
    prUrl: "internal/pr/486",
    prLabel: "PR #486",
    mergeUncertain: !1,
  },
  {
    key: "AF-420",
    title: "구형 캐시 인덱스 회수",
    status: "ABORTING",
    runId: "run-420",
    reqId: "req-420",
    host: "mac-mini-02",
    cleanupPending: !0,
    verified: !1,
    worktree: ".worktrees/af-420",
    commit: "",
    prUrl: "",
    prLabel: "",
    mergeUncertain: !1,
  },
  {
    key: "AF-419",
    title: "임시 파일 청소 예약 재시도",
    status: "ABORTING",
    runId: "",
    reqId: "req-902",
    host: "mac-mini-02",
    cleanupPending: !0,
    verified: !1,
    worktree: "",
    commit: "",
    prUrl: "",
    prLabel: "",
    mergeUncertain: !1,
  },
];
const Fw = [
  {
    id: "b-check",
    kind: "check",
    title: "PR 상태 확인",
    stateKey: "pr.checks_passed",
    op: "equals",
    valueType: "boolean",
    value: "true",
    thenNext: "",
    elseNext: "",
    repoId: "nara-web",
    task: "",
  },
  {
    id: "b-decide",
    kind: "decide_rule",
    title: "변경 규모 분기",
    stateKey: "diff.lines",
    op: "gt",
    valueType: "number",
    value: "120",
    thenNext: "b-delegate",
    elseNext: "b-notify",
    repoId: "nara-web",
    task: "",
  },
  {
    id: "b-delegate",
    kind: "delegate_af",
    title: "코드 수정 맡기기",
    stateKey: "",
    op: "equals",
    valueType: "string",
    value: "",
    thenNext: "",
    elseNext: "",
    repoId: "nara-web",
    task: "리뷰에서 지적된 중복 조건식을 정리합니다.",
  },
  {
    id: "b-notify",
    kind: "notify",
    title: "결과 보고",
    stateKey: "",
    op: "equals",
    valueType: "string",
    value: "",
    thenNext: "",
    elseNext: "",
    repoId: "nara-web",
    task: "",
  },
];
const Lh = [
  {
    id: "room-deploy",
    name: "배포 점검방",
    archived: !1,
    externalInput: !1,
    project: "nara-web",
    bots: [
      { id: "bot-build", name: "빌드 봇" },
      { id: "bot-review", name: "리뷰 봇" },
    ],
  },
  {
    id: "room-external",
    name: "외부 문의방",
    archived: !1,
    externalInput: !0,
    project: "nara-web",
    bots: [{ id: "bot-build", name: "빌드 봇" }],
  },
  {
    id: "room-no-bot",
    name: "일반 공지방",
    archived: !1,
    externalInput: !1,
    project: "nara-web",
    bots: [],
  },
  {
    id: "room-archive",
    name: "지난 릴리스방",
    archived: !0,
    externalInput: !1,
    project: "nara-server",
    bots: [{ id: "bot-build", name: "빌드 봇" }],
  },
];
const by = [
  {
    id: "overview",
    title: "운영 흐름",
    body: "이슈 수집부터 검증과 병합까지 자동 단계를 순서대로 진행합니다.",
  },
  {
    id: "drain",
    title: "마무리와 다음 실행",
    body: "현재 작업 뒤 끄기는 진행 중인 작업이 끝난 뒤 다음 자동 실행을 쉽니다. 다음 실행 바로 끄기는 이 프로젝트의 다음 자동 실행만 끕니다.",
  },
  {
    id: "needs-you",
    title: "확인 필요 구역",
    body: "승인 대기나 병합 미확인 항목이 여기에 모입니다. 내용을 검토한 뒤 직접 처리합니다.",
  },
];
const sr = {
  border: "1px solid var(--line)",
  borderRadius: "var(--r2)",
  padding: "12px",
  background: "var(--lift)",
  display: "flex",
  flexDirection: "column",
  gap: "10px",
  minWidth: 0,
};
const Pc = {
  border: "1px solid var(--line)",
  borderRadius: "var(--r2)",
  padding: "11px",
  background: "var(--card)",
  display: "flex",
  flexDirection: "column",
  gap: "8px",
  minWidth: 0,
};
const Bc = {
  border: "1px solid var(--amb)",
  borderRadius: "var(--r2)",
  padding: "10px 12px",
  background: "var(--ambs)",
  color: "var(--amb)",
  display: "flex",
  flexDirection: "column",
  gap: "8px",
  minWidth: 0,
};
const hu = {
  border: "1px solid var(--red)",
  borderRadius: "var(--r2)",
  padding: "10px 12px",
  background: "var(--card)",
  color: "var(--red)",
  display: "flex",
  flexDirection: "column",
  gap: "6px",
  minWidth: 0,
};
const ad = {
  border: "1px solid var(--green)",
  borderRadius: "var(--r2)",
  padding: "10px 12px",
  background: "var(--card)",
  color: "var(--green)",
  display: "flex",
  flexDirection: "column",
  gap: "6px",
  minWidth: 0,
};
const Nr = (l = "neutral") => ({
  display: "inline-flex",
  alignItems: "center",
  padding: "2px 8px",
  borderRadius: "var(--r1)",
  border: "1px solid var(--line)",
  background: "var(--s2)",
  color:
    l === "ok"
      ? "var(--green)"
      : l === "warn"
        ? "var(--amb)"
        : l === "bad"
          ? "var(--red)"
          : l === "info"
            ? "var(--blue)"
            : "var(--fg2)",
  fontSize: "var(--t1)",
  fontWeight: 550,
  whiteSpace: "nowrap",
});
const Tn = {
  display: "flex",
  flexDirection: "column",
  gap: "5px",
  fontSize: "var(--t2)",
  color: "var(--fg2)",
  minWidth: 0,
};
const zn = {
  border: "1px solid var(--line)",
  background: "var(--well)",
  color: "var(--fg)",
  borderRadius: "var(--r1)",
  padding: "8px 10px",
  width: "100%",
  minWidth: 0,
  fontSize: "var(--t3)",
};
const xu = {
  display: "flex",
  alignItems: "center",
  gap: "8px",
  fontSize: "var(--t2)",
  color: "var(--fg2)",
  cursor: "pointer",
  minWidth: 0,
};
const lc = {
  border: "1px solid var(--edge)",
  borderRadius: "var(--r3)",
  padding: "14px",
  background: "var(--card)",
  boxShadow: "var(--sh2)",
  display: "flex",
  flexDirection: "column",
  gap: "10px",
  minWidth: 0,
};
const Uw = {
  border: "1px solid var(--edge)",
  borderRadius: "var(--r1)",
  padding: "8px 10px",
  background: "var(--s2)",
  color: "var(--fg)",
  fontSize: "var(--t1)",
  maxWidth: "100%",
};
function Qw(l) {
  const i = Number(l);
  return i === 94
    ? { section: "delegate", delegateMode: "bot" }
    : i === 109
      ? { section: "delegate", delegateMode: "room" }
      : [433, 434, 435, 438].includes(i)
        ? { section: "start", startMode: "task" }
        : [478, 479].includes(i)
          ? { section: "start", startMode: "issue" }
          : i === 448
            ? { section: "workflow", wfStageIndex: 1, wfCycleInit: !1 }
            : i === 449
              ? { section: "workflow", wfStageIndex: 1, wfCycleInit: !0 }
              : [444, 445, 446, 447, 450].includes(i)
                ? { section: "workflow", wfStageIndex: 0, wfCycleInit: !1 }
                : i === 771
                  ? { section: "board", wtOpen: !0, wtFailed: !1 }
                  : i === 772
                    ? { section: "board", wtOpen: !0, wtFailed: !0 }
                    : [458, 460, 461, 462, 463, 464, 465, 466, 467, 468].includes(i)
                      ? { section: "board", wtOpen: !1, wtFailed: !1 }
                      : [469, 471, 472].includes(i)
                        ? {
                            section: "project",
                            projTab: "work",
                            moreOpen: !0,
                            factoryMode: "running",
                          }
                        : [470, 639].includes(i)
                          ? {
                              section: "project",
                              projTab: "work",
                              moreOpen: !1,
                              factoryMode: "running",
                            }
                          : i === 658
                            ? {
                                section: "project",
                                projTab: "factory",
                                moreOpen: !1,
                                factoryMode: "draining",
                              }
                            : [656, 657, 659, 660].includes(i)
                              ? {
                                  section: "project",
                                  projTab: "factory",
                                  moreOpen: !1,
                                  factoryMode: "running",
                                }
                              : [728, 729, 730, 731].includes(i)
                                ? { section: "bot-wf" }
                                : { section: "board", wtOpen: !1, wtFailed: !1 };
}
function Vw(l) {
  return typeof l == "string" && (l.startsWith("http://") || l.startsWith("https://"));
}
function Kw(l) {
  return (
    {
      PAUSED: "일시정지",
      CANCELLED: "취소됨",
      READY_TO_MERGE: "병합 준비",
      PR_OPEN: "PR 열림",
      MERGED: "PR 머지됨",
      ABORTING: "정리 중",
      WORKING: "작업 중",
    }[l] || l
  );
}
function Jw() {
  return Yw.map((l) => ({ ...l, stages: l.stages.map((i) => ({ ...i })) }));
}
