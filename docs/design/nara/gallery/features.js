const _h = (...l) =>
  l.map(([i, r, c, u]) => ({
    id: i,
    label: r,
    ...(c ? { description: c } : {}),
    ...(u ? { recommended: !0 } : {}),
  }));
const ex = (l, i, r, c) => ({
  id: l,
  component: "ChoicePicker",
  label: i,
  options: r,
  value: { "@path": "/" + l },
  ...(c ? { variant: c } : {}),
});
const Pv = (l, i, ...r) => ({
  version: "1.0",
  surfaceId: "express-0",
  catalogId: "agentflow.a2ui.v1",
  root: "root",
  components: [
    { id: "root", component: "Card", child: "c1" },
    {
      id: "c1",
      component: "Column",
      children: [...(i ? ["title"] : []), ...r.map((c) => c.id), "send"],
    },
    ...(i ? [{ id: "title", component: "Text", text: i, variant: "h3" }] : []),
    ...r,
    {
      id: "send",
      component: "Button",
      label: "보내기",
      action: {
        event: {
          name: "choice.submit",
          context: Object.fromEntries(r.map((c) => [c.id, { "@path": "/" + c.id }])),
        },
      },
    },
  ],
  dataModel: l,
});
const tm = {
  one: {
    requestId: "toolu_01",
    questions: [
      {
        id: "q0",
        question: "리뷰를 세 번 마쳤어요. 어떻게 이어 갈까요?",
        options: [
          {
            id: "q0_o0",
            label: "초안 저장을 한곳으로 모은 뒤 머지하고, 새로 빌드한 앱을 바로 실행 (추천)",
            description: "고칠 곳 네 군데를 한 번에 정리해요",
          },
          {
            id: "q0_o1",
            label: "지금 상태로 앱을 먼저 실행해 화면부터 보고, 그다음에 정리",
            description: "머지는 화면을 본 뒤에 해요",
          },
          { id: "q0_o2", label: "권한 바꾸기만 다음으로 미루고, 나머지를 먼저 머지" },
        ],
        multiSelect: !1,
        allowFreeText: !0,
      },
    ],
  },
  many: Pv(
    { order: "", screens: [], when: "" },
    "앱 화면 맞추기",
    ex(
      "order",
      "어느 앱부터 맞출까요?",
      _h(["web", "웹", "바로 확인할 수 있어요", 1], ["mac", "Mac"], ["phone", "휴대폰"]),
    ),
    ex(
      "screens",
      "어느 화면을 넣을까요?",
      _h(["chat", "대화", "", 1], ["ask", "확인"], ["usage", "사용량"], ["set", "설정"]),
      "multipleSelection",
    ),
    ex(
      "when",
      "결과는 언제 알려 드릴까요?",
      _h(["each", "하나씩 끝날 때마다"], ["all", "모두 끝난 뒤 한 번에"]),
    ),
  ),
  long: Pv(
    { pick: "" },
    "",
    ex(
      "pick",
      "저장 방식을 바꾸면 예전 기록도 옮겨야 해요. 옮기는 동안 앱을 쓰는 사람에게 무엇을 보여 주고, 실패하면 어떻게 할까요?",
      _h(
        [
          "m1",
          "처음 한 번 옮기고, 끝날 때까지 진행 막대를 보여 주기",
          "기록이 많으면 1분 넘게 걸려요. 그동안 새 기록은 적을 수 없어요",
          1,
        ],
        ["m2", "뒤에서 조금씩 옮기고, 옮긴 것부터 보여 주기", "오래된 기록은 나중에 보여요"],
        ["m3", "새 기록만 새 방식으로 적기", "예전 기록은 예전 방식으로 읽어요"],
        ["m4", "옮기기 전에 파일로 내보내게 하기"],
        ["m5", "와이파이에 연결됐을 때만 옮기기"],
        ["m6", "충전 중일 때만 옮기기"],
        ["m7", "실패하면 처음부터 다시 하기"],
        ["m8", "실패하면 멈춘 곳부터 이어 하기"],
        ["m9", "실패하면 예전 방식으로 돌아가기"],
        ["m10", "이번에는 옮기지 않기"],
      ),
    ),
  ),
};
const Bv = /^\((?:추천|Recommended)\)\s*|\s*\((?:추천|Recommended)\)$/i;
const f9 = (l) => ({
  id: l.requestId,
  via: "respond",
  L: l.questions.map((i) => ({
    k: i.id,
    q: i.question,
    multi: i.multiSelect === !0,
    free: i.allowFreeText !== !1,
    v: [],
    o: (i.options || []).map((r) => ({
      id: r.id,
      t: r.label.replace(Bv, ""),
      d: r.description,
      r: Bv.test(r.label),
    })),
  })),
});
const y9 = (l) => {
  var h, x, j, p;
  const i = Object.fromEntries(l.components.map((y) => [y.id, y])),
    r = (((h = i[i[l.root].child]) == null ? void 0 : h.children) || []).map((y) => i[y]),
    c = r.filter((y) => y.component == "ChoicePicker"),
    u = r.filter((y) => y.component == "Button"),
    d = r.filter((y) => y.component == "Text");
  return !c.length ||
    u.length != 1 ||
    r.at(-1) != u[0] ||
    d.length > 1 ||
    (d[0] && r[0] != d[0]) ||
    c.length + u.length + d.length != r.length ||
    ((j = (x = u[0].action) == null ? void 0 : x.event) == null ? void 0 : j.name) !=
      "choice.submit"
    ? null
    : {
        via: "messages",
        title: (p = d[0]) == null ? void 0 : p.text,
        L: c.map((y) => {
          const g = (l.dataModel || {})[y.value["@path"].slice(1)];
          return {
            k: y.id,
            q: y.label,
            free: !0,
            multi: Array.isArray(g) || y.variant == "multipleSelection",
            v: [g].flat().filter(Boolean),
            o: y.options.map((S) => ({
              id: S.id,
              t: S.label,
              d: S.description,
              r: S.recommended === !0,
            })),
          };
        }),
      };
};
const v9 = (l) => (tm[l].questions ? f9(tm[l]) : y9(tm[l]));
const zr = [
  "answerOne",
  "answerMany",
  "answerWrite",
  "answerLong",
  "answerSolo",
  "answerTask",
  "answerFold",
  "answerChoices",
  "answerDone",
  "answerClosed",
  "answerSettled",
];
const I9 = `휴대폰과 태블릿에서 모두 확인해 주세요.
먼저 세로 화면에서 글자 크기를 키워 주세요.
가로로 돌려도 작성하던 답변이 남아야 해요.
다른 질문에 갔다가 돌아와도 이어서 쓸 수 있으면 좋겠어요.
마지막으로 화면 아래의 버튼이 보이는지도 알려 주세요.`;
const QC = () =>
  currentScreen === "answerTask"
    ? {
        title: "저장 방식 고치기",
        L: [
          {
            q: "오래된 기기도 지원할까요?",
            free: !0,
            multi: !1,
            o: [
              { id: "yes", t: "지원하기", d: "검사가 2개 늘어요." },
              { id: "no", t: "이번에는 빼기", d: "최신 기기 기준만 맞춰요." },
              { id: "os", t: "OS 12부터만", d: "아주 오래된 기기는 제외해요." },
            ],
          },
        ],
      }
    : v9(
        currentScreen === "answerSolo"
          ? "one"
          : currentScreen === "answerChoices"
            ? "long"
            : "many",
      );
const pm = () => currentScreen === "answerClosed" || currentScreen === "answerSettled";
function C9() {
  const [l, i] = React.useState(() => ({
    at: 0,
    sentAt: currentScreen === "answerDone" ? "13:13" : null,
    current: currentScreen === "answerMany" ? 1 : 0,
    fold: currentScreen === "answerFold",
    submitted:
      currentScreen === "answerDone"
        ? `앱 화면 맞추기
어느 앱부터 맞출까요?
웹
어느 화면을 넣을까요?
대화, 확인
결과는 언제 알려 드릴까요?
모두 끝난 뒤 한 번에`
        : pm()
          ? currentScreen === "answerSettled" ? "다른 창에서 이미 답했어요." : "답변을 받기 전에 질문이 닫혔어요."
          : null,
    picks: currentScreen === "answerMany" ? [["web"], ["chat", "ask"], []] : [[], [], []],
    texts:
      currentScreen === "answerLong"
        ? [I9, "", ""]
        : currentScreen === "answerWrite"
          ? ["태블릿", "", ""]
          : ["", "", ""],
  }));
  return [l, (r) => i((c) => ({ ...c, ...r }))];
}
function VC({
  network: l,
  phone: i = !1,
  blocked: r,
  count: c,
  answers: re,
  data: pe,
  keycaps: Be,
  onSubmit: Ke,
  cardId: Xe,
  inputId: Ge,
}) {
  const [u, d] = re || l.answers,
    { L: h, title: x } = pe || QC(),
    { picks: p, texts: y, fold: g } = u,
    j = Math.min(u.current, h.length - 1),
    S = h[j],
    v = y[j].trim(),
    k = !!(v && !S.multi),
    showKbd = !i && Be !== !1 && matchMedia("(min-width:600px) and (pointer:fine)").matches,
    [A, z] = React.useState(!1),
    R = React.useRef(),
    w = React.useRef(),
    N = React.useRef(),
    LP = React.useRef({}),
    SR = React.useRef(null),
    [T, D] = React.useState(""),
    Z = (F, de) => {
      const B = y[de].trim(),
        Y = p[de]
          .map((Q) => {
            const ee = F.o.find((De) => De.id === Q);
            return ee ? ee.t : null;
          })
          .filter(Boolean);
      return B ? (F.multi ? [...new Set([...Y, B])] : [B]) : Y;
    },
    H = h.map(Z),
    U = H.findIndex((F) => !F.length),
    W = H.filter((F) => !F.length).length,
    q = (F, de = "") => {
      l && l.keep && ((l.keep.current.vc = null), (l.keep.current.focus = null)),
        D(de),
        d({ current: F, fold: !1 }),
        requestAnimationFrame(() => {
          var B;
          w.current &&
            ((w.current.scrollTop = 0),
            (B = w.current.querySelector("[role=radio],[role=checkbox]") || N.current) == null ||
              B.focus({ preventScroll: !0 }));
        });
    };
  function oe(F) {
    if (k) return D("적은 글을 지우면 고를 수 있어요.");
    D("");
    const de = p[j],
      B = S.multi ? (de.includes(F) ? de.filter((Y) => Y !== F) : de.concat(F)) : [F];
    B.includes(F) && (LP.current[j] = F), d({ picks: p.map((Y, Q) => (Q === j ? B : Y)) });
  }
  const fitTa = (F) => {
      if (!F || CSS.supports("field-sizing", "content")) return;
      const B = F.scrollTop;
      (F.style.height = "auto"),
        (F.style.height = F.scrollHeight + F.offsetHeight - F.clientHeight + "px"),
        (F.scrollTop = B);
    },
    ensureIn = (Y, F, pad = 0) => {
      const er = Y.getBoundingClientRect(),
        fr = F.getBoundingClientRect(),
        pd = Math.min(pad, Math.max(0, er.height - fr.height));
      fr.bottom + pd > er.bottom
        ? (Y.scrollTop += fr.bottom + pd - er.bottom)
        : fr.top < er.top && (Y.scrollTop -= er.top - fr.top);
    },
    K = (Y, F) => ensureIn(Y, F, parseFloat(getComputedStyle(F.parentElement).marginBottom) || 0);
  React.useLayoutEffect(() => {
    const W = w.current,
      B = W && W.parentElement;
    if (!W || !B) return;
    const F = N.current,
      activeEl = () => (B.clientHeight > 0 ? B : W),
      atBottom = (el) =>
        el.scrollHeight > el.clientHeight + 1 &&
        el.scrollHeight - el.clientHeight - el.scrollTop <= 2,
      getSel = (el) => {
        const id = LP.current[j],
          checked = [...el.querySelectorAll("[aria-checked=true]")];
        return (
          (id != null && checked.find((b) => b.dataset.opt === id)) ||
          checked[checked.length - 1] ||
          null
        );
      },
      getLastOpt = (el) => {
        const all = el.querySelectorAll("[data-opt]");
        return all.length ? all[all.length - 1] : null;
      },
      elFullVis = (box, el) => {
        if (!el || !box.contains(el)) return !1;
        const br = box.getBoundingClientRect(),
          er = el.getBoundingClientRect();
        return er.height > 0 && er.top >= br.top - 1 && er.bottom <= br.bottom + 1;
      },
      fPartVis = (el) => {
        if (!F || !el.contains(F)) return !1;
        const er = el.getBoundingClientRect(),
          fr = F.getBoundingClientRect();
        return fr.bottom > er.top && fr.top < er.bottom;
      },
      snap = (el) => ({
        st: el.scrollTop,
        ch: el.clientHeight,
        sh: el.scrollHeight,
        stick: atBottom(el),
        fVis: fPartVis(el),
        selVis: elFullVis(el, getSel(el)),
      }),
      applyKeep = (el, sv, sel, keepF, setSt = !1) => {
        const lastOpt = getLastOpt(el);
        setSt && sv.st > 0 && (el.scrollTop = sv.st);
        sv.stick
          ? !sv.selVis || !sel || sel === lastOpt
            ? (el.scrollTop = el.scrollHeight)
            : ensureIn(el, sel, 0)
          : sv.selVis && sel && ensureIn(el, sel, 0);
        el === B && F && keepF && K(el, F);
      },
      kp = l && l.keep ? l.keep.current : null;
    let cur = activeEl();
    if (kp && !g && kp.vc && kp.vc.j === j) {
      const sv = kp.vc;
      LP.current = sv.lastPick || LP.current;
      const fNext = kp.focus && kp.focus.kind === "reply" && !!F;
      applyKeep(cur, sv, getSel(cur), fNext, !0);
    }
    if (kp && kp.focus) {
      const fk = kp.focus;
      if (fk.kind === "reply" && F) {
        (kp.focus = null),
          F.focus({ preventScroll: !0 }),
          F.setSelectionRange(fk.start, fk.end, fk.dir),
          cur === B && K(cur, F);
      } else if (fk.kind === "opt") {
        const btn = [...W.querySelectorAll("[data-opt]")].find((b) => b.dataset.opt === fk.opt);
        btn && ((kp.focus = null), btn.focus({ preventScroll: !0 }));
      }
    }
    let state = snap(cur),
      lastW = F ? F.clientWidth : 0,
      ptrOnF = !1,
      ptrHeld = !1;
    const sync = (force = !1) => {
        const next = activeEl(),
          handedOff = next !== cur,
          prev = state,
          sel = getSel(next),
          fFocused = !!F && F === document.activeElement;
        if (handedOff) {
          (cur = next), applyKeep(cur, prev, sel, fFocused, !0), (state = snap(cur));
          return;
        }
        const { scrollTop: st, clientHeight: ch, scrollHeight: sh } = cur,
          moved = Math.abs(st - prev.st) > 1,
          resized = ch !== prev.ch || sh !== prev.sh;
        moved
          ? ((prev.stick = atBottom(cur)), (prev.selVis = elFullVis(cur, sel)))
          : resized && applyKeep(cur, prev, sel, fFocused && prev.fVis, !1);
        force && cur === B && F && fFocused && K(cur, F), (state = snap(cur));
      },
      onPtrDown = () => {
        (ptrOnF = !0), (ptrHeld = !0);
      },
      onPtrEnd = () => {
        ptrHeld = !1;
      },
      onPtrCancel = () => {
        (ptrHeld = !1), (ptrOnF = !1);
      },
      onKeyDown = () => {
        (ptrHeld = !1), (ptrOnF = !1);
      },
      onBlur = () => {
        ptrHeld || (ptrOnF = !1);
      },
      onFocus = () => {
        const skip = ptrOnF || ptrHeld;
        (ptrOnF = !1), !skip && B.clientHeight > 0 && F && !elFullVis(B, F) && sync(!0);
      },
      onScroll = () => sync(),
      onResize = () => {
        F && ((lastW = F.clientWidth), fitTa(F)), sync();
      },
      ro = new ResizeObserver(() => {
        F && F.clientWidth !== lastW && ((lastW = F.clientWidth), fitTa(F)), sync();
      });
    return (
      (SR.current = () => {
        state = snap(cur);
      }),
      ro.observe(B),
      ro.observe(W),
      F &&
        (ro.observe(F),
        F.addEventListener("pointerdown", onPtrDown),
        F.addEventListener("touchstart", onPtrDown, { passive: !0 }),
        F.addEventListener("blur", onBlur),
        F.addEventListener("focus", onFocus)),
      window.addEventListener("pointerup", onPtrEnd, { passive: !0 }),
      window.addEventListener("touchend", onPtrEnd, { passive: !0 }),
      window.addEventListener("pointercancel", onPtrCancel, { passive: !0 }),
      window.addEventListener("touchcancel", onPtrCancel, { passive: !0 }),
      window.addEventListener("keydown", onKeyDown, !0),
      W.addEventListener("scroll", onScroll, { passive: !0 }),
      B.addEventListener("scroll", onScroll, { passive: !0 }),
      window.addEventListener("resize", onResize),
      () => {
        kp &&
          !g &&
          (kp.vc = {
            j,
            st: state.st,
            stick: state.stick,
            selVis: state.selVis,
            fVis: state.fVis,
            lastPick: { ...LP.current },
          }),
          (SR.current = null),
          ro.disconnect(),
          F &&
            (F.removeEventListener("pointerdown", onPtrDown),
            F.removeEventListener("touchstart", onPtrDown),
            F.removeEventListener("blur", onBlur),
            F.removeEventListener("focus", onFocus)),
          window.removeEventListener("pointerup", onPtrEnd),
          window.removeEventListener("touchend", onPtrEnd),
          window.removeEventListener("pointercancel", onPtrCancel),
          window.removeEventListener("touchcancel", onPtrCancel),
          window.removeEventListener("keydown", onKeyDown, !0),
          W.removeEventListener("scroll", onScroll),
          B.removeEventListener("scroll", onScroll),
          window.removeEventListener("resize", onResize);
      }
    );
  }, [j, g]),
    React.useLayoutEffect(() => {
      SR.current && SR.current();
    }, [j, p, g]),
    React.useLayoutEffect(() => {
      const F = N.current;
      if (!F) return;
      fitTa(F);
      const Y = F.closest(".replyBody");
      F === document.activeElement && Y && Y.clientHeight > 0 && K(Y, F);
    }, [j, y, g]);
  const J = () => {
      if (!(g || !H[j].length)) {
        if (j + 1 < h.length) return q(j + 1);
        if (!r) {
          if (U >= 0) return q(U, U + 1 + "번 질문에 아직 답하지 않았어요.");
          const Re = [
            ...(x ? [x] : []),
            ...h.map(
              (F, de) =>
                F.q +
                `
` +
                H[de].join(", "),
            ),
          ].join(`
`);
          if (Ke)
            return Ke(Object.fromEntries(h.map((F, de) => [F.id || "q" + (de + 1), H[de]])), Re);
          d({ at: c, submitted: Re, sentAt: Date.now() });
        }
      }
    },
    se = (F) => {
      F.isComposing ||
        F.ctrlKey ||
        F.metaKey ||
        F.altKey ||
        F.shiftKey ||
        F.defaultPrevented ||
        [...document.querySelectorAll("[aria-modal=true],dialog[open],.jumpIndex")].some(
          (de) => !R.current || !de.contains(R.current),
        ) ||
        F.target.closest("input,textarea,select,[contenteditable=true]") ||
        (showKbd &&
          !g &&
          !r &&
          /^[1-9]$/.test(F.key) &&
          S.o[+F.key - 1] &&
          (F.preventDefault(), oe(S.o[+F.key - 1].id)));
    };
  React.useEffect(
    () => (
      document.addEventListener("keydown", se), () => document.removeEventListener("keydown", se)
    ),
  );
  const X = (F) => {
    if (
      !(F.nativeEvent.isComposing || F.shiftKey || F.ctrlKey || F.altKey || F.metaKey) &&
      (F.key === "Enter" && (F.preventDefault(), J()), F.key === "ArrowUp" || F.key === "ArrowDown")
    ) {
      F.preventDefault();
      const de = [...w.current.querySelectorAll("[role=radio],[role=checkbox]")];
      de[
        (de.indexOf(F.currentTarget) + (F.key === "ArrowDown" ? 1 : -1) + de.length) % de.length
      ].focus();
    }
  };
  return e.jsx("section", {
    ref: R,
    className: "replyDock",
    "aria-label": "질문에 답하기",
    children: e.jsxs("div", {
      className: "replyCard",
      "data-single": h.length === 1,
      ...(Xe ? { "data-testid": Xe } : {}),
      children: [
        e.jsxs("div", {
          className: "replyHead",
          children: [
            e.jsxs(NaraControls.Button, {
              "aria-expanded": !g,
              "aria-label": g ? "질문 펼치기" : "질문 접기",
              onClick: () => d({ fold: !g }),
              children: [
                e.jsx("span", {
                  children: g
                    ? W
                      ? "질문 " + W + "개 남음"
                      : "답 " + h.length + "개 고름"
                    : h.length === 1
                      ? "질문"
                      : "질문 " + (j + 1) + " / " + h.length,
                }),
                e.jsx("span", {
                  className: "cut",
                  children: g ? S.q : S.multi ? "여러 개 선택" : "하나 선택",
                }),
                g ? e.jsx(Eu, { size: 17 }) : e.jsx(Er, { size: 17 }),
              ],
            }),
            !g &&
              currentScreen === "answerTask" &&
              e.jsx(NaraControls.Button, {
                type: "button",
                "aria-expanded": A,
                onClick: () => z(!A),
                children: A ? "작업 접기" : "작업 보기",
              }),
          ],
        }),
        !g &&
          e.jsxs(e.Fragment, {
            children: [
              T && e.jsx("span", { role: "status", children: T }),
              e.jsxs(
                "div",
                {
                  className: "replyBody",
                  children: [
                    e.jsxs("div", {
                      className: "replyScroll",
                      ref: w,
                      children: [
                        j === 0 && x && e.jsx("small", { children: x }),
                        e.jsx("h3", { id: "replyTitle", children: S.q }),
                        currentScreen === "answerTask" &&
                          A &&
                          e.jsx("small", {
                            children: "호환 범위 확인 중 · 답변을 보내면 작업을 이어가요.",
                          }),
                        e.jsx("div", {
                          role: S.multi ? "group" : "radiogroup",
                          "aria-labelledby": "replyTitle",
                          children: S.o.map((F, de) => {
                            const B = !k && p[j].includes(F.id);
                            return e.jsxs(
                              NaraControls.Button,
                              {
                                role: S.multi ? "checkbox" : "radio",
                                "aria-checked": B,
                                "data-dim": k,
                                "data-opt": F.id,
                                onClick: () => oe(F.id),
                                onKeyDown: X,
                                children: [
                                  e.jsx("i", {
                                    children: B && e.jsx(Tr, { size: 14, strokeWidth: 2.5 }),
                                  }),
                                  e.jsxs("span", {
                                    children: [
                                      F.t,
                                      F.r && e.jsx("em", { children: "추천" }),
                                      F.d && e.jsx("small", { children: F.d }),
                                    ],
                                  }),
                                  showKbd && de < 9 && e.jsx("kbd", { children: de + 1 }),
                                ],
                              },
                              F.id,
                            );
                          }),
                        }),
                      ],
                    }),
                    S.free &&
                      e.jsx("label", {
                        className: "replyWrite",
                        children: e.jsx(NaraControls.Multiline, {
                          rows: 1,
                          ref: N,
                          value: y[j],
                          "aria-label": "기타 답변",
                          placeholder: "기타 답변",
                          ...(Ge ? { "data-testid": Ge } : {}),
                          onChange: (F) => {
                            D(""), d({ texts: y.map((de, B) => (B === j ? F.target.value : de)) });
                          },
                          onKeyDown: (F) => {
                            !i &&
                              F.key === "Enter" &&
                              !F.shiftKey &&
                              !F.nativeEvent.isComposing &&
                              F.keyCode !== 229 &&
                              (F.preventDefault(), J());
                          },
                        }),
                      }),
                  ],
                },
                j,
              ),
              e.jsxs("footer", {
                className: "replyActions",
                children: [
                  j > 0 &&
                    e.jsxs(NaraControls.Button, {
                      onClick: () => q(j - 1),
                      children: [e.jsx(dr, { size: 16 }), "이전"],
                    }),
                  v &&
                    e.jsx("small", {
                      role: "status",
                      children: S.multi ? "선택에 추가" : "입력한 답만 사용",
                    }),
                  e.jsx(NaraControls.Button, {
                    className: "replyContinue",
                    disabled: !H[j].length || (j === h.length - 1 && r),
                    onClick: J,
                    children:
                      j === h.length - 1
                        ? "답변 보내기"
                        : e.jsxs(e.Fragment, { children: ["다음", e.jsx(Bi, { size: 16 })] }),
                  }),
                ],
              }),
            ],
          }),
      ],
    }),
  });
}
const wo = [
  "updateEntry",
  "updates",
  "updateApp",
  "updateTools",
  "updateQuiet",
  "updateUnknown",
  "updateConfirm",
];
const KC = [
  ["중앙값", 420, 86],
  ["가장 느린 5%", 810, 154],
];
const JC = "대화 검색 속도";
const k9 = [
  "<section>",
  "  <h2>" + JC + "</h2>",
  "  <table>",
  "    <tr><th>측정값</th><th>개선 전</th><th>개선 후</th></tr>",
  ...KC.map(
    ([l, i, r]) => "    <tr><th>" + l + "</th><td>" + i + " ms</td><td>" + r + " ms</td></tr>",
  ),
  "  </table>",
  "  <p>대화 1만 건 · 같은 검색어로 20회 측정</p>",
  "</section>",
].join(`
`);
function N9() {
  const [l, i] = React.useState(!1),
    [r, c] = React.useState(!1),
    u = React.useRef(),
    d = React.useRef();
  React.useEffect(() => {
    if (!r) return;
    u.current.showModal();
    const x = (j) => {
      var p;
      j.key === "Escape" &&
        (j.preventDefault(), j.stopImmediatePropagation(), (p = u.current) == null || p.close());
    };
    return (
      window.addEventListener("keydown", x, !0), () => window.removeEventListener("keydown", x, !0)
    );
  }, [r]);
  const h = (x) =>
    e.jsxs("div", {
      className: "htmlResult",
      children: [
        e.jsxs("header", {
          children: [
            e.jsx(dk, { size: 17 }),
            e.jsx("b", { children: "search.html" }),
            e.jsx("span", { className: "grow" }),
            ["미리 보기", "원문"].map((j, p) =>
              e.jsx(NaraControls.Button, { "aria-pressed": l === !!p, onClick: () => i(!!p), children: j }, j),
            ),
            e.jsx(NaraControls.Button, {
              className: "fileZoom",
              ref: x ? null : d,
              onClick: () => (x ? u.current.close() : c(!0)),
              "aria-label": x ? "미리 보기 닫기" : "HTML 확대",
              title: x ? "닫기" : "확대",
              children: x ? e.jsx(or, { size: 17 }) : e.jsx(ck, { size: 16 }),
            }),
          ],
        }),
        l
          ? e.jsx("pre", { tabIndex: 0, children: k9 })
          : e.jsxs("section", {
              className: "htmlContent",
              children: [
                e.jsx("h2", { children: JC }),
                e.jsxs("table", {
                  children: [
                    e.jsx("thead", {
                      children: e.jsxs("tr", {
                        children: [
                          e.jsx("th", { children: "측정값" }),
                          e.jsx("th", { children: "개선 전" }),
                          e.jsx("th", { children: "개선 후" }),
                        ],
                      }),
                    }),
                    e.jsx("tbody", {
                      children: KC.map(([j, p, y]) =>
                        e.jsxs(
                          "tr",
                          {
                            children: [
                              e.jsx("th", { scope: "row", children: j }),
                              e.jsxs("td", { children: [p, " ms"] }),
                              e.jsx("td", { children: e.jsxs("strong", { children: [y, " ms"] }) }),
                            ],
                          },
                          j,
                        ),
                      ),
                    }),
                  ],
                }),
                e.jsx("p", { children: "대화 1만 건 · 같은 검색어로 20회 측정" }),
              ],
            }),
      ],
    });
  return e.jsxs(e.Fragment, {
    children: [
      h(!1),
      r &&
        e.jsx(NaraControls.Dialog, {
          className: "previewLarge",
          ref: u,
          "aria-label": "search.html 크게 보기",
          onClose: () => {
            var x;
            c(!1), (x = d.current) == null || x.focus({ preventScroll: !0 });
          },
          children: h(!0),
        }),
    ],
  });
}
function w9({ mode: l, blocked: i }) {
  const [r, c] = React.useState(l),
    [u, d] = React.useState(!1);
  if (
    (React.useEffect(() => {
      const x = (j) => {
        ["busy", "failed", "done", ""].includes(j.detail) && c(j.detail);
      };
      return (
        window.addEventListener("nara-compact", x),
        () => window.removeEventListener("nara-compact", x)
      );
    }, []),
    !r)
  )
    return null;
  const h = r === "busy";
  return e.jsxs("div", {
    className: "packing",
    children: [
      e.jsxs("div", {
        className: "packRow",
        children: [
          h
            ? e.jsx(bk, { size: 16 })
            : r === "failed"
              ? e.jsx(Tk, { size: 16 })
              : e.jsx(Zr, { size: 16 }),
          e.jsx("span", {
            role: "status",
            "aria-live": "polite",
            children: h
              ? "대화 압축 중"
              : r === "failed"
                ? "대화를 압축하지 못했어요"
                : "대화 압축 완료",
          }),
          r === "failed"
            ? e.jsx(NaraControls.Button, { disabled: i, onClick: () => c("busy"), children: "다시 시도" })
            : e.jsx(NaraControls.Button, {
                "aria-label": "압축 설명",
                "aria-expanded": u,
                onClick: () => d(!u),
                children: u ? e.jsx(Eu, { size: 15 }) : e.jsx(Er, { size: 15 }),
              }),
        ],
      }),
      u &&
        e.jsx("small", {
          children:
            "이전 대화를 요약해 다음 답변에 사용해요. 대화 기록과 작성 중인 글은 그대로 남아요.",
        }),
    ],
  });
}
const sentTimes = ["10:06", "10:26", "10:41", "10:58", "11:21", "11:48", "12:03", "12:18", "12:40", "12:53", "13:02", "13:08"];
const Ov = [
  [
    "긴 대화에서 먼저 뭘 확인할까?",
    "시간이 걸리는 구간부터 나눠서 볼게요. 대화를 여는 시간과 검색 시간을 따로 재겠습니다.",
    "오전 10:08",
  ],
  [
    "검색하는 동안 입력이 멈추지 않게 해 줘.",
    "검색을 취소해도 입력 중인 글과 커서 위치를 유지하도록 바꿨어요.",
    "오전 10:27",
  ],
  [
    "프로젝트별로 검색 결과를 나눠 줘.",
    "제목 아래에 프로젝트와 대화 날짜를 표시했어요. 현재 프로젝트만 보는 필터도 추가했습니다.",
    "오전 10:43",
  ],
  [
    "고정한 대화도 검색에 나오지?",
    "네. 검색 결과에 핀을 함께 표시해요. 고정을 해제해도 대화는 남아요.",
    "오전 11:01",
  ],
  [
    "전에 읽던 위치로 돌아갈 수 있어?",
    "질문으로 이동한 뒤 ‘원래 위치’로 돌아갈 수 있어요. 작성 중이던 메시지도 그대로 남겨 둡니다.",
    "오전 11:24",
  ],
  [
    "자주 보는 질문만 따로 모아 줘.",
    "질문에 북마크를 추가한 뒤 바로가기에서 ‘북마크’를 선택하면 돼요.",
    "오전 11:50",
  ],
  [
    "한글로 검색할 때도 확인해 줘.",
    "입력이 끝난 글자만 검색에 사용해요. 조합 중인 글자가 바뀌어도 결과 목록은 유지돼요.",
    "오후 12:05",
  ],
  [
    "연결이 끊기면 어떤 내용까지 볼 수 있어?",
    "마지막으로 불러온 대화는 계속 읽을 수 있어요. 다시 연결돼도 초안을 자동으로 보내지 않아요.",
    "오후 12:23",
  ],
  [
    "삭제한 메시지가 검색에 남지 않게 해 줘.",
    "메시지를 삭제할 때 색인도 함께 지워요. 이미 열린 검색 결과에서도 사라집니다.",
    "오후 12:42",
  ],
  [
    "같은 검색어로 다시 측정해 줘.",
    "대화 1만 건을 준비했어요. 같은 검색어로 20번 측정해서 중앙값과 느린 구간을 비교할게요.",
    "오후 12:55",
  ],
  [
    "대화가 많아지면 검색이 느려져. 어디서 시간이 걸리는지 봐줘.",
    "검색할 때마다 대화 본문을 전부 읽고 있었어요. 검색용 색인을 만들어서 같은 대화 1만 건으로 다시 측정했어요.",
    "오후 1:04",
  ],
  [
    "새로 쓴 대화도 바로 검색돼?",
    "네. 메시지를 저장할 때 색인도 같이 갱신해요. 새 메시지와 수정한 메시지는 바로 검색되고, 삭제한 메시지는 결과에서 빠져요.",
    "오후 1:09",
  ],
];
function qC({
  phone: l = !1,
  activity: i,
  botList: r,
  network: c,
  after: u,
  models,
  blocked: d,
  openPanel: h,
}) {
  const x = zr.includes(currentScreen),
    roomMode = urlParams.get("room") === "1",
    turnParam = urlParams.get("turns"),
    turnLimit =
      turnParam != null && /^\d+$/.test(turnParam) ? Math.min(Ov.length, Number(turnParam)) : null,
    baseJ = x
      ? [
          ...Ov.slice(0, -1),
          [
            "검색 결과를 다른 기기에서도 확인해 줘.",
            "어디서부터 확인할지 알려 주세요.",
            "오후 1:12",
          ],
        ]
      : Ov,
    j = turnLimit == null ? baseJ : baseJ.slice(0, turnLimit),
    lastIdx = Math.max(0, j.length - 1),
    hasRail = j.length >= 2,
    [touchOnly, setTouchOnly] = React.useState(
      () =>
        typeof matchMedia === "function" &&
        matchMedia("(hover: none) and (pointer: coarse)").matches,
    ),
    _tq = React.useEffect(() => {
      if (typeof matchMedia !== "function") return;
      const mq = matchMedia("(hover: none) and (pointer: coarse)"),
        sync = () => setTouchOnly(mq.matches);
      return (
        sync(),
        mq.addEventListener
          ? mq.addEventListener("change", sync)
          : mq.addListener && mq.addListener(sync),
        () => {
          mq.removeEventListener
            ? mq.removeEventListener("change", sync)
            : mq.removeListener && mq.removeListener(sync);
        }
      );
    }, []),
    railShown = !l && !touchOnly && hasRail,
    botName = (bi) => (r && r[bi] && r[bi][0]) || ["한결", "보리", "하루"][bi] || "봇",
    repliesOf = (L, re, pe, Be) =>
      !roomMode
        ? [[0, re, pe]]
        : Be === 1
          ? [
              [1, re, pe],
              [2, "모바일에서도 같은 기준으로 유지할게요.", pe],
            ]
          : Be === 4
            ? [
                [0, re, pe],
                [1, "북마크 필터와 초안 유지도 함께 확인했어요.", pe],
              ]
            : Be === 10
              ? [
                  [0, re, pe],
                  [1, "중복 검색은 색인으로 줄였어요.", pe],
                  [2, "측정 결과는 아래 표에 모았어요.", pe],
                ]
              : Be === 11
                ? [
                    [0, re, pe],
                    [1, "새 메시지와 수정 결과도 바로 반영돼요.", pe],
                  ]
                : [[Be % 3, re, pe]],
    [p, y] = React.useState(lastIdx),
    [g, S] = React.useState(
      (currentScreen === "jump" || currentScreen === "action949") && !l && !touchOnly && hasRail
        ? Math.min(4, lastIdx)
        : null,
    ),
    [v, k] = React.useState(!1),
    [A, z] = React.useState(!1),
    _lg = c.keep && c.keep.current && c.keep.current.log,
    [w, N] = React.useState(() => (_lg ? _lg.back : null)),
    [T, D] = React.useState(() => (_lg ? _lg.arrived : null)),
    [Z, H] = c.marks,
    U = React.useRef(),
    W = React.useRef(),
    q = React.useRef(),
    oe = React.useRef(),
    J = React.useRef(_lg ? _lg.stick : !0),
    jp = React.useRef(null),
    prevV = React.useRef(!1),
    prevU = React.useRef(u.length),
    _jumpSeq =
      (v &&
        !prevV.current &&
        (window.__naraJumpSeq = window.__naraEscSeq = (window.__naraEscSeq || 0) + 1),
      (prevV.current = v)),
    closeIndex = (rf = !1) => {
      var L;
      const pos = jp.current;
      (jp.current = null),
        k(!1),
        pos != null &&
          requestAnimationFrame(() => {
            U.current && (U.current.scrollTop = pos);
          }),
        rf && ((L = q.current) == null || L.focus({ preventScroll: !0 }));
    },
    [se, X] = React.useState(!1),
    [F, de] = React.useState(() => (_lg ? _lg.unread : !1)),
    [B, Y] = React.useState(1),
    logRef = React.useRef({ unread: F, back: w, arrived: T, uLen: u.length }),
    _syncLg =
      ((logRef.current.unread = F),
      (logRef.current.back = w),
      (logRef.current.arrived = T),
      (logRef.current.uLen = u.length)),
    _saveLg = (tv) => {
      if (!c.keep || !c.keep.current) return;
      const el = U.current,
        pt = c.keep.current.log ? c.keep.current.log.top : 0;
      c.keep.current.log = {
        top: tv !== void 0 ? tv : el && el.scrollHeight > 0 ? el.scrollTop : pt,
        stick: J.current,
        unread: logRef.current.unread,
        back: logRef.current.back,
        arrived: logRef.current.arrived,
        uLen: logRef.current.uLen,
      };
    },
    latestY = (L) => {
      const row = L.querySelector("article > .mine + .naraMineCopyRow:last-child");
      return row && L.clientHeight < row.offsetHeight + row.previousElementSibling.offsetHeight
        ? L.scrollHeight - L.clientHeight - row.offsetHeight
        : L.scrollHeight;
    },
    Q = () => {
      const L = U.current;
      (L.scrollTop = latestY(L)),
        (jp.current = null),
        N(null),
        D(null),
        (J.current = !0),
        de(!1),
        ce();
    },
    ee = j.map((L, re) => re).filter((L) => !A || Z.includes(L)),
    ce = () => {
      const L = U.current;
      if (!L) return;
      const re = L.scrollTop + L.clientHeight >= L.scrollHeight - 48,
        pe = Math.max(0, L.scrollHeight - L.clientHeight - L.scrollTop);
      (J.current = re),
        re && de(!1),
        X((Xe) => pe >= 160 || (Xe && pe > 48)),
        Y(Math.max(0, Math.min(1, L.scrollTop / Math.max(1, L.scrollHeight - L.clientHeight))));
      const Be = L.getBoundingClientRect().top + L.clientHeight * 0.28,
        Ke =
          Array.from(L.querySelectorAll("[data-exchange]")).filter(
            (Xe) => Xe.getBoundingClientRect().top <= Be,
          ).length - 1;
      y(re ? lastIdx : Math.max(0, Ke)), L.scrollHeight > 0 && _saveLg(L.scrollTop);
    };
  React.useEffect(() => {
    const L = U.current,
      sv = c.keep && c.keep.current && c.keep.current.log,
      re = () => {
        J.current && (L.scrollTop = latestY(L)), ce();
      },
      pe = new ResizeObserver(re);
    return (
      pe.observe(L),
      pe.observe(L.querySelector("article")),
      sv
        ? ((J.current = sv.stick),
          u.length > sv.uLen ? Q() : ((L.scrollTop = sv.stick ? latestY(L) : sv.top), ce()))
        : (re(),
          currentScreen === "rendered" &&
            (L.querySelector(".htmlResult").scrollIntoView({ block: "center" }), ce()),
          currentScreen === "reading" &&
            ((L.scrollTop = Math.max(0, L.scrollHeight - L.clientHeight - 360)),
            ce(),
            de(!0),
            (logRef.current.unread = !0),
            _saveLg(L.scrollTop))),
      () => {
        pe.disconnect(), L.scrollHeight > 0 && _saveLg(L.scrollTop);
      }
    );
  }, []),
    React.useLayoutEffect(() => {
      if (!v && g == null) return;
      const wrap = U.current.closest(".historyWrap"),
        sync = () => {
          if (wrap.dataset.naraRailHidden !== "true") return;
          S(null);
          if (v) closeIndex(!1);
        },
        observer = new MutationObserver(sync);
      observer.observe(wrap, { attributes: !0, attributeFilter: ["data-nara-rail-hidden"] });
      sync();
      return () => observer.disconnect();
    }, [v, g]),
    React.useEffect(() => {
      _saveLg();
    }, [F, w, T, u.length]),
    React.useEffect(() => {
      u.length > prevU.current && Q(), (prevU.current = u.length);
    }, [u.length]),
    React.useEffect(() => {
      if (!models.pending && !models.records.length) return;
      const frame = requestAnimationFrame(() => {
        if (U.current && (models.pending || J.current)) Q();
      });
      return () => cancelAnimationFrame(frame);
    }, [models.pending]),
    React.useEffect(() => {
      var re, pe;
      v &&
        ((pe = (re = oe.current) == null ? void 0 : re.querySelector("button")) == null ||
          pe.focus({ preventScroll: !0 }));
      const L = (Be) => {
        Be.key === "Escape" &&
          (S(null), v && (Be.preventDefault(), Be.stopPropagation(), closeIndex(!0)));
      };
      return (
        window.addEventListener("keydown", L), () => window.removeEventListener("keydown", L)
      );
    }, [v]);
  const O = (L) => {
      const re = U.current;
      const saved = jp.current ?? re.scrollTop;
      (jp.current = null), w || N({ pos: saved, index: p });
      const pe = re.querySelector('[data-exchange="' + L + '"]');
      S(null),
        k(!1),
        D(L),
        (re.scrollTop += pe.getBoundingClientRect().top - re.getBoundingClientRect().top - 18),
        pe.focus({ preventScroll: !0 }),
        x &&
          L === lastIdx &&
          !c.answers[0].submitted &&
          (c.answers[1]({ fold: !1 }),
          requestAnimationFrame(() => {
            var Be;
            return (Be = document.querySelector(".replyDock .replyHead button")) == null
              ? void 0
              : Be.focus({ preventScroll: !0 });
          }));
    },
    ne = () => {
      var L;
      const pos = w.pos;
      (jp.current = null),
        (U.current.scrollTop = pos),
        N(null),
        D(null),
        S(null),
        requestAnimationFrame(() => {
          U.current && (U.current.scrollTop = pos);
        }),
        (L = q.current) == null || L.focus({ preventScroll: !0 });
    },
    ie = (L) =>
      e.jsx(Button, {
        size: 16,
        className: "keepMark",
        "data-testid": "turn-rail-bookmark-btn",
        icon: nk,
        title: Z.includes(L) ? "북마크 해제" : "북마크 추가",
        "aria-pressed": Z.includes(L),
        disabled: d,
        onClick: () => H((re) => (re.includes(L) ? re.filter((pe) => pe !== L) : re.concat(L))),
      }),
    E = (L) => {
      const names = Array.from(
          new Set(repliesOf(j[L][0], j[L][1], j[L][2], L).map(([bi]) => botName(bi))),
        ),
        pv =
          x && L === lastIdx
            ? c.answers[0].submitted
              ? pm()
                ? currentScreen === "answerSettled" ? "다른 창에서 답변 완료" : "닫힌 질문"
                : "답변 완료"
              : "답변 대기 · " + QC().L[c.answers[0].current].q
            : j[L][1];
      return e.jsxs(e.Fragment, {
        children: [
          e.jsx("b", { children: j[L][0] }),
          e.jsx("small", { children: names.join(", ") + " · " + pv }),
        ],
      });
    };
  return e.jsxs("div", {
    className: joinClasses("historyWrap", l && "historySmall"),
    onMouseDownCapture:event=>{
      if (l && event.button===0 && event.target.closest("button") &&
        event.currentTarget.closest(".phoneMain")?.querySelector(".phonewrite textarea:focus")) event.preventDefault();
    },
    children: [
      e.jsxs("div", {
        className: "historyHead",
        children: [
          hasRail &&
            e.jsxs(NaraControls.Button, {
              ref: q,
              "data-testid": "turn-rail-mobile-trigger",
              "aria-label": "대화 바로가기",
              "aria-expanded": v,
              onClick: () => {
                S(null),
                  v ? closeIndex(!1) : (U.current && (jp.current = U.current.scrollTop), k(!0));
              },
              children: [
                e.jsx(mk, { size: 16 }),
                "바로가기",
                e.jsxs("span", { children: [p + 1, " / ", j.length] }),
                e.jsx(Er, { size: 13 }),
              ],
            }),
          w &&
            e.jsx(Button, {
              "data-testid": "turn-rail-back-btn",
              icon: rk,
              onClick: ne,
              children: "원래 위치",
            }),
        ],
      }),
      e.jsx("div", {
        className: "scroll historyLog",
        ref: U,
        "aria-label": "대화 내용",
        tabIndex: 0,
        onScroll: ce,
        children: e.jsxs("article", {
          children: [
            j.map(([L, re, pe], Be) =>
              e.jsxs(
                "div",
                {
                  tabIndex: -1,
                  className: joinClasses("turnPair", T === Be && "arrived"),
                  "data-exchange": Be,
                  children: [
                    e.jsx(SentMessage, { text: L, sentAt: sentTimes[Be] }),
                    repliesOf(L, re, pe, Be).map(([bi, rt, tm], ri) =>
                      e.jsxs(
                        "div",
                        {
                          className: "response",
                          children: [
                            e.jsxs("div", {
                              className: "speaker",
                              children: [
                                e.jsx(BotFace, { preset: resolveBotPreset(r, bi) }),
                                botName(bi),
                                e.jsx("time", { children: tm }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "prose",
                              children: [
                                e.jsx("p", { children: rt }),
                                ri === 0 && Be === 10 && e.jsx(N9, {}),
                                ri === 0 &&
                                  !x &&
                                  Be === 11 &&
                                  !l &&
                                  e.jsxs(Button, {
                                    className: "diffLink",
                                    icon: Fc,
                                    onClick: () => h(0),
                                    children: [
                                      "변경 파일 2개 ",
                                      e.jsx("span", { className: "positive", children: "+38" }),
                                      e.jsx("span", { className: "negative", children: "−12" }),
                                      e.jsx("span", { className: "grow" }),
                                      e.jsx("small", { children: "검토" }),
                                      e.jsx(Bi, { size: 15 }),
                                    ],
                                  }),
                                ri === 0 &&
                                  !x &&
                                  Be === 11 &&
                                  e.jsxs("div", {
                                    className: "verified",
                                    children: [e.jsx(Zr, { size: 15 }), "검색 테스트 8개 통과"],
                                  }),
                              ],
                            }),
                          ],
                        },
                        bi + "-" + ri,
                      ),
                    ),
                  ],
                },
                Be,
              ),
            ),
            x &&
              c.answers[0].submitted &&
              u
                .slice(0, c.answers[0].at)
                .map((L, re) => e.jsx(SentMessage, L, "before" + re)),
            x &&
              c.answers[0].submitted &&
              (pm() ? e.jsx("div", { className: "replyClosed", children: c.answers[0].submitted })
                : e.jsx(SentMessage, { className: "replySent", text: c.answers[0].submitted, sentAt: c.answers[0].sentAt })),
            e.jsx(AssistantExamples.Chat, { network: c, models, write: c.share, draft: c.shared, blocked: d }),
            c.threadActivity && e.jsx(ThreadActivity.Transcript, { model:c.threadActivity }),
            e.jsx(ConversationTail, {
              messages: x && c.answers[0].submitted ? u.slice(c.answers[0].at) : u,
              offset: x && c.answers[0].submitted ? c.answers[0].at : 0,
              models,
              blocked: d,
            }),
          ],
        }),
      }),
      e.jsx("div", {
        className: "readPosition",
        role: "progressbar",
        "aria-label": "대화 스크롤 위치",
        "aria-valuenow": Math.round(100 * B),
        children: e.jsx("i", {
          style: { top: B * 100 + "%", transform: "translateY(-" + B * 100 + "%)" },
        }),
      }),
      l &&
        !v &&
        (!zr.includes(currentScreen) || c.answers[0].submitted || c.answers[0].fold) &&
        e.jsxs("div", {
          className: "activityRow",
          "data-away": se || F,
          children: [
            i,
            e.jsx("div", {
              className: "latestSlot",
              "data-unread": F,
              children: e.jsxs(NaraControls.Button, {
                className: "latestAction",
                "aria-label": F ? "새 응답 · 맨 아래로 이동" : "맨 아래로 이동",
                disabled: !se && !F,
                "aria-hidden": !se && !F,
                onClick: Q,
                children: [e.jsx(Uf, { size: 18 }), F && e.jsx("span", { children: "새 응답" })],
              }),
            }),
          ],
        }),
      !l &&
        (se || F) &&
        !v &&
        e.jsxs(NaraControls.Button, {
          className: "toLatest",
          onClick: Q,
          children: [e.jsx(Uf, { size: 16 }), F ? "새 메시지 · " : "", "맨 아래로"],
        }),
      e.jsx(w9, {
        blocked: d,
        mode: { packing: "busy", packingError: "failed", packed: "done" }[currentScreen],
      }),
      railShown &&
        e.jsxs("div", {
          className: "waypoints",
          ref: W,
          onMouseLeave: () => S(null),
          onBlur: (L) => {
            L.currentTarget.contains(L.relatedTarget) || S(null);
          },
          children: [
            e.jsx("div", {
              tabIndex: 0,
              role: "slider",
              "data-testid": "turn-rail-slider",
              "aria-label": "질문 미리 보기",
              "aria-orientation": "vertical",
              "aria-valuemin": 1,
              "aria-valuemax": j.length,
              "aria-valuenow": (g ?? p) + 1,
              "aria-valuetext": (j[g ?? p] || j[0] || [""])[0],
              onFocus: () => S(g ?? p),
              onKeyDown: (L) => {
                const re = g ?? p,
                  pe = { ArrowUp: re - 1, ArrowDown: re + 1, Home: 0, End: lastIdx }[L.key];
                pe != null && (L.preventDefault(), S(Math.max(0, Math.min(lastIdx, pe)))),
                  (L.key === "Enter" || L.key === " ") && (L.preventDefault(), O(re));
              },
              children: j.map((L, re) =>
                e.jsx(
                  "span",
                  {
                    "aria-hidden": !0,
                    className: joinClasses(
                      p === re && "here",
                      g === re && "hovered",
                      Z.includes(re) && "marked",
                    ),
                    onMouseEnter: () => S(re),
                    onClick: () => O(re),
                    children: e.jsx("i", {}),
                  },
                  re,
                ),
              ),
            }),
            g != null &&
              j[g] &&
              e.jsxs("div", {
                className: "questionPeek",
                "data-testid": "turn-rail-preview-card",
                style: { top: Math.min(74, Math.max(24, ((g + 0.5) / j.length) * 100)) + "%" },
                children: [
                  e.jsxs("div", {
                    className: "between",
                    children: [
                      e.jsxs("span", { children: ["질문 ", g + 1, " · ", j[g][2]] }),
                      ie(g),
                    ],
                  }),
                  e.jsx(NaraControls.Button, { onClick: () => O(g), children: E(g) }),
                ],
              }),
          ],
        }),
      v &&
        hasRail &&
        e.jsxs(e.Fragment, {
          children: [
            e.jsx(NaraControls.Button, {
              tabIndex: -1,
              className: "jumpShade",
              "data-testid": "turn-rail-mobile-backdrop",
              "aria-label": "바로가기 닫기",
              onClick: () => closeIndex(!0),
            }),
            e.jsxs("section", {
              ref: oe,
              className: "jumpIndex",
              "aria-label": "대화 바로가기 목록",
              children: [
                e.jsxs("div", {
                  className: "between",
                  children: [
                    e.jsxs("div", {
                      className: "line",
                      children: [
                        e.jsxs(Button, {
                          active: !A,
                          "aria-pressed": !A,
                          onClick: () => z(!1),
                          children: ["질문 전체 ", j.length],
                        }),
                        e.jsxs(Button, {
                          active: A,
                          "data-testid": "turn-rail-filter-bookmarked",
                          "aria-pressed": A,
                          onClick: () => z(!0),
                          children: ["북마크 ", Z.length],
                        }),
                      ],
                    }),
                    e.jsx(Button, {
                      "data-testid": "turn-rail-mobile-close",
                      title: "목록 닫기",
                      icon: or,
                      onClick: () => closeIndex(!0),
                    }),
                  ],
                }),
                e.jsxs(
                  "div",
                  {
                    children: [
                      ee.map((L) =>
                        e.jsxs(
                          "div",
                          {
                            className: joinClasses("indexedQuestion", p === L && "here"),
                            children: [
                              e.jsxs(NaraControls.Button, {
                                onClick: () => O(L),
                                children: [
                                  e.jsx("span", { children: L + 1 }),
                                  e.jsx("div", { children: E(L) }),
                                ],
                              }),
                              ie(L),
                            ],
                          },
                          L,
                        ),
                      ),
                      !ee.length &&
                        e.jsx("p", { children: "질문 옆의 북마크를 눌러 여기에 모아 보세요." }),
                    ],
                  },
                  String(A),
                ),
              ],
            }),
          ],
        }),
    ],
  });
}
const Zu = {
  name: "",
  task: "",
  time: "09:00",
  repeat: "매일",
  dayOfMonth: 1,
  zone: naraDeviceZone(),
  timezoneRule: "local",
  who: 0,
};
const XC = {
  ...Zu,
  name: "아침 코드 리뷰",
  task: "어제 열린 PR에서 검토가 필요한 변경을 정리해 줘.",
  who: 1,
  repeat: "매일",
  zone: "Asia/Seoul",
  timezoneRule: "legacy",
};
function $C({ time: l, repeat: i, zone: r, dayOfMonth: m, timezoneRule: tr }) {
  if (!l) return [];
  const mode =
    i === "평일"
      ? "weekday"
      : i === "매주 월요일"
        ? "weeklyMon"
        : i === "매월"
          ? "monthly"
          : "daily";
  const res = naraNextRunsV2(
    {
      mode,
      time: l,
      timezone: r || "Asia/Seoul",
      dayOfMonth: m ?? 1,
      timezoneRule: tr === "legacy" ? "legacy" : "local",
    },
    Date.now(),
  );
  return res.runs;
}
function M9({ draft: l, change: i, botList: r, blocked: c, onCancel: u, onSave: d, editing: h }) {
  const [x, j] = React.useState(""),
    [p, y] = React.useState(""),
    [g, S] = React.useState(""),
    v = (N) => {
      i({ ...l, ...N }), j(""), y("");
    },
    k = (N, T, D) =>
      e.jsxs(NaraControls.Label, {
        children: [
          T,
          e.jsx(NaraControls.Select, {
            value: l[N],
            onChange: (Z) => v({ [N]: Z.target.value }),
            children: D.map((Z) => {
              const val = typeof Z === "object" && Z !== null ? Z.value : Z,
                lb = typeof Z === "object" && Z !== null ? Z.label : Z;
              return e.jsx(NaraControls.Option, { value: val, children: lb }, val);
            }),
          }),
        ],
      }),
    A = $C(l),
    z = () => {
      const N = uD(g);
      if (N && N.ambiguous)
        return (
          v({ time: "" }),
          j("시각 표현이 모호해요. ‘자정’, ‘정오’ 또는 ‘00:00’처럼 정확히 적어 주세요.")
        );
      if (!N || !N.repeat || !N.hasTime || !N.hasTitle)
        return j("예시처럼 반복 주기, 시간, 할 일을 적어 주세요.");
      v({
        repeat: N.repeat,
        time: N.time,
        ...(N.dayOfMonth ? { dayOfMonth: N.dayOfMonth } : {}),
        task: N.title || g.trim(),
        name: l.name || N.title.slice(0, 22),
      }),
        y("아래 칸을 채웠어요. 내용을 확인해 주세요.");
    };
  function w() {
    if (!c) {
      if (!l.name.trim()) return j("일정 이름을 입력해 주세요.");
      if (!l.task.trim()) return j("실행할 작업을 입력해 주세요.");
      if (l.repeat === "매월") {
        const rawDm = String(l.dayOfMonth ?? "").trim(),
          dm = Number(rawDm);
        if (!/^\d+$/.test(rawDm) || !Number.isInteger(dm) || dm < 1 || dm > 31)
          return j("매월 일자는 1~31 사이로 입력해 주세요.");
      }
      if (!naraZoneValid(l.zone))
        return j("알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.");
      if (!l.time || !A.length) return j("실행 시간을 확인해 주세요.");
      d({
        ...l,
        dayOfMonth: l.repeat === "매월" ? Number(l.dayOfMonth) : l.dayOfMonth,
        name: l.name.trim(),
        task: l.task.trim(),
      });
    }
  }
  return e.jsxs("div", {
    className: "planPanel",
    children: [
      e.jsxs("div", {
        className: "between",
        children: [
          e.jsx(Button, { icon: dr, onClick: u, children: "반복 일정" }),
          e.jsx("small", { children: h ? "일정 편집" : "새 일정" }),
        ],
      }),
      e.jsxs("fieldset", {
        disabled: c,
        children: [
          !h &&
            e.jsxs("div", {
              className: "sayPlan",
              children: [
                e.jsxs(NaraControls.Label, {
                  children: [
                    "말로 채우기",
                    e.jsx(NaraControls.Input, {
                      "aria-label": "말로 채우기",
                      value: g,
                      placeholder: "평일 오전 9시에 새 이슈 정리하기",
                      onChange: (N) => S(N.target.value),
                      onKeyDown: (N) => {
                        N.key === "Enter" && !N.nativeEvent.isComposing && g.trim() && z();
                      },
                    }),
                  ],
                }),
                e.jsx(Button, {
                  className: "soft",
                  disabled: !g.trim(),
                  onClick: z,
                  children: "칸 채우기",
                }),
              ],
            }),
          p && e.jsx("small", { role: "status", children: p }),
          e.jsxs(NaraControls.Label, {
            children: [
              "일정 이름",
              e.jsx(NaraControls.Input, {
                placeholder: "예) 아침 코드 리뷰",
                value: l.name,
                onChange: (N) => v({ name: N.target.value }),
              }),
            ],
          }),
          e.jsxs(NaraControls.Label, {
            children: [
              "실행할 작업",
              e.jsx(NaraControls.Multiline, {
                rows: "3",
                placeholder: "봇에게 맡길 일을 적어 주세요.",
                value: l.task,
                onChange: (N) => v({ task: N.target.value }),
              }),
            ],
          }),
          e.jsxs("div", {
            className: "plannerGrid",
            children: [
              e.jsxs(NaraControls.Label, {
                children: [
                  "담당 봇",
                  e.jsx(NaraControls.Select, {
                    value: l.who,
                    onChange: (N) => v({ who: +N.target.value }),
                    children: r.map(([N], T) => e.jsx(NaraControls.Option, { value: T, children: N }, T)),
                  }),
                ],
              }),
              k("repeat", "반복", ["매일", "평일", "매주 월요일", "매월"]),
              l.repeat === "매월" &&
                e.jsxs(NaraControls.Label, {
                  children: [
                    "매월 일자",
                    e.jsx(NaraControls.Input, {
                      type: "number",
                      min: 1,
                      max: 31,
                      value: l.dayOfMonth ?? "",
                      onChange: (N) => v({ dayOfMonth: N.target.value }),
                    }),
                  ],
                }),
              e.jsxs(NaraControls.Label, {
                children: [
                  "실행 시간",
                  e.jsx(NaraControls.Input, {
                    type: "time",
                    value: l.time,
                    onChange: (N) => v({ time: N.target.value }),
                  }),
                ],
              }),
              k("zone", "시간대", naraZoneOpts(l.zone)),
              h &&
                k("timezoneRule", "계산 규칙", [
                  { value: "legacy", label: "기존 규칙 (보존)" },
                  { value: "local", label: "지역 시간대 (전환)" },
                ]),
            ],
          }),
          e.jsx("small", {
            children: h
              ? "원문과 실행 이력은 유지되며 규칙을 직접 바꿀 때만 놓친 실행 재실행 없이 다음 시각부터 맞춥니다."
              : `${naraZoneLabel(l.zone)} (${l.zone}) · 새 예약은 기기 시간대를 기본 제안하며 지역 시간대 규칙으로 저장해요.`,
          }),
          (!h || l.timezoneRule === "local") &&
            naraZoneDstNote(l.zone) &&
            e.jsx("small", { children: naraZoneDstNote(l.zone) }),
          e.jsxs("div", {
            className: "nextRuns",
            children: [
              e.jsxs("div", {
                className: "line",
                children: [e.jsx(lk, { size: 16 }), e.jsx("b", { children: "다음 실행 미리보기" })],
              }),
              A.length
                ? A.map((N) => e.jsx("span", { children: N }, N))
                : e.jsx("small", {
                    role: "alert",
                    children: naraZoneValid(l.zone)
                      ? "표현식을 확인해 주세요"
                      : "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.",
                  }),
            ],
          }),
        ],
      }),
      x && e.jsx("p", { role: "alert", children: x }),
      e.jsxs("div", {
        className: "planSave",
        children: [
          e.jsx("small", {
            children: h ? "저장해도 켜짐 상태는 그대로예요." : "처음에는 일시정지 상태로 저장해요.",
          }),
          e.jsxs("div", {
            className: "line",
            children: [
              e.jsx(Button, { onClick: u, children: "취소" }),
              e.jsx(Button, {
                className: "primary",
                disabled: c,
                onClick: w,
                children: h ? "변경 저장" : "일정 만들기",
              }),
            ],
          }),
        ],
      }),
    ],
  });
}
function _C({ network: l, botList: i, blocked: r }) {
  const [c, u] = l.plans,
    [d, h] = React.useState(
      currentScreen === "scheduleNew"
        ? "create"
        : currentScreen === "scheduleDetail" || currentScreen === "schedulePaused"
          ? 0
          : "list",
    ),
    [x, j] = React.useState(
      currentScreen === "scheduleNew"
        ? { ...XC, name: "아침 변경 요약", zone: naraDeviceZone(), timezoneRule: "local" }
        : Zu,
    ),
    [p, y] = React.useState(!1),
    g = i.map(([v]) => v),
    S = c[d];
  return d === "create" || p
    ? e.jsx(M9, {
        draft: x,
        change: j,
        botList: i,
        blocked: r,
        editing: p,
        onCancel: () => {
          p ? y(!1) : h("list");
        },
        onSave: (v) => {
          p
            ? (u(c.map((k, A) => (A === d ? { ...v, paused: k.paused } : k))), y(!1))
            : (u([{ ...v, paused: !0 }, ...c]), h(0));
        },
      })
    : S
      ? e.jsxs("div", {
          className: "planPanel",
          children: [
            e.jsxs("div", {
              className: "between",
              children: [
                e.jsx(Button, { icon: dr, onClick: () => h("list"), children: "반복 일정" }),
                e.jsx(Button, {
                  disabled: r,
                  onClick: () => {
                    j(S), y(!0);
                  },
                  children: "편집",
                }),
              ],
            }),
            e.jsx("h2", { children: S.name }),
            e.jsxs("small", {
              children: [
                g[S.who],
                " · ",
                S.repeat === "매월" ? `매월 ${S.dayOfMonth || 1}일` : S.repeat,
                " ",
                S.time,
                " · ",
                naraZoneLabel(S.zone),
                " (",
                S.zone,
                ") · ",
                naraRuleLabel(S.timezoneRule || "legacy"),
              ],
            }),
            e.jsx("p", {
              children: e.jsx("small", {
                children:
                  S.zone === "Asia/Seoul"
                    ? "다른 지역의 컴퓨터·브라우저에서도 한국 시간(서울) 기준으로 실행돼요."
                    : "다른 지역의 컴퓨터·브라우저에서도 선택한 지역 시각 기준으로 실행돼요.",
              }),
            }),
            S.timezoneRule === "local" &&
              naraZoneDstNote(S.zone) &&
              e.jsx("p", { children: e.jsx("small", { children: naraZoneDstNote(S.zone) }) }),
            SettingsSection(
              "시간대 계산 규칙",
              e.jsx(SettingRow, {
                title: naraRuleLabel(S.timezoneRule || "legacy"),
                sub:
                  (S.timezoneRule || "legacy") === "legacy"
                    ? "기존 원문·실행 이력·커서를 유지해요. 전환하면 놓친 실행 재실행 없이 다음 시각부터 맞춰요."
                    : "공통 지역 시각을 사용해요. 기존 규칙으로 되돌릴 때도 놓친 실행은 재실행하지 않아요.",
                children: e.jsx(Button, {
                  disabled: r,
                  className: "soft",
                  onClick: () =>
                    u(
                      c.map((v, k) =>
                        k === d
                          ? {
                              ...v,
                              timezoneRule:
                                (v.timezoneRule || "legacy") === "legacy" ? "local" : "legacy",
                            }
                          : v,
                      ),
                    ),
                  children:
                    (S.timezoneRule || "legacy") === "legacy"
                      ? "지역 시간대로 전환"
                      : "기존 규칙으로 되돌리기",
                }),
              }),
            ),
            SettingsSection("실행할 작업", e.jsx("p", { children: S.task })),
            SettingsSection(
              "일정 상태",
              e.jsx(SettingRow, {
                title: S.paused ? "일시정지됨" : "예약 실행 켜짐",
                sub: S.paused
                  ? "켜면 다음 예약 시각부터 실행해요."
                  : "일시정지해도 진행 중인 작업은 계속돼요.",
                children: e.jsx(Button, {
                  disabled: r,
                  className: "soft pauseOne",
                  icon: S.paused ? gI : jI,
                  onClick: () => u(c.map((v, k) => (k === d ? { ...v, paused: !v.paused } : v))),
                  children: S.paused ? "다시 켜기" : "일시정지",
                }),
              }),
            ),
            SettingsSection(
              "실행 기록",
              e.jsxs(e.Fragment, {
                children: [
                  e.jsx(SettingRow, {
                    title: "최근 실행",
                    children: S.history || "아직 실행하지 않음",
                  }),
                  e.jsx(SettingRow, {
                    title: "다음 실행",
                    children: S.paused ? "예약 보류" : $C(S)[0],
                  }),
                ],
              }),
            ),
            SettingsSection(
              "다음 3회 미리보기",
              e.jsx(e.Fragment, {
                children: $C(S).map((rn, idx) =>
                  e.jsx(SettingRow, { title: `${idx + 1}회`, children: rn }, rn),
                ),
              }),
            ),
          ],
        })
      : e.jsxs("div", {
          className: "planPanel",
          children: [
            e.jsx("small", {
              children:
                "목표 시안(#4398 A) · 다른 지역 기기에서도 직접 고른 한국 시간(서울) 기준으로 실행돼요. 기존 미전환 예약은 기존 규칙을 유지해요.",
            }),
            e.jsx(ThreadActivity.Settings, {network:l,blocked:r}),
            SettingsSection(
              "반복 일정",
              c.map((v, k) =>
                e.jsx(
                  SettingRow,
                  {
                    icon: Tu,
                    title: v.name,
                    sub:
                      g[v.who] +
                      " · " +
                      (v.repeat === "매월" ? `매월 ${v.dayOfMonth || 1}일` : v.repeat) +
                      " " +
                      v.time +
                      " · " +
                      naraZoneLabel(v.zone) +
                      " · " +
                      naraRuleLabel(v.timezoneRule || "legacy"),
                    onClick: () => h(k),
                    children: e.jsx("span", {
                      className: v.paused ? "muted" : "okay",
                      children: v.paused ? "일시정지" : "예약됨",
                    }),
                  },
                  k,
                ),
              ),
              e.jsx(Button, {
                disabled: r,
                icon: Sa,
                className: "soft",
                onClick: () => {
                  j({ ...Zu, zone: naraDeviceZone(), timezoneRule: "local" }), h("create");
                },
                children: "새 일정",
              }),
            ),
          ],
        });
}
const A9 = [
  [
    "기기 연결 승인",
    "iPhone · 이 프로젝트만",
    "이 기기에서 현재 프로젝트의 대화를 읽도록 허용할까요? 다른 프로젝트와 전원 제어는 포함되지 않아요.",
    sa,
  ],
  [
    "변경 파일 검토",
    "agentflow-desk · 파일 2개",
    "검색 색인과 테스트 파일을 변경할까요? 검색 결과가 새 대화까지 포함하도록 수정해요.",
    Fc,
  ],
  [
    "외부 발송 확인",
    "개발팀 · 주간 보고서",
    "이번 주 작업 요약을 개발팀에 보낼까요? 첨부 파일과 원본 대화는 보내지 않아요.",
    bx,
  ],
];
function D9() {
  const [l, i] = React.useState({}),
    [r, c] = React.useState(A9),
    [u, d] = React.useState({});
  return { queue: r, save: c, files: l, update: i, history: u, saveHistory: d };
}
function e1(l, i) {
  const r = l.demo;
  return { file: r.files[i] || "", changeFile: (d) => r.update((h) => ({ ...h, [i]: d })) };
}
function Pm({ file: l, changeFile: i, blocked: r }) {
  return l
    ? e.jsxs("div", {
        className: "inputChip",
        children: [
          e.jsx(gd, { size: 16 }),
          e.jsx("b", { children: l }),
          e.jsx(Button, { title: "첨부 제거", icon: or, disabled: r, onClick: () => i("") }),
        ],
      })
    : null;
}
function t1({
  view: l,
  dismiss: i,
  network: r,
  write: c,
  draft: u,
  composer: d,
  detail: h,
  values: vo = {},
}) {
  React.useEffect(() => {
    if (l === "listen") {
      urlParams.delete("recording");
      urlParams.delete("voiceCase");
    }
  }, [l]);
  const [x, j] = React.useState(""),
    [p, y] = React.useState(() => l === "listen" ? NaraVoiceInput.initial() : "intro"),
    [g, S] = React.useState("변경한 파일 두 개를 함께 검토해 줘."),
    v = React.useState(null),
    [k, A] = h || v,
    [z, w] = React.useState(""),
    {
      blocked: N,
      demo: { queue: T, save: D },
    } = r,
    Z = (J) => () => {
      N || J();
    },
    H = T.find((J) => J[0] === k),
    U = (J) =>
      Z(() => {
        D((se) => se.filter((X) => X[0] !== k)), w(k + " · " + J), A(null);
      }),
    { file: W, changeFile: q } = d,
    oe = (J) =>
      Z(() => {
        q(J), i();
      });
  React.useEffect(() => {
    N && p === "recording" && y("intro");
  }, [N, p]);
  return l === "inbox"
    ? e.jsx("div", {
        className: "inputProof",
        "data-purpose": l,
        children: H
          ? e.jsxs(e.Fragment, {
              children: [
                e.jsx(Button, { icon: dr, onClick: () => A(null), children: "목록으로" }),
                e.jsx(SettingRow, { title: H[0], icon: H[3], sub: H[1] }),
                e.jsx("p", { children: H[2] }),
                e.jsx("small", { children: "이 시안에서는 예시 요청만 처리해요." }),
                e.jsxs("div", {
                  className: "proofActions",
                  children: [
                    e.jsx(Button, { disabled: N, onClick: U("거절함"), children: "거절" }),
                    e.jsx(Button, {
                      disabled: N,
                      onClick: U("승인함"),
                      className: "primary",
                      children: "승인",
                    }),
                  ],
                }),
              ],
            })
          : e.jsxs(e.Fragment, {
              children: [
                e.jsxs("div", {
                  className: "between",
                  children: [
                    e.jsx("h3", { children: "확인할 요청" }),
                    e.jsxs("small", { children: [T.length, "건"] }),
                  ],
                }),
                T.length
                  ? e.jsx("div", {
                      className: "proofRows",
                      children: T.map(([J, se, , X]) =>
                        e.jsx(
                          SettingRow,
                          {
                            title: J,
                            sub: se,
                            icon: X,
                            onClick: () => {
                              w(""), A(J);
                            },
                          },
                          J,
                        ),
                      ),
                    })
                  : e.jsxs("div", {
                      className: "proofEmpty",
                      children: [
                        e.jsx(Zr, { size: 32 }),
                        e.jsx("b", { children: "모두 확인했어요" }),
                        e.jsx("small", { children: "새 요청이 오면 여기에 표시돼요." }),
                      ],
                    }),
                e.jsx("small", { role: "status", children: z }),
              ],
            }),
      })
    : e.jsx("div", {
        className: "inputProof",
        "data-purpose": l,
        children:
          l === "attach"
            ? e.jsxs(e.Fragment, {
                children: [
                  e.jsx("p", {
                    children: "대화에 넣을 예시 파일을 골라 주세요. 실제 파일은 전송되지 않아요.",
                  }),
                  W && e.jsx(Pm, { ...d, blocked: N }),
                  e.jsxs("fieldset", {
                    disabled: N,
                    className: "proofRows",
                    children: [
                      e.jsx(SettingRow, {
                        title: "검색 결과.png",
                        sub: "이미지 · 184 KB",
                        icon: gd,
                        onClick: oe("검색 결과.png"),
                      }),
                      e.jsx(SettingRow, {
                        title: "변경 기록.txt",
                        sub: "텍스트 · 3 KB",
                        icon: Fc,
                        onClick: oe("변경 기록.txt"),
                      }),
                      e.jsx(SettingRow, {
                        title: "설치 파일.exe",
                        sub: "실행 파일 · 8 MB",
                        icon: gd,
                        onClick: Z(() =>
                          j("실행 파일은 첨부할 수 없어요. 이미지나 텍스트 파일을 골라 주세요."),
                        ),
                      }),
                    ],
                  }),
                  x && e.jsx("p", { role: "alert", children: x }),
                  e.jsx("div", {
                    className: "proofActions",
                    children: e.jsx(Button, { onClick: i, children: "취소" }),
                  }),
                ],
              })
            : p === "first"
              ? e.jsx(NaraVoiceInput.FirstUse, { close: i, start: Z(() => y("intro")), blocked: N })
            : p === "recording" && N
              ? e.jsx(Button, { onClick: i, children: "취소" })
              : p === "recording"
                ? e.jsxs(e.Fragment, {
                    children: [
                      e.jsx(NaraComposer, {
                        theme: d.theme,
                        voice: { cancel: i, finish: Z(() => y("ready")) },
                        disabled: N,
                      }),
                      e.jsx("small", {
                        children: "예시 음파입니다. 실제 마이크는 사용하지 않아요.",
                      }),
                    ],
                  })
                : e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs("div", {
                        className: "voiceSample",
                        children: [
                          e.jsx(fx, { size: 23 }),
                          e.jsx("b", {
                            children:
                              p === "intro"
                                ? "마이크 사용 권한"
                                : p === "denied"
                                  ? "마이크 사용이 차단됐어요"
                                  : "받아쓴 내용",
                          }),
                        ],
                      }),
                      p === "ready"
                        ? e.jsxs(NaraControls.Label, {
                            children: [
                              "초안에 추가할 내용",
                              e.jsx(NaraControls.Multiline, {
                                "aria-label": "받아쓴 내용",
                                value: g,
                                onChange: (J) => S(J.target.value),
                                disabled: N,
                              }),
                            ],
                          })
                        : e.jsx("p", {
                            children:
                              p === "intro"
                                ? "음성을 글로 바꾸려면 마이크 권한이 필요해요."
                                : "권한을 허용한 뒤 다시 시도하거나 직접 입력해 주세요.",
                          }),
                      p === "intro" && !NaraVoiceInput.locationText() &&
                        (() => {
                          const _w = urlParams.has("web") || urlParams.get("phone") === "web",
                            _e =
                              vo._vEngine ??
                              (urlParams.get("state") === "edge" ? "local" : "browser"),
                            _m = vo._vModel ?? "base.en",
                            _lg = vo._vLang ?? (urlParams.get("state") === "edge" ? "ko" : "auto");
                          return e.jsx("small", {
                            children: _w
                              ? _e === "browser"
                                ? "처리 위치: 브라우저 음성 기능 (기기 내 전용 미보장 · 음성이 브라우저 제공자 서버로 전달될 수 있어요)"
                                : _e === "local"
                                  ? "처리 위치: 연결한 서버 · 로컬 Whisper (" +
                                    _m +
                                    (_m.endsWith(".en") ? " · 영어 전용" : " · 다국어") +
                                    (_m.endsWith(".en") && _lg === "ko"
                                      ? " — 한국어는 녹음 전 다국어 모델 선택 권장"
                                      : "") +
                                    " · 자동 다운로드·유료 호출 0건)"
                                  : "처리 위치: 외부 제공자 · " +
                                    (_e === "openai" ? "OpenAI" : "ElevenLabs") +
                                    " (기기와 연결 서버를 벗어남 · 유료 호출)"
                              : "처리 위치: 이 Mac 기기 내 도우미 (기기 밖 전송 없음 · 시스템 언어 따름)",
                          });
                        })(),
                      p === "ready" &&
                        e.jsx("small", {
                          children:
                            "대화 이동·계정 철회 뒤 도착한 늦은 인식문은 초안에 넣지 않아요. 실제 한국어 정확도는 별도 미확인이에요.",
                        }),
                      e.jsx("small", { children: "실제 마이크와 녹음을 사용하지 않는 예시예요." }),
                      e.jsxs("div", {
                        className: "proofActions",
                        children: [
                          e.jsx(Button, { onClick: i, children: "취소" }),
                          p === "intro"
                            ? e.jsxs(e.Fragment, {
                                children: [
                                  e.jsx(Button, {
                                    disabled: N,
                                    onClick: Z(() => y("denied")),
                                    children: "거부",
                                  }),
                                  e.jsx(Button, {
                                    className: "primary",
                                    disabled: N,
                                    onClick: Z(() => y(NaraVoiceInput.allow())),
                                    children: "허용",
                                  }),
                                ],
                              })
                            : p === "denied"
                              ? e.jsx(Button, {
                                  className: "primary",
                                  disabled: N,
                                  onClick: Z(() => y("intro")),
                                  children: "다시 시도",
                                })
                              : e.jsx(Button, {
                                  className: "primary",
                                  disabled: N || !g.trim(),
                                  onClick: Z(() => {
                                    c(u + (u && !/\s$/.test(u) ? " " : "") + g.trim()), i();
                                  }),
                                  children: "초안에 추가",
                                }),
                        ],
                      }),
                    ],
                  }),
      });
}
