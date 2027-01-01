function workboardPreview(line) {
  const state = urlParams.get("workboardCase") || "normal";
  const target = {
    458: state === "cleanup" ? 418 : 412,
    460: ["unverified","merged"].includes(state) ? 423 : 409,
    461: 420, 462: 420, 463: 421,
    464: state === "uncertain" ? 425 : 423,
    465: state === "localLink" ? 426 : 423,
    466: state === "run" ? 420 : 419, 467: 418, 468: 420, 771: 420, 772: 420,
  }[line];
  const notes = {
    locked:"다른 작업이 끝나면 변경할 수 있어요.",
    processing:line===461?"같은 작업의 취소 요청을 처리하고 있어요.":"요청을 처리하고 있어요.",
    disconnect:"연결이 끊겼어요. 다시 연결하면 요청을 확인할 수 있어요.",
    unverified:"작업 완료를 확인하지 못했어요.",
  };
  const rows = target ? Ww.filter(item => item.key === "AF-"+target).map(item=>({
    ...item,
    status:state === "merged" || (line===460 && state === "unverified") ? "MERGED" : item.status,
    verified:item.verified && state!=="unverified",
  })) : Ww;
  return {
    rows, note:notes[state], disabled:["locked","processing","disconnect"].includes(state),
    notice:line===462, cancel:line===461 ? {target:rows[0].key, state:state==="unknown"?"unknown":"rejected", attempts:1} : null,
  };
}
function qw({ line: l }) {
  const i = Qw(l),
    [board] = React.useState(() => workboardPreview(Number(l))),
    [r, c] = React.useState(i.section),
    [u, d] = React.useState(""),
    [h, x] = React.useState("info"),
    j = (G, _e = "info") => {
      d(G), x(_e);
    },
    [p, y] = React.useState(board.rows),
    [g, S] = React.useState(board.notice),
    [v, k] = React.useState(board.cancel),
    [A, z] = React.useState(1),
    [w, N] = React.useState(!!i.wtOpen),
    [T, D] = React.useState(".worktrees/af-420"),
    [Z, H] = React.useState(!i.wtFailed),
    [U, W] = React.useState(
      i.wtFailed ? "대상 정보를 확인하지 못했습니다. 다시 확인해 주세요." : "",
    ),
    [q, oe] = React.useState(!1),
    [J, se] = React.useState(!1),
    [X, F] = React.useState(""),
    [de, B] = React.useState(i.startMode || "task"),
    [Y, Q] = React.useState(!0),
    [ee, ce] = React.useState(""),
    [O, ne] = React.useState(""),
    [ie, E] = React.useState(""),
    [L, re] = React.useState("standard"),
    [pe, Be] = React.useState("claude"),
    [Ke, Xe] = React.useState("claude-sonnet-4"),
    [Ge, De] = React.useState("medium"),
    [Re, Le] = React.useState(!1),
    [bt, Pe] = React.useState(""),
    [jt, He] = React.useState(430),
    [Ee, lt] = React.useState(null),
    [Me, tt] = React.useState(!0),
    [it, ft] = React.useState("claude"),
    [At, Dt] = React.useState("claude-opus-4.6"),
    [Mt, ze] = React.useState("먼저 묻기"),
    [st, gt] = React.useState("session"),
    [le, me] = React.useState(!1),
    [et, at] = React.useState(!1),
    [It, pt] = React.useState(null),
    [St, Et] = React.useState(!1),
    [Ze, Ie] = React.useState(Jw),
    [Ce, Je] = React.useState("review-guard"),
    [be, kt] = React.useState(i.wfStageIndex ?? 0),
    [ye, ot] = React.useState("검증"),
    [dt, ct] = React.useState(!1),
    [Jt, cs] = React.useState(
      i.wfCycleInit
        ? {
            passed: !1,
            issues: [
              {
                stageId: "rg-review",
                stageName: "보안·품질 리뷰",
                type: "cycle",
                text: "보안·품질 리뷰 단계에 순환 경로가 있습니다. 반복 허용을 켜야 합니다.",
              },
            ],
          }
        : null,
    ),
    [Bs, Ds] = React.useState(0),
    [Vs, ts] = React.useState(i.projTab || "work"),
    [Os, yn] = React.useState(!1),
    [Ys, Ft] = React.useState("none"),
    [_t, es] = React.useState(!!i.moreOpen),
    [zs, fs] = React.useState(!1),
    [wn, Ks] = React.useState([]),
    [ys, Ls] = React.useState(i.factoryMode || "running"),
    [jn, Qt] = React.useState(!1),
    [Ue, ht] = React.useState(!1),
    [Gt, Ot] = React.useState("제한 없음"),
    [vs, Mn] = React.useState(!1),
    [_s, xs] = React.useState(!1),
    [Yt, en] = React.useState(!1),
    [Rs, nn] = React.useState("overview"),
    [tn, Ws] = React.useState(!1),
    [ln, je] = React.useState(!1),
    [ge, zt] = React.useState(!1),
    Cs = React.useRef(null),
    js = tn || ln || ge ? "drain" : "",
    [an, Rt] = React.useState(Fw),
    [Hs, ps] = React.useState(!0),
    [Rn, cl] = React.useState(!0),
    [An, tl] = React.useState({}),
    [gi, Fs] = React.useState(0),
    [Xl] = React.useState(0),
    [ke, rt] = React.useState(i.delegateMode || "bot"),
    [Pt, sl] = React.useState("room-deploy"),
    [Bl, Cn] = React.useState(!1),
    [Us, Ln] = React.useState("bot-build"),
    [Dn, Sn] = React.useState(""),
    [Jn, Ol] = React.useState("nara-web"),
    [rn, xl] = React.useState("standard"),
    [Js, Zn] = React.useState(null),
    Zs = Ze.find((G) => G.id === Ce) || Ze[0],
    us = Zs.stages[be] || Zs.stages[0],
    cn = Ze.find((G) => G.id === L) || Ze[0],
    Un = id.find((G) => G.id === pe) || id[0],
    qs = id.find((G) => G.id === it) || null,
    Xt = Lh.find((G) => G.id === Pt) || Lh[0];
  React.useEffect(() => {
    if (!js) return;
    const G = () => {
        Ws(!1), je(!1), zt(!1);
      },
      _e = (Tt) => {
        Tt.key === "Escape" && (Tt.preventDefault(), Tt.stopPropagation(), G());
      },
      xt = (Tt) => {
        Cs.current && !Cs.current.contains(Tt.target) && G();
      };
    return (
      document.addEventListener("keydown", _e, !0),
      document.addEventListener("pointerdown", xt),
      () => {
        document.removeEventListener("keydown", _e, !0),
          document.removeEventListener("pointerdown", xt);
      }
    );
  }, [js]);
  const Xs = (G, _e) => {
      y((xt) => xt.map((Tt) => (Tt.key === G ? _e(Tt) : Tt)));
    },
    Sl = (G) => {
      if (G.cleanupPending) {
        j("정리가 남아 있어 작업을 재개하지 못했습니다.", "warn");
        return;
      }
      Xs(G.key, (_e) => ({ ..._e, status: "WORKING" })), j("작업을 다시 켰습니다.", "ok");
    },
    Hn = (G) => {
      ce(G.key),
        ne(G.title),
        E(`${G.key} 작업을 다시 실행합니다.`),
        Pe(""),
        Q(!0),
        B("task"),
        c("start"),
        d("");
    },
    Qs = (G) => {
      Xs(G.key, (_e) => ({
        ..._e,
        status: "PR_OPEN",
        prUrl: "https://github.com/nara-demo/nara-web/pull/490",
        prLabel: "PR #490",
      })),
        j("PR 작성을 요청했습니다.", "ok");
    },
    Gn = (G) => {
      const _e = G.commit.slice(0, 7);
      if (G.mergeUncertain) {
        j(`병합됐는지 확인하지 못했어요 (기대 커밋 ${_e})`, "warn");
        return;
      }
      Xs(G.key, (xt) => ({ ...xt, status: "MERGED" })),
        j(`머지를 요청했습니다. (기대 커밋 ${_e})`, "ok");
    },
    jl = (G) => {
      const _e = G.runId ? `실행 ${G.runId}` : `요청 번호 ${G.reqId}`;
      Xs(G.key, (xt) => ({ ...xt, cleanupPending: !1 })),
        j(`정리 다시 하기를 요청했습니다. (${_e})`, "ok");
    },
    kl = (G) => {
      Xs(G.key, (_e) => ({ ..._e, host: "이 호스트" })),
        j("작업을 이 호스트에 연결했습니다.", "ok");
    },
    $l = (G) => {
      Xs(G.key, (_e) => ({ ..._e, worktree: "" })), j("워크트리 정리를 요청했습니다.", "ok");
    },
    Nl = () => {
      !Z ||
        !q ||
        J ||
        (se(!0),
        W(""),
        setTimeout(() => {
          se(!1),
            F(T),
            N(!1),
            oe(!1),
            Xs("AF-420", (G) => ({ ...G, worktree: "" })),
            j("작업 트리를 제거했습니다.", "ok");
        }, 280));
    },
    $ = () => {
      W(""), oe(!1), H(!0);
    },
    Ye = (G) => {
      re(G);
      const _e = Ze.find((xt) => xt.id === G);
      _e && (Xe(_e.defaultModel), De(_e.defaultEffort), Le(!1));
    },
    yt = (G) => {
      Be(G), Xe(""), De(""), Le(!0);
    },
    Ss = () => {
      if ((Pe(""), !O.trim())) {
        j("제목을 입력해주세요.", "warn");
        return;
      }
      if (!ie.trim()) {
        j("작업 내용을 입력해주세요.", "warn");
        return;
      }
      if (!Al(cn).passed) {
        Pe("작업 흐름 검증에 실패하여 시작할 수 없습니다."), j("조작 실패", "bad");
        return;
      }
      if (cn.id === "report-close") {
        j("종료 코드 4: 시작 창을 유지하고 상태를 다시 확인해 주세요.", "warn");
        return;
      }
      const _e = ee || `AF-${jt}`;
      He((xt) => xt + 1),
        lt({ key: _e, title: O.trim(), workflow: cn.name, model: Ke || "미지정" }),
        Q(!1),
        j("작업을 시작했습니다.", "ok");
    },
    ks = (G) => {
      ft(G), at(!1);
      const _e = id.find((xt) => xt.id === G);
      if (!_e) {
        Dt("");
        return;
      }
      Dt(_e.models[0] || ""), !_e.readOnly && Mt === "읽기 전용" && ze("먼저 묻기");
    },
    ol = () => {
      et ||
        !qs ||
        le ||
        (me(!0),
        Et(!1),
        setTimeout(() => {
          if ((me(!1), st === "skip")) {
            tt(!1), Et(!0), j("이슈 시작을 건너뛰었습니다.", "info");
            return;
          }
          if (st === "conflict") {
            at(!0), j("진행 중인 세션과 충돌했습니다.", "warn");
            return;
          }
          if (st === "fail") {
            j("Couldn't start the session", "bad");
            return;
          }
          tt(!1),
            pt({ id: "sess-481", model: At, permission: Mt }),
            j("세션 #sess-481 화면으로 이동했습니다.", "ok");
        }, 280));
    },
    wl = (G) => {
      Ie((_e) => _e.map((xt) => (xt.id === Ce ? G(xt) : xt))), ct(!0);
    },
    Vt = () => {
      if (Zs.builtin) return;
      const G = Oh[ye] || Oh.작업,
        _e = {
          id: `st-${Date.now()}`,
          name: `${ye} 단계 ${Zs.stages.length + 1}`,
          kind: ye,
          promptRef: G.promptRef,
          disposition: G.disposition,
          collector: G.collector,
          roundsPolicy: !0,
          roundsMax: 3,
          minApprovals: G.minApprovals,
        },
        xt = Zs.stages.length;
      wl((Tt) => ({ ...Tt, stages: [...Tt.stages, _e] })), kt(xt);
    },
    Ml = (G) => {
      Zs.builtin ||
        wl((_e) => ({
          ..._e,
          stages: _e.stages.map((xt, Tt) => (Tt === be ? { ...xt, ...G } : xt)),
        }));
    },
    Al = (G) => {
      const _e = [];
      return (
        G.stages.forEach((xt) => {
          xt.kind === "리뷰" &&
            !xt.collector &&
            _e.push({
              stageId: xt.id,
              stageName: xt.name,
              type: "cycle",
              text: `${xt.name} 단계에 순환 경로가 있습니다. 반복 허용을 켜야 합니다.`,
            }),
            xt.kind === "작업" &&
              !xt.promptRef.trim() &&
              _e.push({
                stageId: xt.id,
                stageName: xt.name,
                type: "empty-prompt",
                text: `${xt.name} 단계의 안내 문서 경로가 비어 있습니다.`,
              });
        }),
        { passed: _e.length === 0, issues: _e }
      );
    },
    gl = () => {
      const G = Al(Zs);
      cs(G),
        G.passed ? j("검사를 통과했습니다.", "ok") : j("수정이 필요한 항목이 있습니다.", "warn");
    },
    nl = (G, _e) => {
      const xt = {
        ...Zs,
        stages: Zs.stages.map((Qn) => (Qn.id === G ? { ...Qn, collector: !0 } : Qn)),
      };
      Ie((Qn) => Qn.map((Xn) => (Xn.id === Ce ? xt : Xn))), ct(!0);
      const Tt = Al(xt);
      cs(Tt), j(`${_e} 단계의 반복 허용을 켜고 다시 검사했습니다.`, Tt.passed ? "ok" : "warn");
    },
    _l = () => {
      Zs.builtin || (ct(!1), Ds((G) => G + 1), j("작업 흐름을 저장했습니다.", "ok"));
    },
    Dl = (G) => {
      Ft(G);
      const _e =
        G === "pause" ? "자동 작업 잠금" : G === "cancel" ? "작업 끝내기 · 잠금" : "잠김 해제";
      Ks((Tt) => [`nara-web · ${_e}`, ...Tt.slice(0, 4)]),
        j(
          G === "pause"
            ? "이 저장소의 자동 작업을 잠갔습니다."
            : G === "cancel"
              ? "이 저장소에 작업 끝내기 · 잠금을 적용했습니다."
              : "이 저장소의 잠금을 해제했습니다.",
          "ok",
        );
    },
    fi = () => {
      if (_s) return;
      xs(!0);
      const G = ys === "paused";
      setTimeout(() => {
        xs(!1),
          Ls("running"),
          j(
            G ? "자동 실행을 다시 켰습니다" : "프로젝트 자동 실행 중지 설정이 해제되었습니다",
            "ok",
          );
      }, 280);
    },
    qn = (G = "overview") => {
      nn(G), en(!0);
    },
    pl = (G, _e) => {
      Rt((xt) => xt.map((Tt) => (Tt.id === G ? { ...Tt, ..._e } : Tt)));
    },
    ai = (G) => {
      Rt((_e) =>
        _e
          .filter((xt) => xt.id !== G)
          .map((xt) => ({
            ...xt,
            thenNext: xt.thenNext === G ? "" : xt.thenNext,
            elseNext: xt.elseNext === G ? "" : xt.elseNext,
          })),
      );
    },
    ri = () => {
      const G = {};
      if (
        (an.forEach((_e, xt) => {
          const Tt = [];
          if (
            ((_e.kind === "check" || _e.kind === "decide_rule") &&
              (_e.stateKey.trim() || Tt.push("상태 키를 입력하세요."),
              ["exists", "non_empty"].includes(_e.op) ||
                (_e.valueType === "number"
                  ? (_e.value.trim() === "" || Number.isNaN(Number(_e.value))) &&
                    Tt.push("숫자 값을 올바르게 입력하세요.")
                  : _e.valueType === "string" &&
                    !_e.value.trim() &&
                    Tt.push("비교할 문자열 값을 입력하세요."))),
            _e.kind === "decide_rule")
          ) {
            const Qn = new Set(an.slice(xt + 1).map((Xn) => Xn.id));
            Qn.add("__END__"),
              Qn.has(_e.thenNext) || Tt.push("참일 때 다음 단계를 선택하세요."),
              Qn.has(_e.elseNext) || Tt.push("거짓일 때 다음 단계를 선택하세요.");
          }
          Tt.length > 0 && (G[_e.id] = Tt);
        }),
        tl(G),
        Object.keys(G).length > 0)
      ) {
        j("규칙 오류를 확인하세요.", "warn");
        return;
      }
      Fs((_e) => _e + 1), j("워크플로우 정의를 저장했습니다. 위임은 실행하지 않았습니다.", "ok");
    },
    Tl = () => {
      if (
        !Dn.trim() ||
        (ke === "room" && (Xt.externalInput || Xt.archived || Xt.bots.length === 0))
      )
        return;
      const G =
          ke === "room"
            ? `POST /api/bots/rooms/${Xt.id}/delegate-af`
            : "POST /api/bots/bot-build/delegate-af",
        _e = Jn === "nara-server" || rn === "review-guard",
        xt = _e ? "승인 필요" : "맡김 접수됨";
      Zn({
        endpoint: G,
        bot: ke === "room" ? Us : "bot-build",
        project: Jn,
        composition: rn,
        task: Dn.trim(),
        status: xt,
        needsApproval: _e,
      }),
        j(`${xt} · ${G}`, _e ? "warn" : "ok");
    },
    En = [
      { id: "board", label: "작업판" },
      { id: "start", label: "작업 시작" },
      { id: "workflow", label: "흐름 편집" },
      { id: "project", label: "프로젝트·팩토리" },
      { id: "bot-wf", label: "봇 규칙" },
      { id: "delegate", label: "코드 맡기기" },
    ],
    ml = { drain: "진행 중인 작업을 마친 뒤 다음 자동 실행을 쉬는 설정입니다." };
  return e.jsxs("div", {
    style: { display: "flex", flexDirection: "column", gap: "12px", minWidth: 0, width: "100%" },
    children: [
      i.section !== "board" && e.jsx("div", {
        className: "bar",
        role: "tablist",
        "aria-label": "작업 영역 전환",
        style: { flexWrap: "wrap", gap: "6px" },
        children: En.map((G) =>
          e.jsx(
            NaraControls.Button,
            {
              type: "button",
              role: "tab",
              "aria-selected": r === G.id,
              className: r === G.id ? "on" : "",
              onClick: () => c(G.id),
              style: {
                border: "1px solid var(--line)",
                background: r === G.id ? "var(--sel)" : "var(--s1)",
                fontSize: "var(--t2)",
                minHeight: "32px",
                padding: "0 10px",
              },
              children: G.label,
            },
            G.id,
          ),
        ),
      }),
      u &&
        e.jsx("div", {
          role: "status",
          style: h === "bad" ? hu : h === "warn" ? Bc : h === "ok" ? ad : sr,
          children: e.jsx("span", { style: { overflowWrap: "anywhere" }, children: u }),
        }),
      r === "board" &&
        e.jsxs("div", {
          className: "unit",
          style: { display: "flex", flexDirection: "column", gap: "12px", minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: "8px" },
              children: [
                e.jsx("h3", { children: "nara-web 작업판" }),
                e.jsxs("small", { children: ["스냅샷 #", A] }),
              ],
            }),
            board.note && e.jsx("p", {role:"status", style:sr, children:board.note}),
            g &&
              e.jsx("div", {
                style: Bc,
                role: "region",
                "aria-label": "보장 한계 안내",
                children: e.jsxs("div", {
                  className: "between",
                  style: { flexWrap: "wrap", gap: "8px" },
                  children: [
                    e.jsx("p", {
                      style: { fontSize: "var(--t2)", margin: 0 },
                      children: "이 호스트에서는 중지나 정리가 끝나지 않을 수 있어요. 작업 상태를 다시 확인해 주세요.",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "af-best-effort-dismiss",
                      onClick: () => S(!1),
                      style: {
                        border: "1px solid var(--amb)",
                        minHeight: "30px",
                        padding: "0 10px",
                      },
                      children: "안내 닫기",
                    }),
                  ],
                }),
              }),
            v &&
              e.jsxs("div", {
                style: Pc,
                role: "region",
                "aria-label": "취소 요청 배너",
                children: [
                  e.jsxs("div", {
                    className: "between",
                    style: { flexWrap: "wrap", gap: "6px" },
                    children: [
                      e.jsx("strong", {
                        children: v.state === "pending" ? "요청 중" : v.state === "unknown" ? "접수 여부 미확인" : "이번 요청 거절됨",
                      }),
                      e.jsxs("span", {
                        style: Nr(v.state === "pending" ? "info" : "warn"),
                        children: ["대상 ", v.target, " · 시도 ", v.attempts, "회"],
                      }),
                    ],
                  }),
                  e.jsx("p", {
                    style: { fontSize: "var(--t2)", color: "var(--fg3)" },
                    children:
                      v.state === "pending"
                        ? "같은 대상으로 취소를 다시 보냈습니다."
                        : v.state==="unknown"?"서버가 취소 요청을 받았는지 확인하지 못했어요.":"서버에서 이번 취소 요청을 거절했어요.",
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "af-request-banner-retry",
                        disabled: board.disabled || v.state === "pending",
                        onClick: () =>
                          k((G) => ({ ...G, state: "pending", attempts: G.attempts + 1 })),
                        style: { border: "1px solid var(--line)", background: "var(--s2)" },
                        children: "같은 대상으로 다시 누르기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "af-request-banner-reread",
                        disabled: board.disabled || v.state === "pending",
                        onClick: () => z((G) => G + 1),
                        style: { border: "1px solid var(--line)" },
                        children: "보드 다시 읽기",
                      }),
                    ],
                  }),
                ],
              }),
            X &&
              e.jsxs("div", {
                style: ad,
                children: [
                  e.jsx("strong", { children: "작업 트리 제거 완료" }),
                  e.jsxs("small", { children: ["제거된 경로: ", X] }),
                ],
              }),
            w &&
              e.jsxs(NaraControls.DialogPanel, {
                role: "dialog",
                "aria-label": "작업 트리 제거 대화상자",
                style: lc,
                children: [
                  e.jsx("h3", { children: "작업 트리 제거 확인" }),
                  Z
                    ? e.jsxs("div", {
                        style: sr,
                        children: [
                          e.jsxs("div", {
                            className: "pair",
                            style: {
                              display: "flex",
                              justifyContent: "space-between",
                              flexWrap: "wrap",
                              gap: "6px",
                            },
                            children: [
                              e.jsx("small", { children: "대상 경로" }),
                              e.jsx("code", { children: T }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            style: {
                              display: "flex",
                              justifyContent: "space-between",
                              flexWrap: "wrap",
                              gap: "6px",
                            },
                            children: [
                              e.jsx("small", { children: "브랜치" }),
                              e.jsx("span", { children: "fix/cache-index" }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            style: {
                              display: "flex",
                              justifyContent: "space-between",
                              flexWrap: "wrap",
                              gap: "6px",
                            },
                            children: [
                              e.jsx("small", { children: "미커밋 변경" }),
                              e.jsx("span", { children: "없음" }),
                            ],
                          }),
                        ],
                      })
                    : e.jsx("div", {
                        style: hu,
                        role: "alert",
                        children: e.jsx("p", { children: U }),
                      }),
                  U &&
                    Z &&
                    e.jsx("div", {
                      style: hu,
                      role: "alert",
                      children: e.jsx("p", { children: U }),
                    }),
                  e.jsxs(NaraControls.Label, {
                    style: xu,
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        "data-testid": "worktree-removal-confirm-checkbox",
                        checked: q,
                        disabled: !Z || J,
                        onChange: (G) => oe(G.target.checked),
                      }),
                      e.jsx("span", {
                        children: "대상 정보를 확인했고 작업 트리를 제거하겠습니다.",
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "worktree-removal-cancel-btn",
                        disabled: J,
                        onClick: () => N(!1),
                        style: { border: "1px solid var(--line)" },
                        children: "취소",
                      }),
                      U &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "worktree-removal-review-again-btn",
                          disabled: J,
                          onClick: $,
                          style: {
                            border: "1px solid var(--amb)",
                            background: "var(--ambs)",
                            color: "var(--amb)",
                          },
                          children: "다시 확인",
                        }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        "data-testid": "worktree-removal-submit-btn",
                        disabled: !Z || !q || J,
                        onClick: Nl,
                        children: J ? "제거 중…" : "제거",
                      }),
                    ],
                  }),
                ],
              }),
            p.map((G) => {
              const _e = G.commit ? G.commit.slice(0, 7) : "",
                xt = Vw(G.prUrl);
              return e.jsxs(
                "div",
                {
                  style: Pc,
                  "data-card-key": G.key,
                  children: [
                    e.jsxs("div", {
                      className: "between",
                      style: { flexWrap: "wrap", gap: "6px" },
                      children: [
                        e.jsxs("div", {
                          style: { minWidth: 0 },
                          children: [
                            e.jsx("strong", { children: G.key }),
                            " ",
                            e.jsx("span", {
                              style: { overflowWrap: "anywhere" },
                              children: G.title,
                            }),
                          ],
                        }),
                        e.jsx("span", {
                          style: Nr(
                            G.status === "MERGED"
                              ? "ok"
                              : G.status === "PAUSED" || G.status === "ABORTING"
                                ? "warn"
                                : "info",
                          ),
                          children: Kw(G.status),
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      style: {
                        display: "flex",
                        flexWrap: "wrap",
                        gap: "10px",
                        fontSize: "var(--t1)",
                        color: "var(--fg3)",
                      },
                      children: [
                        e.jsxs("span", { children: ["호스트: ", G.host] }),
                        G.runId
                          ? e.jsxs("span", { children: ["실행: ", G.runId] })
                          : e.jsxs("span", { children: ["요청: ", G.reqId] }),
                        G.worktree && e.jsxs("span", { children: ["워크트리: ", G.worktree] }),
                        G.cleanupPending &&
                          e.jsx("span", { className: "warning", children: "정리 대기 있음" }),
                      ],
                    }),
                    G.verified &&
                      (G.status === "PR_OPEN" || G.status === "MERGED") &&
                      G.prLabel &&
                      e.jsxs("div", {
                        className: "pair",
                        style: {
                          display: "flex",
                          alignItems: "center",
                          gap: "8px",
                          flexWrap: "wrap",
                        },
                        "data-testid": "af-card-pr-link",
                        children: [
                          e.jsx("span", {
                            style: Nr(G.status === "MERGED" ? "ok" : "info"),
                            children: G.status === "MERGED" ? "PR 머지됨" : "PR",
                          }),
                          xt
                            ? e.jsxs("a", {
                                href: G.prUrl,
                                target: "_blank",
                                rel: "noreferrer",
                                style: { color: "var(--blue)", fontSize: "var(--t2)" },
                                children: [G.prLabel, " (", _e, ")"],
                              })
                            : e.jsxs("span", {
                                style: { color: "var(--fg2)", fontSize: "var(--t2)" },
                                children: [G.prLabel, " (", _e, ")"],
                              }),
                        ],
                      }),
                    e.jsxs("div", {
                      className: "bar",
                      style: { flexWrap: "wrap", gap: "6px" },
                      children: [
                        G.status === "PAUSED" &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            "data-testid": "af-action-resume",
                            disabled: board.disabled,
                            onClick: () => Sl(G),
                            children: "다시 켜기",
                          }),
                        (G.status === "CANCELLED" || (G.status === "MERGED" && G.verified)) &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            "data-testid": "af-action-restart",
                            disabled: board.disabled,
                            onClick: () => Hn(G),
                            children: "다시 시작",
                          }),
                        G.verified && G.status === "READY_TO_MERGE" &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            "data-testid": "af-action-publish",
                            disabled: board.disabled,
                            onClick: () => Qs(G),
                            children: "PR 만들기",
                          }),
                        G.verified && G.status === "PR_OPEN" &&
                          G.commit &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            "data-testid": "af-action-merge",
                            disabled: board.disabled,
                            onClick: () => Gn(G),
                            children: "머지",
                          }),
                        (G.runId || (G.reqId && G.cleanupPending)) &&
                          G.status === "ABORTING" &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "af-action-reconcile",
                            disabled: board.disabled,
                            onClick: () => jl(G),
                            style: { border: "1px solid var(--line)", background: "var(--s2)" },
                            children: "정리 다시 하기",
                          }),
                        G.host !== "이 호스트" &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "af-action-claim",
                            disabled: board.disabled,
                            onClick: () => kl(G),
                            style: { border: "1px solid var(--line)" },
                            children: "여기에 연결",
                          }),
                        G.runId &&
                          G.worktree &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "af-action-gc",
                            disabled: board.disabled,
                            onClick: () => $l(G),
                            style: { border: "1px solid var(--line)" },
                            children: "워크트리 정리",
                          }),
                        G.key === "AF-420" && [771,772].includes(Number(l)) &&
                          G.worktree &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => {
                              D(G.worktree), H(!0), W(""), oe(!1), N(!0);
                            },
                            style: { border: "1px solid var(--line)" },
                            children: "작업 트리 제거 검토",
                          }),
                      ],
                    }),
                  ],
                },
                G.key,
              );
            }),
          ],
        }),
      i.section === "board" && r !== "board" && e.jsx(NaraControls.Button, {
        className:"textAction",type:"button",onClick:()=>{c("board");d("")},children:Y?"취소하고 작업판으로 돌아가기":"작업판으로 돌아가기",
      }),
      r === "start" &&
        e.jsxs("div", {
          className: "unit",
          style: { display: "flex", flexDirection: "column", gap: "12px", minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "bar",
              style: { flexWrap: "wrap", gap: "6px" },
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: de === "task" ? "on" : "",
                  onClick: () => B("task"),
                  style: { border: "1px solid var(--line)" },
                  children: "AgentFlow 작업 시작",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: de === "issue" ? "on" : "",
                  onClick: () => B("issue"),
                  style: { border: "1px solid var(--line)" },
                  children: "이슈에서 세션 시작",
                }),
              ],
            }),
            de === "task" &&
              e.jsx(e.Fragment, {
                children: Y
                  ? e.jsxs(NaraControls.DialogPanel, {
                      role: "dialog",
                      "aria-label": ee ? `작업 시작 ${ee}` : "새 AgentFlow 작업 시작",
                      style: lc,
                      children: [
                        e.jsxs("div", {
                          className: "between",
                          style: { flexWrap: "wrap", gap: "6px" },
                          children: [
                            e.jsx("h3", {
                              children: ee ? `작업 시작 — ${ee}` : "새 AgentFlow 작업 시작",
                            }),
                            e.jsx("small", { children: "대상: nara-web" }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: Tn,
                          children: [
                            e.jsx("span", { children: "제목" }),
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              "data-testid": "af-task-title-input",
                              value: O,
                              placeholder: "예: 캐시 만료 규칙 정리",
                              onChange: (G) => ne(G.target.value),
                              style: zn,
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: Tn,
                          children: [
                            e.jsx("span", { children: "작업 내용" }),
                            e.jsx(NaraControls.Multiline, {
                              rows: 3,
                              "data-testid": "af-task-desc-input",
                              value: ie,
                              placeholder: "구현 범위와 확인 기준을 입력하세요.",
                              onChange: (G) => E(G.target.value),
                              style: zn,
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          style: { display: "flex", flexDirection: "column", gap: "8px" },
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: Tn,
                              children: [
                                e.jsx("span", { children: "작업 흐름" }),
                                e.jsxs(NaraControls.Select, {
                                  "data-testid": "af-task-composition-select",
                                  value: L,
                                  onChange: (G) => Ye(G.target.value),
                                  style: zn,
                                  children: [
                                    e.jsx("optgroup", {
                                      label: "기본 흐름",
                                      children: Ze.filter((G) => G.group === "기본 흐름").map((G) =>
                                        e.jsx(NaraControls.Option, { value: G.id, children: G.name }, G.id),
                                      ),
                                    }),
                                    e.jsx("optgroup", {
                                      label: "이 저장소의 흐름",
                                      children: Ze.filter(
                                        (G) => G.group === "이 저장소의 흐름",
                                      ).map((G) =>
                                        e.jsx(NaraControls.Option, { value: G.id, children: G.name }, G.id),
                                      ),
                                    }),
                                  ],
                                }),
                              ],
                            }),
                            e.jsxs("div", {
                              style: sr,
                              "aria-label": "흐름 미리보기",
                              children: [
                                e.jsxs("div", {
                                  className: "pair",
                                  style: {
                                    display: "flex",
                                    justifyContent: "space-between",
                                    flexWrap: "wrap",
                                    gap: "6px",
                                  },
                                  children: [
                                    e.jsx("small", { children: "흐름 미리보기" }),
                                    e.jsxs("strong", {
                                      children: [cn.name, " (", cn.stages.length, "단계)"],
                                    }),
                                  ],
                                }),
                                e.jsx("small", {
                                  children: cn.stages.map((G) => G.name).join(" → "),
                                }),
                                e.jsxs("small", {
                                  children: [
                                    "흐름 기본 모델: ",
                                    cn.defaultModel,
                                    " / ",
                                    cn.defaultEffort,
                                  ],
                                }),
                              ],
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: Tn,
                          children: [
                            e.jsx("span", { children: "프로바이더" }),
                            e.jsx(NaraControls.Select, {
                              "data-testid": "af-task-provider-select",
                              value: pe,
                              onChange: (G) => yt(G.target.value),
                              style: zn,
                              children: id.map((G) =>
                                e.jsx(NaraControls.Option, { value: G.id, children: G.label }, G.id),
                              ),
                            }),
                          ],
                        }),
                        Re &&
                          e.jsx("div", {
                            children: e.jsx("span", {
                              style: Nr("warn"),
                              children: "이 실행에서 직접 변경됨",
                            }),
                          }),
                        e.jsxs("div", {
                          className: "bar",
                          style: { flexWrap: "wrap", gap: "8px", alignItems: "flex-end" },
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: { ...Tn, flex: "1 1 130px" },
                              children: [
                                e.jsx("span", { children: "모델" }),
                                e.jsxs(NaraControls.Select, {
                                  value: Ke,
                                  onChange: (G) => Xe(G.target.value),
                                  style: zn,
                                  children: [
                                    e.jsx(NaraControls.Option, { value: "", children: "선택 안 됨" }),
                                    Un.models.map((G) =>
                                      e.jsx(NaraControls.Option, { value: G, children: G }, G),
                                    ),
                                  ],
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: { ...Tn, flex: "1 1 130px" },
                              children: [
                                e.jsx("span", { children: "추론 강도" }),
                                e.jsxs(NaraControls.Select, {
                                  value: Ge,
                                  onChange: (G) => De(G.target.value),
                                  style: zn,
                                  children: [
                                    e.jsx(NaraControls.Option, { value: "", children: "선택 안 됨" }),
                                    e.jsx(NaraControls.Option, { value: "low", children: "low" }),
                                    e.jsx(NaraControls.Option, { value: "medium", children: "medium" }),
                                    e.jsx(NaraControls.Option, { value: "high", children: "high" }),
                                  ],
                                }),
                              ],
                            }),
                          ],
                        }),
                        bt &&
                          e.jsxs("div", {
                            style: hu,
                            role: "alert",
                            children: [
                              e.jsx("strong", { children: "거부 안내" }),
                              e.jsx("p", { children: bt }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                "data-testid": "af-start-refusal-edit-workflow",
                                onClick: () => {
                                  Je(L), c("workflow");
                                },
                                style: { border: "1px solid var(--red)", alignSelf: "flex-start" },
                                children: "작업 흐름 편집",
                              }),
                            ],
                          }),
                        e.jsxs("div", {
                          className: "bar",
                          style: { flexWrap: "wrap", gap: "8px" },
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "af-start-edit-workflow",
                              onClick: () => {
                                Je(L), c("workflow");
                              },
                              style: { border: "1px solid var(--line)" },
                              children: "작업 흐름 편집",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              "data-testid": "af-start-dialog-submit",
                              onClick: Ss,
                              children: "시작하기",
                            }),
                          ],
                        }),
                      ],
                    })
                  : e.jsxs("div", {
                      style: ad,
                      children: [
                        e.jsx("h3", { children: "작업 시작 완료" }),
                        Ee &&
                          e.jsxs(e.Fragment, {
                            children: [
                              e.jsxs("p", { children: [Ee.key, " · ", Ee.title] }),
                              e.jsxs("small", {
                                children: ["흐름: ", Ee.workflow, " · 모델: ", Ee.model],
                              }),
                            ],
                          }),
                        e.jsxs("div", {
                          className: "bar",
                          style: { flexWrap: "wrap", gap: "8px" },
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              onClick: () => {
                                ce(""), ne(""), E(""), Q(!0);
                              },
                              children: "새 작업 다시 열기",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => c("board"),
                              style: { border: "1px solid var(--line)" },
                              children: "작업판으로 이동",
                            }),
                          ],
                        }),
                      ],
                    }),
              }),
            de === "issue" &&
              e.jsx(e.Fragment, {
                children: It
                  ? e.jsxs("div", {
                      style: ad,
                      role: "region",
                      "aria-label": "세션 화면",
                      children: [
                        e.jsxs("h3", { children: ["세션 #", It.id] }),
                        e.jsx("p", { children: "이슈 #481에서 새 세션을 열었습니다." }),
                        e.jsxs("div", {
                          className: "pair",
                          style: {
                            display: "flex",
                            justifyContent: "space-between",
                            flexWrap: "wrap",
                          },
                          children: [
                            e.jsx("small", { children: "선택 모델" }),
                            e.jsx("span", { children: It.model }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          style: {
                            display: "flex",
                            justifyContent: "space-between",
                            flexWrap: "wrap",
                          },
                          children: [
                            e.jsx("small", { children: "선택 권한" }),
                            e.jsx("span", { children: It.permission }),
                          ],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          onClick: () => {
                            pt(null), tt(!0);
                          },
                          style: { border: "1px solid var(--line)", alignSelf: "flex-start" },
                          children: "이슈 시작 창 다시 열기",
                        }),
                      ],
                    })
                  : Me
                    ? e.jsxs(NaraControls.DialogPanel, {
                        role: "dialog",
                        "aria-label": "이슈 시작 창",
                        style: lc,
                        children: [
                          e.jsx("h3", { children: "이슈 #481 · 오프라인 재연결 배너 중복 노출" }),
                          e.jsxs(NaraControls.Label, {
                            style: Tn,
                            children: [
                              e.jsx("span", { children: "프로바이더 상태" }),
                              e.jsxs(NaraControls.Select, {
                                value: it,
                                onChange: (G) => ks(G.target.value),
                                style: zn,
                                children: [
                                  id.map((G) =>
                                    e.jsx(NaraControls.Option, { value: G.id, children: G.label }, G.id),
                                  ),
                                  e.jsx(NaraControls.Option, {
                                    value: "none",
                                    children: "준비된 프로바이더 없음",
                                  }),
                                ],
                              }),
                            ],
                          }),
                          qs
                            ? e.jsxs(e.Fragment, {
                                children: [
                                  e.jsxs(NaraControls.Label, {
                                    style: Tn,
                                    children: [
                                      e.jsx("span", { children: "모델" }),
                                      e.jsx(NaraControls.Select, {
                                        "data-testid": "issue-start-model",
                                        value: At,
                                        onChange: (G) => Dt(G.target.value),
                                        style: zn,
                                        children: qs.models.map((G) =>
                                          e.jsx(NaraControls.Option, { value: G, children: G }, G),
                                        ),
                                      }),
                                    ],
                                  }),
                                  e.jsxs(NaraControls.Label, {
                                    style: Tn,
                                    children: [
                                      e.jsx("span", { children: "권한" }),
                                      e.jsxs(NaraControls.Select, {
                                        "data-testid": "issue-start-permission",
                                        value: Mt,
                                        onChange: (G) => ze(G.target.value),
                                        style: zn,
                                        children: [
                                          qs.readOnly &&
                                            e.jsx(NaraControls.Option, {
                                              value: "읽기 전용",
                                              children: "읽기 전용",
                                            }),
                                          e.jsx(NaraControls.Option, {
                                            value: "먼저 묻기",
                                            children: "먼저 묻기",
                                          }),
                                          e.jsx(NaraControls.Option, {
                                            value: "전체 허용",
                                            children: "전체 허용",
                                          }),
                                        ],
                                      }),
                                    ],
                                  }),
                                ],
                              })
                            : e.jsx("div", {
                                style: Bc,
                                children: e.jsx("span", { children: "No provider ready" }),
                              }),
                          e.jsxs(NaraControls.Label, {
                            style: Tn,
                            children: [
                              e.jsx("span", { children: "이슈 시작 응답" }),
                              e.jsxs(NaraControls.Select, {
                                value: st,
                                onChange: (G) => {
                                  gt(G.target.value), at(!1);
                                },
                                style: zn,
                                children: [
                                  e.jsx(NaraControls.Option, { value: "session", children: "세션 생성 성공" }),
                                  e.jsx(NaraControls.Option, {
                                    value: "skip",
                                    children: "건너뜀 (창만 닫힘)",
                                  }),
                                  e.jsx(NaraControls.Option, {
                                    value: "conflict",
                                    children: "충돌 카드 표시",
                                  }),
                                  e.jsx(NaraControls.Option, { value: "fail", children: "시작 실패" }),
                                ],
                              }),
                            ],
                          }),
                          et &&
                            e.jsxs("div", {
                              style: Bc,
                              role: "alert",
                              children: [
                                e.jsx("strong", { children: "세션 충돌" }),
                                e.jsx("p", {
                                  children: "이미 이 이슈에 연결된 활성 세션이 있습니다.",
                                }),
                              ],
                            }),
                          e.jsxs("div", {
                            className: "bar",
                            style: { flexWrap: "wrap", gap: "8px" },
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                onClick: () => tt(!1),
                                style: { border: "1px solid var(--line)" },
                                children: "닫기",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                "data-testid": "issue-start-confirm",
                                disabled: et || !qs || le,
                                onClick: ol,
                                children: le ? "Starting…" : "Start session",
                              }),
                            ],
                          }),
                        ],
                      })
                    : e.jsxs("div", {
                        style: sr,
                        children: [
                          e.jsx("h3", { children: "이슈 #481 요약" }),
                          e.jsx("p", {
                            children: St
                              ? "세션 시작을 건너뛰고 창만 닫았습니다."
                              : "시작 창이 닫혔습니다.",
                          }),
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => {
                              Et(!1), tt(!0);
                            },
                            style: { alignSelf: "flex-start" },
                            children: "이슈 시작 창 열기",
                          }),
                        ],
                      }),
              }),
          ],
        }),
      r === "workflow" &&
        e.jsxs("div", {
          className: "unit",
          style: { display: "flex", flexDirection: "column", gap: "12px", minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: "8px" },
              children: [
                e.jsx("h3", { children: "코딩 작업 흐름 편집" }),
                e.jsx("span", {
                  style: Nr(dt ? "warn" : "ok"),
                  children: dt ? "저장 전 초안" : `저장됨 (${Bs})`,
                }),
              ],
            }),
            e.jsxs(NaraControls.Label, {
              style: Tn,
              children: [
                e.jsx("span", { children: "편집할 흐름" }),
                e.jsx(NaraControls.Select, {
                  value: Ce,
                  onChange: (G) => {
                    Je(G.target.value), kt(0), cs(null), ct(!1);
                  },
                  style: zn,
                  children: Ze.map((G) =>
                    e.jsxs(
                      NaraControls.Option,
                      {
                        value: G.id,
                        children: [G.name, " ", G.builtin ? "(내장)" : "(사용자 정의)"],
                      },
                      G.id,
                    ),
                  ),
                }),
              ],
            }),
            e.jsxs("div", {
              style: sr,
              children: [
                e.jsx("small", { children: "단계 목록" }),
                Zs.stages.map((G, _e) =>
                  e.jsxs(
                    NaraControls.Button,
                    {
                      type: "button",
                      className: _e === be ? "on" : "",
                      onClick: () => kt(_e),
                      style: {
                        border: "1px solid var(--line)",
                        background: _e === be ? "var(--sel)" : "var(--card)",
                        justifyContent: "space-between",
                        flexWrap: "wrap",
                        padding: "8px 10px",
                      },
                      children: [
                        e.jsxs("span", { children: [_e + 1, ". ", G.name, " (", G.kind, ")"] }),
                        e.jsx("span", {
                          style: { display: "inline-flex", gap: "6px", flexWrap: "wrap" },
                          children:
                            G.collector &&
                            e.jsx("span", { style: Nr("info"), children: "반복 허용" }),
                        }),
                      ],
                    },
                    G.id,
                  ),
                ),
                !Zs.builtin &&
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px", alignItems: "flex-end" },
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { ...Tn, flex: "1 1 130px" },
                        children: [
                          e.jsx("span", { children: "추가할 단계 유형" }),
                          e.jsxs(NaraControls.Select, {
                            "data-testid": "af-stage-add-kind",
                            value: ye,
                            onChange: (G) => ot(G.target.value),
                            style: zn,
                            children: [
                              e.jsx(NaraControls.Option, { value: "작업", children: "작업" }),
                              e.jsx(NaraControls.Option, { value: "리뷰", children: "리뷰" }),
                              e.jsx(NaraControls.Option, { value: "검증", children: "검증" }),
                              e.jsx(NaraControls.Option, { value: "완료", children: "완료" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "af-stage-add-btn",
                        onClick: Vt,
                        style: { border: "1px solid var(--line)", background: "var(--s2)" },
                        children: "단계 추가",
                      }),
                    ],
                  }),
              ],
            }),
            us &&
              e.jsxs("div", {
                style: Pc,
                "aria-label": "단계 설정",
                children: [
                  e.jsxs("div", {
                    className: "between",
                    style: { flexWrap: "wrap", gap: "6px" },
                    children: [
                      e.jsxs("strong", { children: ["단계 설정 — ", us.name] }),
                      e.jsxs("small", { children: ["순서 ", be + 1] }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: Tn,
                    children: [
                      e.jsx("span", { children: "단계 유형" }),
                      e.jsxs(NaraControls.Select, {
                        "data-testid": "af-inspector-kind",
                        disabled: Zs.builtin,
                        value: us.kind,
                        onChange: (G) => {
                          const _e = G.target.value,
                            xt = Oh[_e] || Oh.작업;
                          Ml({
                            kind: _e,
                            promptRef: xt.promptRef,
                            disposition: xt.disposition,
                            minApprovals: xt.minApprovals,
                            collector: _e === "완료" ? !1 : us.collector,
                          });
                        },
                        style: zn,
                        children: [
                          e.jsx(NaraControls.Option, { value: "작업", children: "작업" }),
                          e.jsx(NaraControls.Option, { value: "리뷰", children: "리뷰" }),
                          e.jsx(NaraControls.Option, { value: "검증", children: "검증" }),
                          e.jsx(NaraControls.Option, { value: "완료", children: "완료" }),
                        ],
                      }),
                    ],
                  }),
                  (us.kind === "작업" || us.promptRef) &&
                    e.jsxs(NaraControls.Label, {
                      style: Tn,
                      children: [
                        e.jsx("span", { children: "안내 문서 경로" }),
                        e.jsx(NaraControls.Input, {
                          type: "text",
                          "data-testid": "af-inspector-prompt-ref",
                          disabled: Zs.builtin,
                          value: us.promptRef,
                          onChange: (G) => Ml({ promptRef: G.target.value }),
                          style: zn,
                        }),
                      ],
                    }),
                  us.kind === "완료" &&
                    e.jsxs(NaraControls.Label, {
                      style: Tn,
                      children: [
                        e.jsx("span", { children: "결과 형태" }),
                        e.jsxs(NaraControls.Select, {
                          "data-testid": "af-inspector-disposition",
                          disabled: Zs.builtin,
                          value: us.disposition,
                          onChange: (G) => Ml({ disposition: G.target.value }),
                          style: zn,
                          children: [
                            e.jsx(NaraControls.Option, { value: "PR 완료", children: "PR 완료" }),
                            e.jsx(NaraControls.Option, { value: "보고서 완료", children: "보고서 완료" }),
                          ],
                        }),
                      ],
                    }),
                  us.kind === "리뷰" &&
                    e.jsxs("div", {
                      style: { display: "flex", flexDirection: "column", gap: "6px" },
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: Tn,
                          children: [
                            e.jsx("span", { children: "필요한 승인" }),
                            e.jsxs(NaraControls.Select, {
                              "data-testid": "af-inspector-min-approvals",
                              disabled: Zs.builtin,
                              value: String(us.minApprovals),
                              onChange: (G) => Ml({ minApprovals: Number(G.target.value) }),
                              style: zn,
                              children: [
                                e.jsx(NaraControls.Option, { value: "1", children: "1명" }),
                                e.jsx(NaraControls.Option, { value: "2", children: "2명" }),
                                e.jsx(NaraControls.Option, { value: "3", children: "3명" }),
                              ],
                            }),
                          ],
                        }),
                        us.minApprovals > 2 &&
                          e.jsx("small", {
                            className: "warning",
                            children:
                              "2명보다 많은 승인이 필요하면 검토 대기 시간이 길어질 수 있습니다.",
                          }),
                      ],
                    }),
                  e.jsxs(NaraControls.Label, {
                    style: xu,
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        "data-testid": "af-inspector-collector",
                        disabled: Zs.builtin || us.kind === "완료",
                        checked: us.collector,
                        onChange: (G) => Ml({ collector: G.target.checked }),
                      }),
                      e.jsx("span", { children: "반복 허용" }),
                    ],
                  }),
                  us.collector &&
                    e.jsxs("div", {
                      style: sr,
                      "aria-label": "최대 반복 횟수",
                      children: [
                        e.jsx("strong", { children: "최대 반복 횟수" }),
                        e.jsxs(NaraControls.Label, {
                          style: xu,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              "data-testid": "af-inspector-rounds-policy",
                              disabled: Zs.builtin,
                              checked: us.roundsPolicy,
                              onChange: (G) =>
                                Ml({
                                  roundsPolicy: G.target.checked,
                                  roundsMax: G.target.checked ? us.roundsMax : 3,
                                }),
                            }),
                            e.jsx("span", { children: "정책 기본" }),
                          ],
                        }),
                        us.roundsPolicy
                          ? e.jsx("small", { children: "정책 기본값 사용" })
                          : e.jsxs(NaraControls.Label, {
                              style: Tn,
                              children: [
                                e.jsx("span", { children: "반복 횟수 (1~10)" }),
                                e.jsx(NaraControls.Input, {
                                  type: "number",
                                  "data-testid": "af-inspector-rounds-max",
                                  disabled: Zs.builtin,
                                  min: 1,
                                  max: 10,
                                  value: us.roundsMax,
                                  onChange: (G) => {
                                    const _e = G.target.value;
                                    if (!/^\d+$/.test(_e)) return;
                                    const xt = Math.max(1, Math.min(10, Number(_e)));
                                    Ml({ roundsMax: xt });
                                  },
                                  style: zn,
                                }),
                              ],
                            }),
                      ],
                    }),
                ],
              }),
            Jt &&
              (Jt.passed
                ? e.jsx("div", {
                    style: ad,
                    role: "status",
                    children: e.jsx("strong", { children: "검사를 통과했습니다." }),
                  })
                : e.jsxs("div", {
                    style: Bc,
                    role: "alert",
                    children: [
                      e.jsx("strong", { children: "수정이 필요한 항목" }),
                      Jt.issues.map((G, _e) =>
                        e.jsxs(
                          "div",
                          {
                            className: "between",
                            style: { flexWrap: "wrap", gap: "8px" },
                            children: [
                              e.jsx("span", { style: { fontSize: "var(--t2)" }, children: G.text }),
                              G.type === "cycle" &&
                                !Zs.builtin &&
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  "data-testid": "af-workflow-fix-cycle",
                                  onClick: () => nl(G.stageId, G.stageName),
                                  style: {
                                    border: "1px solid var(--amb)",
                                    background: "var(--card)",
                                    color: "var(--fg)",
                                  },
                                  children: "반복 허용 켜기",
                                }),
                            ],
                          },
                          `${G.stageId}-${_e}`,
                        ),
                      ),
                    ],
                  })),
            e.jsxs("div", {
              className: "bar",
              style: { flexWrap: "wrap", gap: "8px" },
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "data-testid": "af-workflow-check",
                  onClick: gl,
                  style: { border: "1px solid var(--line)", background: "var(--s2)" },
                  children: "검사",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: "primary",
                  "data-testid": "af-workflow-save",
                  disabled: Zs.builtin,
                  onClick: _l,
                  children: "저장",
                }),
              ],
            }),
          ],
        }),
      r === "project" &&
        e.jsxs("div", {
          className: "unit",
          style: { display: "flex", flexDirection: "column", gap: "12px", minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: "8px" },
              children: [
                e.jsxs("div", {
                  style: { display: "flex", alignItems: "center", gap: "8px", flexWrap: "wrap" },
                  children: [
                    e.jsx("h3", { children: "nara-web" }),
                    Os && e.jsx("span", { style: Nr("info"), children: "상단 고정됨" }),
                    Ys === "pause" && e.jsx("span", { style: Nr("warn"), children: "저장소 잠김" }),
                    Ys === "cancel" && e.jsx("span", { style: Nr("bad"), children: "끝내기 잠김" }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: { flexWrap: "wrap", gap: "6px" },
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "open-factory-view",
                      onClick: () => ts("factory"),
                      style: { border: "1px solid var(--line)", background: "var(--s2)" },
                      children: "자동화 보기",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      "data-testid": "project-more-btn",
                      onClick: () => es((G) => !G),
                      style: { border: "1px solid var(--line)" },
                      children: "더 보기",
                    }),
                  ],
                }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              style: { flexWrap: "wrap", gap: "6px" },
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: Vs === "work" ? "on" : "",
                  onClick: () => ts("work"),
                  style: { border: "1px solid var(--line)" },
                  children: "작업 탭",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: Vs === "chat" ? "on" : "",
                  onClick: () => ts("chat"),
                  style: { border: "1px solid var(--line)" },
                  children: "프로젝트 대화",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: Vs === "factory" ? "on" : "",
                  onClick: () => ts("factory"),
                  style: { border: "1px solid var(--line)" },
                  children: "팩토리 보기",
                }),
              ],
            }),
            Vs === "work" &&
              e.jsxs("div", {
                style: sr,
                children: [
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "project-open-pm-chat",
                        onClick: () => ts("chat"),
                        style: { border: "1px solid var(--line)", background: "var(--card)" },
                        children: "담당 PM",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "project-new-chat-link",
                        onClick: () => {
                          B("task"), c("start");
                        },
                        style: { border: "1px solid var(--line)", background: "var(--card)" },
                        children: "새 대화",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "project-scope-more-link",
                        onClick: () => es(!0),
                        style: { border: "1px solid var(--line)", background: "var(--card)" },
                        children: "자세히",
                      }),
                    ],
                  }),
                  e.jsx("small", { children: "이 저장소의 격리 상태가 확인되었습니다." }),
                ],
              }),
            Vs === "chat" &&
              e.jsxs("div", {
                style: Pc,
                children: [
                  e.jsx("h3", { children: "담당 PM 대화" }),
                  e.jsx("p", {
                    children: "nara-web 릴리스 우선순위와 잠금 상태를 정리하는 대화입니다.",
                  }),
                  e.jsx(NaraControls.Button, {
                    type: "button",
                    onClick: () => ts("work"),
                    style: { border: "1px solid var(--line)", alignSelf: "flex-start" },
                    children: "작업 탭으로 돌아가기",
                  }),
                ],
              }),
            _t &&
              e.jsxs("div", {
                role: "region",
                "aria-label": "프로젝트 더 보기 시트",
                style: lc,
                children: [
                  e.jsxs("div", {
                    className: "between",
                    style: { flexWrap: "wrap", gap: "6px" },
                    children: [
                      e.jsx("h3", { children: "더 보기 · 잠금 제어" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => es(!1),
                        style: { border: "1px solid var(--line)" },
                        children: "시트 닫기",
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    style: sr,
                    children: [
                      e.jsx("strong", { children: "격리·복구 상세" }),
                      e.jsxs("div", {
                        className: "pair",
                        style: {
                          display: "flex",
                          justifyContent: "space-between",
                          flexWrap: "wrap",
                        },
                        children: [
                          e.jsx("small", { children: "격리 상태" }),
                          e.jsx("span", { children: "정상 (호스트 검증됨)" }),
                        ],
                      }),
                      e.jsxs("div", {
                        className: "pair",
                        style: {
                          display: "flex",
                          justifyContent: "space-between",
                          flexWrap: "wrap",
                        },
                        children: [
                          e.jsx("small", { children: "복구 이력" }),
                          e.jsx("span", { children: "최근 24시간 이상 없음" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "project-more-pin",
                        onClick: () => yn((G) => !G),
                        style: { border: "1px solid var(--line)", background: "var(--s2)" },
                        children: Os ? "고정 해제" : "위에 고정",
                      }),
                      Ys === "none"
                        ? e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "af-hold-button-pause",
                            onClick: () => Dl("pause"),
                            style: { border: "1px solid var(--line)", background: "var(--s2)" },
                            children: "자동 작업 잠금",
                          })
                        : e.jsx(NaraControls.Button, {
                            type: "button",
                            "data-testid": "af-hold-button-clear",
                            onClick: () => Dl("none"),
                            style: { border: "1px solid var(--line)", background: "var(--s2)" },
                            children: "잠김 해제",
                          }),
                      Ys !== "cancel" &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          "data-testid": "af-hold-button-cancel-trigger",
                          onClick: () => fs(!0),
                          style: { border: "1px solid var(--red)", color: "var(--red)" },
                          children: "작업 끝내기 · 잠금",
                        }),
                    ],
                  }),
                  wn.length > 0 && e.jsxs("small", { children: ["최근 잠금 요청: ", wn[0]] }),
                ],
              }),
            zs &&
              e.jsxs(NaraControls.DialogPanel, {
                role: "dialog",
                "aria-label": "저장소 작업 끝내기 · 잠금 확인",
                style: lc,
                children: [
                  e.jsx("h3", { children: "저장소 작업 끝내기 · 잠금 확인" }),
                  e.jsx("p", {
                    children: "nara-web에서 진행 중인 작업을 끝내고 새 자동 작업을 잠급니다.",
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => fs(!1),
                        style: { border: "1px solid var(--line)" },
                        children: "취소",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        "data-testid": "af-cancel-hold-confirm",
                        onClick: () => {
                          fs(!1), Dl("cancel");
                        },
                        children: "작업 끝내기 · 잠금 실행",
                      }),
                    ],
                  }),
                ],
              }),
            Vs === "factory" &&
              e.jsxs("div", {
                style: Pc,
                "aria-label": "자동화 실행 설정",
                children: [
                  e.jsx("div", {
                    className: "between",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: e.jsxs("div", {
                      style: {
                        display: "flex",
                        alignItems: "center",
                        gap: "8px",
                        flexWrap: "wrap",
                      },
                      children: [
                        e.jsx("h3", { children: "자동화 실행 설정 · nara-web" }),
                        e.jsx("span", {
                          style: Nr(ys === "running" ? "ok" : ys === "stopped" ? "bad" : "warn"),
                          children:
                            ys === "running"
                              ? "실행 예정"
                              : ys === "draining"
                                ? "마무리 후 쉬기"
                                : ys === "paused"
                                  ? "일시정지됨"
                                  : "다음 실행 꺼짐",
                        }),
                      ],
                    }),
                  }),
                  e.jsx("small", {
                    children:
                      ys === "running"
                        ? "다음 자동 실행: 오늘 16:00 예정 (이 프로젝트만 적용)"
                        : ys === "draining"
                          ? `현재 작업 마무리 뒤 다음 자동 실행을 쉽니다. (시간 제한: ${Gt})`
                          : ys === "paused"
                            ? "다음 자동 회차만 일시정지된 상태입니다."
                            : "이 프로젝트의 다음 자동 실행 설정이 꺼져 있습니다.",
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    ref: Cs,
                    children: [
                      ys === "running" &&
                        e.jsxs(e.Fragment, {
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => Qt((G) => !G),
                              style: { border: "1px solid var(--line)", background: "var(--s2)" },
                              children: "다음 실행 제어",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              onClick: () => Ls("paused"),
                              style: { border: "1px solid var(--line)" },
                              children: "다음 회차 쉬기",
                            }),
                          ],
                        }),
                      (ys === "draining" || ys === "paused") &&
                        e.jsxs(e.Fragment, {
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              "data-testid": "factory-drain-resume",
                              disabled: _s,
                              onClick: fi,
                              children: _s ? "다시 켜는 중…" : "다시 켜기",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "data-testid": "kill-switch-now",
                              onClick: () => Mn(!0),
                              style: { border: "1px solid var(--red)", color: "var(--red)" },
                              children: "다음 실행 바로 끄기",
                            }),
                          ],
                        }),
                      ys === "stopped" &&
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: () => {
                            Ls("running"), j("이 프로젝트의 자동 실행 설정을 켰습니다.", "ok");
                          },
                          children: "자동 실행 설정 켜기",
                        }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "factory-guide-open",
                        onClick: () => qn("overview"),
                        style: { border: "1px solid var(--line)" },
                        children: "운영 안내",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "info-hint",
                        "aria-expanded": !!js,
                        onMouseEnter: () => je(!0),
                        onMouseLeave: () => je(!1),
                        onFocus: () => zt(!0),
                        onBlur: () => zt(!1),
                        onKeyDown: (G) => {
                          G.key === "Escape" &&
                            js &&
                            (G.preventDefault(), G.stopPropagation(), Ws(!1), je(!1), zt(!1));
                        },
                        onClick: () => {
                          tn ? (Ws(!1), je(!1), zt(!1)) : Ws(!0);
                        },
                        style: {
                          border: "none",
                          borderBottom: "1px dotted var(--fg3)",
                          borderRadius: 0,
                          padding: "2px 4px",
                          minHeight: "28px",
                        },
                        children: "마무리 중 ?",
                      }),
                      js && e.jsx("div", { role: "tooltip", style: Uw, children: ml[js] }),
                    ],
                  }),
                  jn &&
                    ys === "running" &&
                    e.jsxs("div", {
                      style: sr,
                      role: "menu",
                      "aria-label": "다음 실행 제어 메뉴",
                      children: [
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          role: "menuitem",
                          "data-testid": "kill-switch-drain",
                          onClick: () => {
                            Qt(!1), ht(!0);
                          },
                          style: { border: "1px solid var(--line)", background: "var(--card)" },
                          children: "현재 작업 뒤 끄기",
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          role: "menuitem",
                          "data-testid": "kill-switch-now",
                          onClick: () => {
                            Qt(!1), Mn(!0);
                          },
                          style: {
                            border: "1px solid var(--red)",
                            color: "var(--red)",
                            background: "var(--card)",
                          },
                          children: "다음 실행 바로 끄기",
                        }),
                      ],
                    }),
                  e.jsxs("div", {
                    style: sr,
                    children: [
                      e.jsx("small", { children: "확인 필요 구역" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "data-testid": "factory-guide-link",
                        onClick: () => qn("needs-you"),
                        style: {
                          padding: 0,
                          minHeight: "28px",
                          textDecoration: "underline",
                          color: "var(--blue)",
                          alignSelf: "flex-start",
                        },
                        children: "확인 필요 구역 안내 보기",
                      }),
                    ],
                  }),
                ],
              }),
            Ue &&
              e.jsxs(NaraControls.DialogPanel, {
                role: "dialog",
                "aria-label": "현재 작업 뒤 자동 실행을 끌까요?",
                style: lc,
                children: [
                  e.jsx("h3", { children: "현재 작업 뒤 자동 실행을 끌까요?" }),
                  e.jsxs(NaraControls.Label, {
                    style: Tn,
                    children: [
                      e.jsx("span", { children: "시간 제한" }),
                      e.jsxs(NaraControls.Select, {
                        value: Gt,
                        onChange: (G) => Ot(G.target.value),
                        style: zn,
                        children: [
                          e.jsx(NaraControls.Option, { value: "제한 없음", children: "제한 없음" }),
                          e.jsx(NaraControls.Option, { value: "15분", children: "15분" }),
                          e.jsx(NaraControls.Option, { value: "30분", children: "30분" }),
                          e.jsx(NaraControls.Option, { value: "1시간", children: "1시간" }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => ht(!1),
                        style: { border: "1px solid var(--line)" },
                        children: "취소",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          ht(!1),
                            Ls("draining"),
                            j(`현재 작업 뒤 자동 실행을 끄도록 설정했습니다. (${Gt})`, "warn");
                        },
                        children: "설정 적용",
                      }),
                    ],
                  }),
                ],
              }),
            vs &&
              e.jsxs(NaraControls.DialogPanel, {
                role: "dialog",
                "aria-label": "nara-web 자동 실행을 끌까요?",
                style: lc,
                children: [
                  e.jsx("h3", { children: "nara-web 자동 실행을 끌까요?" }),
                  e.jsx("p", {
                    children:
                      "이 프로젝트의 다음 자동 실행을 끕니다. 다른 대화와 예약에는 영향을 주지 않습니다.",
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => Mn(!1),
                        style: { border: "1px solid var(--line)" },
                        children: "취소",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => {
                          Mn(!1), Ls("stopped"), j("nara-web 자동 실행 설정을 껐습니다.", "bad");
                        },
                        children: "자동 실행 끄기",
                      }),
                    ],
                  }),
                ],
              }),
            Yt &&
              e.jsxs(NaraControls.DialogPanel, {
                role: "dialog",
                "aria-label": "팩토리 안내 시트",
                style: lc,
                children: [
                  e.jsxs("div", {
                    className: "between",
                    style: { flexWrap: "wrap", gap: "6px" },
                    children: [
                      e.jsx("h3", { children: "팩토리 안내 시트" }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => en(!1),
                        style: { border: "1px solid var(--line)" },
                        children: "안내 닫기",
                      }),
                    ],
                  }),
                  e.jsx("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "6px" },
                    children: by.map((G) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          className: Rs === G.id ? "on" : "",
                          onClick: () => nn(G.id),
                          style: { border: "1px solid var(--line)" },
                          children: G.title,
                        },
                        G.id,
                      ),
                    ),
                  }),
                  by
                    .filter((G) => G.id === Rs)
                    .map((G) =>
                      e.jsxs(
                        "div",
                        {
                          style: sr,
                          "data-guide-section": G.id,
                          children: [
                            e.jsx("strong", { children: G.title }),
                            e.jsx("p", { children: G.body }),
                          ],
                        },
                        G.id,
                      ),
                    ),
                ],
              }),
          ],
        }),
      r === "bot-wf" &&
        e.jsxs("div", {
          className: "unit",
          style: { display: "flex", flexDirection: "column", gap: "12px", minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "between",
              style: { flexWrap: "wrap", gap: "8px" },
              children: [
                e.jsx("h3", { children: "봇 워크플로우 편집기" }),
                e.jsxs("small", { children: ["저장 ", gi, "회 · 위임 실행 ", Xl, "회"] }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              style: { flexWrap: "wrap", gap: "10px" },
              children: [
                e.jsxs(NaraControls.Label, {
                  style: xu,
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: Hs,
                      onChange: (G) => ps(G.target.checked),
                    }),
                    e.jsx("span", { children: "프로젝트 목록 있음" }),
                  ],
                }),
                e.jsxs(NaraControls.Label, {
                  style: xu,
                  children: [
                    e.jsx(NaraControls.Input, {
                      type: "checkbox",
                      checked: Rn,
                      onChange: (G) => cl(G.target.checked),
                    }),
                    e.jsx("span", { children: "위임 기능 켜짐" }),
                  ],
                }),
              ],
            }),
            an.map((G, _e) => {
              const xt = G.kind === "check" || G.kind === "decide_rule",
                Tt = ["gt", "gte", "lt", "lte"].includes(G.op),
                Qn = ["exists", "non_empty"].includes(G.op),
                Xn = an.slice(_e + 1),
                yi = An[G.id] || [];
              return e.jsxs(
                "div",
                {
                  style: Pc,
                  "data-step-id": G.id,
                  children: [
                    e.jsxs("div", {
                      className: "between",
                      style: { flexWrap: "wrap", gap: "6px" },
                      children: [
                        e.jsxs("strong", { children: [_e + 1, ". ", G.title, " (", G.kind, ")"] }),
                        G.kind === "delegate_af" &&
                          e.jsx(NaraControls.Button, {
                            type: "button",
                            onClick: () => ai(G.id),
                            style: {
                              border: "1px solid var(--line)",
                              minHeight: "28px",
                              padding: "0 8px",
                            },
                            children: "단계 제거",
                          }),
                      ],
                    }),
                    xt &&
                      e.jsxs("div", {
                        style: { display: "flex", flexDirection: "column", gap: "8px" },
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: Tn,
                            children: [
                              e.jsxs("span", { children: [G.title, " 상태 키"] }),
                              e.jsx(NaraControls.Input, {
                                type: "text",
                                "data-testid": "workflow-predicate-state-key",
                                value: G.stateKey,
                                onChange: (os) => pl(G.id, { stateKey: os.target.value }),
                                style: zn,
                              }),
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: Tn,
                            children: [
                              e.jsxs("span", { children: [G.title, " 연산자"] }),
                              e.jsxs(NaraControls.Select, {
                                "data-testid": "workflow-predicate-op",
                                value: G.op,
                                onChange: (os) => {
                                  const fl = os.target.value,
                                    ls = ["gt", "gte", "lt", "lte"].includes(fl);
                                  pl(G.id, { op: fl, valueType: ls ? "number" : G.valueType });
                                },
                                style: zn,
                                children: [
                                  e.jsx(NaraControls.Option, { value: "equals", children: "equals" }),
                                  e.jsx(NaraControls.Option, { value: "not_equals", children: "not_equals" }),
                                  e.jsx(NaraControls.Option, { value: "gt", children: "gt" }),
                                  e.jsx(NaraControls.Option, { value: "gte", children: "gte" }),
                                  e.jsx(NaraControls.Option, { value: "lt", children: "lt" }),
                                  e.jsx(NaraControls.Option, { value: "lte", children: "lte" }),
                                  e.jsx(NaraControls.Option, { value: "exists", children: "exists" }),
                                  e.jsx(NaraControls.Option, { value: "non_empty", children: "non_empty" }),
                                ],
                              }),
                            ],
                          }),
                          !Qn &&
                            e.jsxs(e.Fragment, {
                              children: [
                                e.jsxs(NaraControls.Label, {
                                  style: Tn,
                                  children: [
                                    e.jsxs("span", { children: [G.title, " 형식"] }),
                                    e.jsxs(NaraControls.Select, {
                                      "data-testid": "workflow-predicate-type",
                                      disabled: Tt,
                                      value: Tt ? "number" : G.valueType,
                                      onChange: (os) => {
                                        const fl = os.target.value;
                                        pl(G.id, {
                                          valueType: fl,
                                          value:
                                            fl === "boolean"
                                              ? "true"
                                              : fl === "null"
                                                ? ""
                                                : G.value,
                                        });
                                      },
                                      style: zn,
                                      children: [
                                        e.jsx(NaraControls.Option, { value: "string", children: "string" }),
                                        e.jsx(NaraControls.Option, { value: "number", children: "number" }),
                                        e.jsx(NaraControls.Option, { value: "boolean", children: "boolean" }),
                                        e.jsx(NaraControls.Option, { value: "null", children: "null" }),
                                      ],
                                    }),
                                  ],
                                }),
                                (Tt ? "number" : G.valueType) === "boolean"
                                  ? e.jsxs(NaraControls.Label, {
                                      style: Tn,
                                      children: [
                                        e.jsxs("span", { children: [G.title, " 불리언 값"] }),
                                        e.jsxs(NaraControls.Select, {
                                          "data-testid": "workflow-predicate-boolean",
                                          value: G.value === "false" ? "false" : "true",
                                          onChange: (os) => pl(G.id, { value: os.target.value }),
                                          style: zn,
                                          children: [
                                            e.jsx(NaraControls.Option, { value: "true", children: "true" }),
                                            e.jsx(NaraControls.Option, { value: "false", children: "false" }),
                                          ],
                                        }),
                                      ],
                                    })
                                  : (Tt ? "number" : G.valueType) === "null"
                                    ? e.jsx("small", {
                                        children:
                                          "null 값과 비교합니다. 별도 값 입력이 필요하지 않습니다.",
                                      })
                                    : e.jsxs(NaraControls.Label, {
                                        style: Tn,
                                        children: [
                                          e.jsxs("span", { children: [G.title, " 비교 값"] }),
                                          e.jsx(NaraControls.Input, {
                                            type: "text",
                                            "data-testid": "workflow-predicate-value",
                                            value: G.value,
                                            onChange: (os) => pl(G.id, { value: os.target.value }),
                                            style: zn,
                                          }),
                                        ],
                                      }),
                              ],
                            }),
                        ],
                      }),
                    G.kind === "decide_rule" &&
                      e.jsxs("div", {
                        className: "bar",
                        style: { flexWrap: "wrap", gap: "8px", alignItems: "flex-end" },
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: { ...Tn, flex: "1 1 130px" },
                            children: [
                              e.jsx("span", { children: "참일 때 다음 단계" }),
                              e.jsxs(NaraControls.Select, {
                                "data-testid": "workflow-then-next",
                                value: G.thenNext,
                                onChange: (os) => pl(G.id, { thenNext: os.target.value }),
                                style: zn,
                                children: [
                                  e.jsx(NaraControls.Option, { value: "", children: "선택하세요" }),
                                  Xn.map((os) =>
                                    e.jsx(NaraControls.Option, { value: os.id, children: os.title }, os.id),
                                  ),
                                  e.jsx(NaraControls.Option, {
                                    value: "__END__",
                                    children: "워크플로우 종료",
                                  }),
                                ],
                              }),
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: { ...Tn, flex: "1 1 130px" },
                            children: [
                              e.jsx("span", { children: "거짓일 때 다음 단계" }),
                              e.jsxs(NaraControls.Select, {
                                "data-testid": "workflow-else-next",
                                value: G.elseNext,
                                onChange: (os) => pl(G.id, { elseNext: os.target.value }),
                                style: zn,
                                children: [
                                  e.jsx(NaraControls.Option, { value: "", children: "선택하세요" }),
                                  Xn.map((os) =>
                                    e.jsx(NaraControls.Option, { value: os.id, children: os.title }, os.id),
                                  ),
                                  e.jsx(NaraControls.Option, {
                                    value: "__END__",
                                    children: "워크플로우 종료",
                                  }),
                                ],
                              }),
                            ],
                          }),
                        ],
                      }),
                    G.kind === "delegate_af" &&
                      e.jsxs("div", {
                        style: { display: "flex", flexDirection: "column", gap: "8px" },
                        children: [
                          !Rn &&
                            e.jsx("div", {
                              style: Bc,
                              children: e.jsx("small", {
                                children:
                                  "위임 기능이 꺼져 있어 이 단계는 현재 실행할 수 없습니다.",
                              }),
                            }),
                          Hs
                            ? e.jsxs(NaraControls.Label, {
                                style: Tn,
                                children: [
                                  e.jsx("span", { children: "위임 저장소" }),
                                  e.jsxs(NaraControls.Select, {
                                    "data-testid": "workflow-delegate-repo-select",
                                    value: G.repoId,
                                    onChange: (os) => pl(G.id, { repoId: os.target.value }),
                                    style: zn,
                                    children: [
                                      e.jsx(NaraControls.Option, { value: "nara-web", children: "nara-web" }),
                                      e.jsx(NaraControls.Option, {
                                        value: "nara-server",
                                        children: "nara-server",
                                      }),
                                    ],
                                  }),
                                ],
                              })
                            : e.jsxs(NaraControls.Label, {
                                style: Tn,
                                children: [
                                  e.jsx("span", { children: "repoId" }),
                                  e.jsx(NaraControls.Input, {
                                    type: "text",
                                    "data-testid": "workflow-delegate-repo-input",
                                    value: G.repoId,
                                    onChange: (os) => pl(G.id, { repoId: os.target.value }),
                                    style: zn,
                                  }),
                                ],
                              }),
                          e.jsxs(NaraControls.Label, {
                            style: Tn,
                            children: [
                              e.jsx("span", { children: "위임 작업 내용" }),
                              e.jsx(NaraControls.Multiline, {
                                rows: 2,
                                "data-testid": "workflow-delegate-task-input",
                                value: G.task,
                                onChange: (os) => pl(G.id, { task: os.target.value }),
                                style: zn,
                              }),
                            ],
                          }),
                        ],
                      }),
                    yi.length > 0 &&
                      e.jsx("div", {
                        style: hu,
                        role: "alert",
                        children: yi.map((os) =>
                          e.jsx("small", { style: { color: "var(--red)" }, children: os }, os),
                        ),
                      }),
                  ],
                },
                G.id,
              );
            }),
            e.jsx("div", {
              className: "bar",
              style: { flexWrap: "wrap", gap: "8px" },
              children: e.jsx(NaraControls.Button, {
                type: "button",
                className: "primary",
                onClick: ri,
                children: "저장",
              }),
            }),
          ],
        }),
      r === "delegate" &&
        e.jsxs("div", {
          className: "unit",
          style: { display: "flex", flexDirection: "column", gap: "12px", minWidth: 0 },
          children: [
            e.jsxs("div", {
              className: "bar",
              style: { flexWrap: "wrap", gap: "6px" },
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: ke === "bot" ? "on" : "",
                  onClick: () => {
                    rt("bot"), Cn(!1), Zn(null);
                  },
                  style: { border: "1px solid var(--line)" },
                  children: "1:1 봇 맡기기",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  className: ke === "room" ? "on" : "",
                  onClick: () => {
                    rt("room"), Cn(!1), Zn(null);
                  },
                  style: { border: "1px solid var(--line)" },
                  children: "그룹 방 맡기기",
                }),
              ],
            }),
            ke === "bot"
              ? e.jsxs("div", {
                  style: Pc,
                  children: [
                    e.jsx("h3", { children: "빌드 봇" }),
                    e.jsx("p", { children: "자율 3단계 · 대기 중" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      "data-testid": "bot-delegate-af-open",
                      onClick: () => {
                        Cn(!0), Zn(null);
                      },
                      style: { alignSelf: "flex-start" },
                      children: "코드 작업 맡기기",
                    }),
                  ],
                })
              : e.jsxs("div", {
                  style: Pc,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: Tn,
                      children: [
                        e.jsx("span", { children: "그룹 방 선택" }),
                        e.jsx(NaraControls.Select, {
                          value: Pt,
                          onChange: (G) => {
                            const _e = G.target.value;
                            sl(_e), Cn(!1), Zn(null);
                            const xt = Lh.find((Tt) => Tt.id === _e);
                            Ln(xt && xt.bots[0] ? xt.bots[0].id : "");
                          },
                          style: zn,
                          children: Lh.map((G) =>
                            e.jsxs(
                              NaraControls.Option,
                              {
                                value: G.id,
                                children: [
                                  G.name,
                                  G.archived
                                    ? " (보관됨)"
                                    : G.externalInput
                                      ? " (외부 입력 감지)"
                                      : G.bots.length === 0
                                        ? " (위임 봇 없음)"
                                        : "",
                                ],
                              },
                              G.id,
                            ),
                          ),
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "between",
                      style: { flexWrap: "wrap", gap: "8px" },
                      children: [
                        e.jsxs("div", {
                          children: [
                            e.jsx("strong", { children: Xt.name }),
                            e.jsx("small", {
                              style: { display: "block" },
                              children: Xt.archived
                                ? "보관된 방에서는 맡길 수 없습니다."
                                : Xt.bots.length === 0
                                  ? "위임 가능한 봇이 없습니다."
                                  : `위임 가능 봇 ${Xt.bots.length}명`,
                            }),
                          ],
                        }),
                        e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          "data-testid": "room-delegate-af-open",
                          disabled: Xt.archived || Xt.bots.length === 0,
                          onClick: () => {
                            Xt.bots[0] && Ln(Xt.bots[0].id), Cn(!0), Zn(null);
                          },
                          children: "코드 작업 맡기기",
                        }),
                      ],
                    }),
                  ],
                }),
            Bl &&
              e.jsxs(NaraControls.DialogPanel, {
                role: "dialog",
                "aria-label": "코드 작업 맡기기 창",
                style: lc,
                children: [
                  e.jsx("h3", {
                    children:
                      ke === "room"
                        ? `${Xt.name} · 코드 작업 맡기기`
                        : "빌드 봇 · 코드 작업 맡기기",
                  }),
                  ke === "room" &&
                    Xt.externalInput &&
                    e.jsxs("div", {
                      style: Bc,
                      role: "alert",
                      children: [
                        e.jsx("p", {
                          children: "외부 입력이 감지된 방에서는 바로 맡길 수 없습니다.",
                        }),
                        e.jsxs(NaraControls.Button, {
                          type: "button",
                          onClick: () => {
                            Cn(!1), ts("work"), c("project");
                          },
                          style: {
                            border: "1px solid var(--amb)",
                            background: "var(--card)",
                            color: "var(--fg)",
                            alignSelf: "flex-start",
                          },
                          children: [Xt.project, " 프로젝트 열기"],
                        }),
                      ],
                    }),
                  ke === "room" &&
                    e.jsxs(NaraControls.Label, {
                      style: Tn,
                      children: [
                        e.jsx("span", { children: "위임할 봇" }),
                        e.jsx(NaraControls.Select, {
                          "data-testid": "room-delegate-af-bot",
                          value: Us,
                          onChange: (G) => Ln(G.target.value),
                          style: zn,
                          children: Xt.bots.map((G) =>
                            e.jsx(NaraControls.Option, { value: G.id, children: G.name }, G.id),
                          ),
                        }),
                      ],
                    }),
                  e.jsxs(NaraControls.Label, {
                    style: Tn,
                    children: [
                      e.jsx("span", { children: "할 일" }),
                      e.jsx(NaraControls.Multiline, {
                        rows: 2,
                        "data-testid": "bot-delegate-af-task",
                        value: Dn,
                        placeholder: "맡길 코드 작업을 구체적으로 적어 주세요.",
                        onChange: (G) => Sn(G.target.value),
                        style: zn,
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px", alignItems: "flex-end" },
                    children: [
                      e.jsxs(NaraControls.Label, {
                        style: { ...Tn, flex: "1 1 130px" },
                        children: [
                          e.jsx("span", { children: "프로젝트" }),
                          e.jsxs(NaraControls.Select, {
                            "data-testid": "bot-delegate-af-project",
                            value: Jn,
                            onChange: (G) => Ol(G.target.value),
                            style: zn,
                            children: [
                              e.jsx(NaraControls.Option, { value: "nara-web", children: "nara-web" }),
                              e.jsx(NaraControls.Option, { value: "nara-server", children: "nara-server" }),
                              e.jsx(NaraControls.Option, { value: "nara-mobile", children: "nara-mobile" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: { ...Tn, flex: "1 1 130px" },
                        children: [
                          e.jsx("span", { children: "작업 흐름" }),
                          e.jsx(NaraControls.Select, {
                            "data-testid": "bot-delegate-af-composition",
                            value: rn,
                            onChange: (G) => xl(G.target.value),
                            style: zn,
                            children: Ze.map((G) =>
                              e.jsx(NaraControls.Option, { value: G.id, children: G.name }, G.id),
                            ),
                          }),
                        ],
                      }),
                    ],
                  }),
                  e.jsx("small", {
                    children:
                      Jn === "nara-server" || rn === "review-guard"
                        ? "이 대상은 소유자 승인 후 작업을 시작합니다."
                        : "보내면 즉시 작업을 맡기고 결과를 표시합니다.",
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { flexWrap: "wrap", gap: "8px" },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => Cn(!1),
                        style: { border: "1px solid var(--line)" },
                        children: "닫기",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        "data-testid": "bot-delegate-af-submit",
                        disabled: !Dn.trim() || (ke === "room" && Xt.externalInput),
                        onClick: Tl,
                        children: "맡기기",
                      }),
                    ],
                  }),
                ],
              }),
            Js &&
              e.jsxs("div", {
                style: Js.needsApproval ? Bc : ad,
                role: "status",
                children: [
                  e.jsx("strong", { children: Js.status }),
                  e.jsx("small", {
                    children: Js.needsApproval
                      ? "소유자 승인 대기 중입니다."
                      : "작업 요청이 서버에 접수되었습니다.",
                  }),
                  e.jsx("small", { children: Js.endpoint }),
                  e.jsxs("div", {
                    className: "pair",
                    style: { display: "flex", justifyContent: "space-between", flexWrap: "wrap" },
                    children: [
                      e.jsx("small", { children: "대상" }),
                      e.jsxs("span", {
                        children: [Js.bot, " · ", Js.project, " · ", Js.composition],
                      }),
                    ],
                  }),
                  e.jsx("small", { children: Js.task }),
                ],
              }),
          ],
        }),
    ],
  });
}
const Xw = {
  158: "qa",
  159: "qa",
  160: "qa",
  161: "qa",
  517: "qa",
  518: "qa",
  519: "qa",
  520: "qa",
  742: "mobile",
  743: "mobile",
  744: "mobile",
  745: "mobile",
  746: "mobile",
  747: "mobile",
  492: "studio",
  493: "studio",
  494: "studio",
  495: "studio",
  496: "studio",
  497: "studio",
  498: "studio",
  499: "studio",
  500: "studio",
  501: "incident",
  502: "incident",
  503: "incident",
  504: "incident",
  505: "incident",
  506: "incident",
  507: "incident",
  508: "incident",
  509: "incident",
  510: "incident",
  511: "incident",
  512: "incident",
  513: "incident",
  514: "incident",
  515: "incident",
  516: "incident",
  843: "watch",
  844: "watch",
  845: "watch",
  846: "watch",
  847: "watch",
  848: "watch",
  854: "checks",
  855: "checks",
};
const $w = [
  {
    id: "qa-req-201",
    title: "결제 응답 화면 점검",
    surface: "Web",
    status: "draft",
    verdict: "대기",
    attempts: [{ id: "att-1", label: "시도 1 · 초안", summary: "아직 승인되지 않았습니다." }],
    evidence: null,
  },
  {
    id: "qa-req-202",
    title: "로그인 재진입 흐름 점검",
    surface: "Android",
    status: "approved",
    verdict: "통과",
    attempts: [
      { id: "att-2a", label: "시도 1 · 15:10", summary: "화면 캡처 2장 · 노드 14개" },
      { id: "att-2b", label: "시도 2 · 15:24", summary: "재실행 통과 · 오류 0건" },
    ],
    evidence: {
      name: "login-reentry-log.txt",
      size: "4.2 KB",
      body: "로그인 재진입 테스트 로그 (예시 데이터)",
    },
  },
  {
    id: "qa-req-203",
    title: "푸시 알림 허용 확인",
    surface: "iOS",
    status: "draft",
    verdict: "대기",
    attempts: [{ id: "att-3", label: "시도 1 · 초안", summary: "iOS 시뮬레이터 점검 대기" }],
    evidence: null,
  },
  {
    id: "qa-req-204",
    title: "작업 패널 단축키 확인",
    surface: "GPUI",
    status: "draft",
    verdict: "대기",
    attempts: [{ id: "att-4", label: "시도 1 · 초안", summary: "데스크톱 브라우저 점검 대기" }],
    evidence: null,
  },
];
const Hh = [
  {
    id: "ev-1",
    layer: "UI 관찰",
    title: "검색 결과 여백 확인",
    note: "1440px 및 390px에서 겹침 없음",
    status: "관찰 기록됨 · 승인 아님",
  },
  {
    id: "ev-2",
    layer: "UI 관찰",
    title: "다크 모드 대비 확인",
    note: "보조 문구 가독성 확인",
    status: "관찰 기록됨 · 승인 아님",
  },
  {
    id: "ev-3",
    layer: "수동 확인",
    title: "권한 팝업 수동 점검",
    build: "build-124 (2026.12.29)",
    target: "iOS 18 · Android 15",
    status: "관찰 기록됨 · 승인 아님",
  },
  {
    id: "ev-4",
    layer: "스토어 심사",
    title: "심사용 스크린샷 메모",
    build: "build-124",
    target: "스토어 심사 참고 자료",
    status: "관찰 기록됨 · 승인 아님",
  },
];
const xp = [
  { id: "android-pixel9", name: "Pixel 9 · Android 15", platform: "android", state: "running" },
  {
    id: "android-tab-stop",
    name: "Galaxy Tab · Android 14",
    platform: "android",
    state: "stopped",
  },
  { id: "ios-sim-16", name: "iPhone 16 · iOS 18", platform: "ios", state: "running" },
];
const Gh = {
  "7일": { bots: "활성 6개", passRate: "94.2%", failures: "3건", avgLatency: "1.8초" },
  "14일": { bots: "활성 6개", passRate: "92.8%", failures: "7건", avgLatency: "2.1초" },
  "30일": { bots: "활성 6개", passRate: "91.4%", failures: "15건", avgLatency: "2.3초" },
};
const _w = [
  {
    id: "hc-1",
    skillId: "search-ranker",
    skillPath: "skills/search-ranker.md",
    maxRounds: 3,
    result: "통과 · 점수 0.88 → 0.93",
    at: "14:20",
  },
  {
    id: "hc-2",
    skillId: "log-triage",
    skillPath: "skills/log-triage.md",
    maxRounds: 2,
    result: "유지 · 변화 없음",
    at: "11:05",
  },
];
const eM = [
  {
    id: "rp-301",
    title: "안드로이드 목록 스크롤 끊김",
    summary: "항목 50개 이상일 때 프레임 지연 발생",
    log: "Choreographer: Skipped 34 frames",
    surface: "Android",
    baseline: "HEAD~1",
    target: "main",
    route: "mobile/list",
    status: "approved",
    assignedNode: null,
    runState: "idle",
  },
  {
    id: "rp-302",
    title: "결제 완료 배너 중복 노출",
    summary: "새로고침 뒤 같은 알림이 두 번 뜸",
    log: "Banner already mounted for order-981",
    surface: "웹",
    baseline: "HEAD~1",
    target: "main",
    route: "app/checkout",
    status: "pending",
    assignedNode: null,
    runState: "idle",
  },
];
const gy = [
  { id: "qa-and-1", label: "Android 노드 A (Pixel 9)", platform: "Android" },
  { id: "qa-and-2", label: "Android 노드 B (Pixel 8)", platform: "Android" },
  { id: "qa-ios-1", label: "iOS 노드 A (iPhone 16)", platform: "iOS" },
];
const tM = [
  {
    id: "inc-101",
    title: "결제 응답 지연",
    status: "confirmed",
    classification: "public",
    ownerRepo: "desk",
    linkedIssue: "namdoo/agentflow-desk#248",
    occurrences: ["occ-101-a", "occ-101-b"],
    targetRepo: "namdoo/agentflow-desk",
    writerId: "desk-local-writer",
    publishEnabled: !1,
    ledger: [
      {
        id: "led-1",
        repo: "namdoo/agentflow-desk",
        action: "update",
        number: "248",
        status: "failed",
        reason: "가짜 수신기 시간 초과",
        approvedKey: "namdoo/agentflow-desk|update|248",
      },
      {
        id: "led-2",
        repo: "namdoo/agentflow-desk",
        action: "create",
        number: "248",
        status: "completed",
        reason: "등록 완료",
        approvedKey: "namdoo/agentflow-desk|create|",
      },
    ],
  },
  {
    id: "inc-102",
    title: "검색 필터 초기화 오류",
    status: "draft",
    classification: "public",
    ownerRepo: "core",
    linkedIssue: "",
    occurrences: ["occ-102-a", "occ-102-b"],
    targetRepo: "namdoo/agentflow-core",
    writerId: "desk-local-writer",
    publishEnabled: !1,
    ledger: [],
  },
  {
    id: "inc-103",
    title: "비공개 토큰 오류",
    status: "confirmed",
    classification: "sensitive",
    ownerRepo: "both",
    linkedIssue: "",
    occurrences: ["occ-103-a"],
    targetRepo: "namdoo/agentflow-desk",
    writerId: "desk-local-writer",
    publishEnabled: !1,
    ledger: [],
  },
];
const sM = {
  assigned: !1,
  reproStatus: "미재현",
  reproCondition: "",
  baseSha: "",
  baseFailedTest: "",
  fixSha: "",
  sameTestPassed: !1,
  normalControlPassed: !1,
  prUrl: "",
  prAuthor: "",
  prMerged: !1,
  mergeSha: "",
  reviewer: "",
  reviewVerdict: "리뷰 대기",
  buildVersion: "",
  buildSha256: "",
  provenanceVerified: !1,
  sampleId: "",
  observedBuildRef: "",
  premiseObserved: !1,
  normalConfirmed: !1,
  lifecycle: "배포 확인 대기",
};
const nM = [
  {
    id: "w-482",
    pr: "#482",
    title: "결제 응답 지연 수정",
    status: "failed",
    signal: "응답 오류율 3.8% (기준 1.0% 초과)",
    startedAt: "2026-12-29 14:40",
    deadlineAt: "2026-12-29 15:10",
    noDeployRecord: !1,
    reason: "배포 직후 오류율 상승으로 사람 확인 필요",
    revert: {
      number: 490,
      url: "https://github.com/namdoo/agentflow-desk/pull/490",
      check: "exact",
    },
  },
  {
    id: "w-485",
    pr: "#485",
    title: "검색 캐시 정리",
    status: "watching",
    signal: "오류 0건 · 응답 평균 88ms",
    startedAt: "2026-12-29 15:20",
    deadlineAt: "2026-12-29 15:50",
    noDeployRecord: !0,
    reason: "배포 기록 대기 중",
    revert: null,
  },
  {
    id: "w-479",
    pr: "#479",
    title: "로그 포맷 통일",
    status: "passed",
    signal: "오류 0건 · 정상 완료",
    startedAt: "2026-12-29 12:00",
    deadlineAt: "2026-12-29 12:30",
    noDeployRecord: !1,
    reason: "",
    revert: null,
  },
  {
    id: "w-476",
    pr: "#476",
    title: "알림 문구 개선",
    status: "unrecognized_state",
    signal: "집계 신호 확인 지연",
    startedAt: "2026-12-29 11:00",
    deadlineAt: "2026-12-29 11:30",
    noDeployRecord: !1,
    reason: "응답 상태 코드 알 수 없음",
    revert: { number: 488, url: "javascript:alert(1)", check: "unknown_check" },
  },
];
function iM(l) {
  const i = String(l || "")
    .trim()
    .match(/^([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)#([1-9]\d*)$/);
  return i ? { repo: i[1], number: i[2], url: `https://github.com/${i[1]}/issues/${i[2]}` } : null;
}
function aM(l) {
  try {
    const i = new URL(String(l || ""));
    return i.protocol === "https:" || i.protocol === "http:";
  } catch {
    return !1;
  }
}
function fy(l) {
  return l === "watching"
    ? "감시 중"
    : l === "passed"
      ? "통과"
      : l === "failed"
        ? "실패"
        : "확인 못 함";
}
function rM(l) {
  return l === "exact"
    ? "되돌리기 범위 일치"
    : l === "pending"
      ? "비교 결과 대기 중"
      : l === "different"
        ? "되돌리기 범위 다름"
        : l === "conflict"
          ? "되돌리기 충돌"
          : "비교 결과 확인 못 함";
}
function oM(l) {
  return /^[1-9]\d*$/.test(String(l || "").trim());
}
function yy(l) {
  return /^[a-zA-Z][a-zA-Z0-9_]*(\.[a-zA-Z0-9_]+)+$/.test(String(l || "").trim());
}
const dM = [
  ["qa", "QA 검증"],
  ["mobile", "모바일 검사"],
  ["studio", "건강 스튜디오"],
  ["incident", "장애 접수"],
  ["watch", "배포 감시"],
  ["checks", "완료 검사"],
];
const Is = { minWidth: 0, maxWidth: "100%", overflowWrap: "anywhere" };
const si = {
  display: "flex",
  flexDirection: "row",
  alignItems: "center",
  gap: 8,
  cursor: "pointer",
};
const ni = { width: "auto", flex: "none", margin: 0 };
const Vl = { display: "flex", flexDirection: "column", gap: 10, minWidth: 0 };
const Ts = { display: "flex", flexWrap: "wrap", gap: 8, alignItems: "center" };
const ui = { color: "var(--amb)" };
const wi = { color: "var(--red)" };
const ga = { color: "var(--green)" };
const uM = { color: "var(--blue)" };
function hM({ line: l }) {
  var Qr, ao, vr;
  const i = Number(l),
    r = Xw[i] || "qa",
    [c, u] = React.useState(r),
    d = i === 158 ? "GPUI" : i === 160 ? "iOS" : i === 161 ? "Android" : "Web",
    h =
      i === 158
        ? "qa-req-204"
        : i === 160
          ? "qa-req-203"
          : i === 161 || i === 518
            ? "qa-req-202"
            : "qa-req-201",
    [x, j] = React.useState("qa"),
    [p, y] = React.useState(d),
    [g, S] = React.useState($w),
    [v, k] = React.useState(h),
    [A, z] = React.useState("att-2b"),
    [w, N] = React.useState(!1),
    [T, D] = React.useState(i === 517),
    [Z, H] = React.useState(""),
    [U, W] = React.useState("smoke"),
    [q, oe] = React.useState(i === 518),
    [J, se] = React.useState(i === 520 ? "error" : "ready"),
    [X, F] = React.useState("전체"),
    [de, B] = React.useState("success"),
    [Y, Q] = React.useState(!1),
    [ee, ce] = React.useState("online"),
    [O, ne] = React.useState("Android·iOS 노드가 모두 온라인입니다."),
    [ie, E] = React.useState(!1),
    [L, re] = React.useState("android-pixel9"),
    [pe, Be] = React.useState(!1),
    [Ke, Xe] = React.useState(null),
    [Ge, De] = React.useState(""),
    [Re, Le] = React.useState(""),
    [bt, Pe] = React.useState(""),
    [jt, He] = React.useState(null),
    [Ee, lt] = React.useState(""),
    [Me, tt] = React.useState(""),
    [it, ft] = React.useState(i === 746 ? "wait" : i === 747 ? "launch_app" : "tap"),
    [At, Dt] = React.useState(""),
    [Mt, ze] = React.useState(""),
    [st, gt] = React.useState(""),
    [le, me] = React.useState("5000"),
    [et, at] = React.useState("400"),
    [It, pt] = React.useState("down"),
    [St, Et] = React.useState("5"),
    [Ze, Ie] = React.useState(""),
    [Ce, Je] = React.useState(""),
    [be, kt] = React.useState(""),
    [ye, ot] = React.useState(""),
    dt = i >= 494 && i <= 496 ? "hill" : i >= 497 && i <= 500 ? "repro" : "health",
    [ct, Jt] = React.useState(dt),
    [cs, Bs] = React.useState("7일"),
    [Ds, Vs] = React.useState(!1),
    [ts, Os] = React.useState(""),
    [yn, Ys] = React.useState(!0),
    [Ft, _t] = React.useState(!1),
    [es, zs] = React.useState(_w),
    [fs, wn] = React.useState(""),
    [Ks, ys] = React.useState(""),
    [Ls, jn] = React.useState(""),
    [Qt, Ue] = React.useState("3"),
    [ht, Gt] = React.useState(i === 495),
    [Ot, vs] = React.useState(""),
    [Mn, _s] = React.useState(""),
    [xs, Yt] = React.useState(""),
    [en, Rs] = React.useState(!1),
    [nn, tn] = React.useState(""),
    [Ws, ln] = React.useState(""),
    [je, ge] = React.useState(eM),
    [zt, Cs] = React.useState(i === 500 ? "rp-301" : "rp-302"),
    [js, an] = React.useState(""),
    [Rt, Hs] = React.useState(""),
    [ps, Rn] = React.useState(""),
    [cl, An] = React.useState("웹"),
    [tl, gi] = React.useState("HEAD~1"),
    [Fs, Xl] = React.useState("main"),
    [ke, rt] = React.useState(""),
    [Pt, sl] = React.useState(!1),
    [Bl, Cn] = React.useState(""),
    [Us, Ln] = React.useState(""),
    [Dn, Sn] = React.useState({}),
    [Jn, Ol] = React.useState(!1),
    [rn, xl] = React.useState(""),
    [Js, Zn] = React.useState("qa-and-1"),
    [Zs, us] = React.useState(!1),
    [cn, Un] = React.useState(!1),
    [qs, Xt] = React.useState(tM),
    [Xs, Sl] = React.useState("inc-101"),
    [Hn, Qs] = React.useState(i >= 508 && i <= 516 ? "tracking" : "draft"),
    [Gn, jl] = React.useState("desk"),
    [kl, $l] = React.useState(!1),
    [Nl, $] = React.useState(""),
    [Ye, yt] = React.useState(""),
    [Ss, ks] = React.useState(""),
    [ol, wl] = React.useState(!1),
    [Vt, Ml] = React.useState([]),
    [Al, gl] = React.useState(""),
    [nl, _l] = React.useState(!0),
    [Dl, fi] = React.useState(!0),
    [qn, pl] = React.useState("namdoo/agentflow-desk"),
    [ai, ri] = React.useState(""),
    [Tl, En] = React.useState(!1),
    [ml, G] = React.useState(i === 507 ? "update" : "create"),
    [_e, xt] = React.useState(i === 507 ? "248" : ""),
    [Tt, Qn] = React.useState(
      i === 507 ? { id: "apr-7001", key: "namdoo/agentflow-desk|update|248", used: !1 } : null,
    ),
    [Xn, yi] = React.useState(!1),
    [os, fl] = React.useState(""),
    [ls, vn] = React.useState(sM),
    [Ll, Pa] = React.useState(!1),
    [la, ia] = React.useState(""),
    [ka, Na] = React.useState(""),
    [Qi, K] = React.useState("0.2.0"),
    [Ae, vt] = React.useState("0.2.0"),
    [is, aa] = React.useState(""),
    [Di, ki] = React.useState("미확인"),
    [Vi, ur] = React.useState(!1),
    [ra, Ki] = React.useState(!1),
    [te, Ct] = React.useState(""),
    [yl, ae] = React.useState(!0),
    [Nt, qt] = React.useState("regression"),
    [$s, on] = React.useState(nM),
    [hr, Nd] = React.useState("w-482"),
    [Jc, Ti] = React.useState(!0),
    [Va, To] = React.useState("30"),
    [qc, zo] = React.useState("production"),
    [uc, Xc] = React.useState("https://status.example.com/health"),
    [$c, xr] = React.useState(!0),
    [jr, Pr] = React.useState("db/migrations"),
    [Br, Ba] = React.useState(!1),
    [wa, pr] = React.useState(""),
    [hc, _c] = React.useState(""),
    oa = React.useRef(500),
    ms = g.find((P) => P.id === v) || g[0],
    Hr = xp.find((P) => P.id === L) || xp[0],
    da = Hr.platform !== "android" || Hr.state !== "running",
    Po = da || pe,
    lo = je.filter((P) => P.status === "pending").length,
    bs = je.find((P) => P.id === zt) || je[0],
    Gr =
      bs && (bs.surface === "Android" || bs.surface === "iOS") && !Zs
        ? gy.filter((P) => P.platform === bs.surface)
        : [],
    dl = qs.find((P) => P.id === Xs) || qs[0],
    jc = `${qn.trim()}|${ml}|${ml === "create" ? "" : _e.trim()}`,
    io = dl.classification !== "public",
    Ji = !!(Tt && !Tt.used && Tt.key === jc),
    Yr = !!(Tt && !Tt.used && Tt.key !== jc),
    Wr = qs.filter((P) => P.id !== dl.id && P.classification === "public"),
    qa = iM(dl.linkedIssue),
    pc = !!(
      ls.prAuthor.trim() &&
      ls.reviewer.trim() &&
      ls.prAuthor.trim().toLowerCase() === ls.reviewer.trim().toLowerCase() &&
      ls.reviewVerdict === "독립 리뷰 승인"
    ),
    pn = $s.find((P) => P.id === hr) || $s[0],
    ua = (P) => {
      k(P), oe(!1);
      const Fe = g.find((Lt) => Lt.id === P);
      Fe && Fe.attempts.length && z(Fe.attempts[0].id);
    },
    br = () => {
      oa.current += 1;
      const P = `qa-req-${oa.current}`,
        Fe = Z.trim() || `${p} 점검 요청 ${oa.current}`,
        Lt = {
          id: P,
          title: Fe,
          surface: p,
          status: "draft",
          verdict: "대기",
          attempts: [{ id: `att-${oa.current}`, label: "시도 1 · 초안", summary: `스위트 ${U}` }],
          evidence: null,
        };
      S((Yn) => [Lt, ...Yn]), k(P), H(""), D(!1), oe(!1);
    },
    Ma = (P, Fe, Lt) => {
      S((Yn) =>
        Yn.map((ha) => {
          if (ha.id !== P) return ha;
          const Ir =
            Fe === "approved"
              ? {
                  name: `${P}-report.txt`,
                  size: "3.1 KB",
                  body: `${ha.title} 산출물 (예시 데이터)`,
                }
              : ha.evidence;
          return { ...ha, status: Fe, verdict: Lt, evidence: Ir };
        }),
      );
    },
    Aa = () => {
      j("qa"),
        Y &&
          (ce("pending"),
          ne(
            "노드 목록 응답을 기다리는 중입니다. 이전 성공 결과와 관계없이 요청 생성을 잠급니다.",
          ));
    },
    Xa = () => {
      Q(!1),
        ce("loading"),
        ne("노드 목록을 다시 조회하는 중…"),
        setTimeout(() => {
          ce("online"), ne("Android·iOS 노드가 모두 온라인입니다.");
        }, 180);
    },
    Pu = () => {
      se("loading"),
        setTimeout(() => {
          se(de === "success" ? "ready" : "error");
        }, 180);
    },
    wd = (P) => {
      re(P),
        Xe(null),
        De(""),
        Le(""),
        Pe(""),
        He(null),
        lt(""),
        tt(""),
        Dt(""),
        ze(""),
        gt(""),
        me("5000"),
        at("400"),
        pt("down"),
        Et("5"),
        Ie(""),
        Je(""),
        kt(""),
        ot("");
    },
    Md = () => {
      E(!0), setTimeout(() => E(!1), 180);
    },
    Bu = () => {
      if ((Pe(""), Le(""), !yy(Ge))) {
        Pe("패키지 형식이 올바르지 않습니다. 예: com.nara.desk");
        return;
      }
      Ge.trim() === "com.nara.desk"
        ? Le("프레임 통계: 총 120프레임 · 지연 2건 · p95 14.2ms")
        : Le("프레임 통계 기록이 없습니다.");
    },
    vi = () => {
      if ((ot(""), kt(""), it === "launch_app")) {
        if (!yy(Ze)) {
          ot("실행할 패키지 이름을 올바른 형식으로 입력해 주세요.");
          return;
        }
        const Fe = Ce.trim() ? ` (${Ce.trim()})` : "";
        kt(`실행 완료: ${Ze.trim()}${Fe}`);
        return;
      }
      const P = At.trim() || Mt.trim();
      if (!P) {
        ot("리소스 ID 또는 텍스트 선택자를 입력해 주세요.");
        return;
      }
      if (P.includes("없는") || P.toLowerCase().includes("missing")) {
        ot(`요소를 찾지 못했습니다: ${P}`);
        return;
      }
      if (it === "input") {
        if (!st.trim()) {
          ot("입력할 텍스트를 적어 주세요.");
          return;
        }
        kt(`입력 완료: ${P} ← "${st.trim()}"`);
        return;
      }
      if (it === "wait") {
        const Fe = Number(le),
          Lt = Number(et);
        if (!Number.isInteger(Fe) || Fe <= 0 || !Number.isInteger(Lt) || Lt <= 0 || Lt > Fe) {
          ot("대기 제한과 확인 간격을 양의 정수로 입력하고, 확인 간격을 제한 이하로 맞춰 주세요.");
          return;
        }
        kt(`대기 통과: ${P} (${Fe}ms / ${Lt}ms)`);
        return;
      }
      if (it === "scroll") {
        const Fe = Number(St);
        if (!Number.isInteger(Fe) || Fe < 1 || Fe > 20) {
          ot("스와이프 횟수는 1~20 사이 정수로 입력해 주세요.");
          return;
        }
        kt(`스크롤 완료: ${It} ${Fe}회 (${P})`);
        return;
      }
      kt(`탭 완료: ${P}`);
    },
    ul = () => {
      Vs(!0),
        Os(""),
        setTimeout(() => {
          Vs(!1),
            Os(
              yn
                ? "건강 요약·힐클라이밍 기록·재현 목록을 다시 불러왔습니다."
                : "건강 요약·힐클라이밍 기록을 다시 불러왔습니다. (재현 기능 꺼짐)",
            );
        }, 180);
    },
    dn = () => {
      if ((tn(""), ln(""), !fs.trim() && !Ks.trim())) {
        tn("스킬 ID 또는 스킬 파일 경로 중 하나 이상을 입력해 주세요.");
        return;
      }
      if (Ks.trim() && !Ls.trim()) {
        tn("봉인된 기준 파일 경로를 입력해 주세요.");
        return;
      }
      const P = xs
        .split(`
`)
        .map((Fe) => Fe.trim())
        .filter(Boolean);
      if (P.length > 3) {
        tn(`후보 개수가 상한(3개)을 초과했습니다. 현재 ${P.length}개`);
        return;
      }
      Rs(!0),
        setTimeout(() => {
          if ((Rs(!1), fs.toLowerCase().includes("fail"))) {
            tn("개선 시험 실행에 실패했습니다.");
            return;
          }
          (oa.current += 1),
            zs((Fe) => [
              {
                id: `hc-${oa.current}`,
                skillId: fs.trim() || "custom-skill",
                skillPath: Ks.trim() || "skills/custom.md",
                maxRounds: Number(Qt),
                result: `통과 · 후보 ${P.length}개 검증`,
                at: "방금",
              },
              ...Fe,
            ]),
            Yt(""),
            ln("방금 개선 시험을 실행했습니다.");
        }, 200);
    },
    gr = () => {
      if ((Cn(""), Ln(""), !js.trim() && !Rt.trim() && !ps.trim())) {
        Cn("장애 제목이나 요약, 오류 로그 중 하나 이상을 입력해 주세요.");
        return;
      }
      sl(!0),
        setTimeout(() => {
          if ((sl(!1), js.toLowerCase().includes("fail"))) {
            Cn("재현 계획 생성에 실패했습니다.");
            return;
          }
          oa.current += 1;
          const P = `rp-${oa.current}`,
            Fe = tl.trim() || "HEAD~1",
            Lt = Fs.trim() || "main",
            Yn = {
              id: P,
              title: js.trim() || "새 온콜 재현 계획",
              summary: Rt.trim() || "로그 기반 재현 초안",
              log: ps.trim(),
              surface: cl,
              baseline: Fe,
              target: Lt,
              route: ke.trim(),
              status: "pending",
              assignedNode: null,
              runState: "idle",
            };
          ge((ha) => [Yn, ...ha]),
            Cs(P),
            an(""),
            Hs(""),
            Rn(""),
            rt(""),
            Ln(`계획 생성 완료 (${Fe} → ${Lt})`);
        }, 200);
    },
    qi = (P) => {
      if (!bs) return;
      const Fe = (Dn[bs.id] || "").trim();
      xl(""),
        Ol(!0),
        setTimeout(() => {
          if ((Ol(!1), Fe.toLowerCase().includes("fail"))) {
            xl("승인 기록 저장에 실패했습니다.");
            return;
          }
          ge((Lt) => Lt.map((Yn) => (Yn.id === bs.id ? { ...Yn, status: P } : Yn))),
            Sn((Lt) => ({ ...Lt, [bs.id]: "" }));
        }, 180);
    },
    Ad = (P) => {
      Sl(P);
      const Fe = qs.find((Lt) => Lt.id === P);
      Fe &&
        (jl(Fe.ownerRepo),
        pl(Fe.targetRepo),
        ri(Fe.writerId === "desk-local-writer" ? "" : Fe.writerId)),
        Ml([]),
        gl(""),
        $(""),
        yt("");
    },
    fr = () => {
      yt(""),
        $(""),
        $l(!0),
        setTimeout(() => {
          $l(!1),
            Xt((P) => P.map((Fe) => (Fe.id === dl.id ? { ...Fe, ownerRepo: Gn } : Fe))),
            Tt && Qn((P) => (P ? { ...P, key: "stale" } : null)),
            $("책임 저장소를 변경했습니다 (재승인 필요).");
        }, 180);
    },
    Ou = () => {
      yt(""), $(""), wl(!0);
      const P = Ss.trim();
      setTimeout(() => {
        wl(!1),
          Xt((Fe) => Fe.map((Lt) => (Lt.id === dl.id ? { ...Lt, linkedIssue: P } : Lt))),
          $(`기존 이슈 ${P}에 연결했습니다.`);
      }, 150);
    },
    Lu = () => {
      oa.current += 1;
      const P = `inc-${oa.current}`,
        Fe = dl.occurrences.filter((Lt) => !Vt.includes(Lt));
      Xt((Lt) => [
        ...Lt.map((Yn) => (Yn.id === dl.id ? { ...Yn, occurrences: Fe } : Yn)),
        { ...dl, id: P, title: `${dl.title} (분리)`, occurrences: Vt, status: "draft" },
      ]),
        Ml([]),
        $("선택한 신고를 분리했습니다 (재승인 필요).");
    },
    mc = () => {
      const P = qs.find((Fe) => Fe.id === Al);
      P &&
        (Xt((Fe) =>
          Fe.filter((Lt) => Lt.id !== P.id).map((Lt) =>
            Lt.id === dl.id ? { ...Lt, occurrences: [...Lt.occurrences, ...P.occurrences] } : Lt,
          ),
        ),
        gl(""),
        $("초안을 합쳤습니다 (재승인 필요)."));
    },
    Fr = () => {
      $(""), En(!0);
      const P = ai.trim() || "desk-local-writer";
      setTimeout(() => {
        En(!1);
        const Fe = !dl.publishEnabled;
        Xt((Lt) =>
          Lt.map((Yn) =>
            Yn.id === dl.id
              ? { ...Yn, publishEnabled: Fe, targetRepo: qn.trim(), writerId: P }
              : Yn,
          ),
        ),
          $(Fe ? `외부 전송을 켰습니다 (${P}).` : `외부 전송을 껐습니다 (${P}).`);
      }, 160);
    },
    Dd = () => {
      oa.current += 1;
      const P = `apr-${oa.current}`;
      Qn({ id: P, key: jc, used: !1 }), $(`발송 승인 완료 · 승인 ID: ${P}`);
    },
    bc = (P) => {
      yi(!0),
        $(""),
        setTimeout(() => {
          yi(!1);
          const Fe = P ? P.number : _e.trim() || "249",
            Lt = P ? P.repo : qn.trim(),
            Yn = `${Lt}#${Fe} 등록 완료`;
          fl(Yn),
            $(`공용 발송 결과: ${Yn}`),
            P || Qn((ha) => (ha ? { ...ha, used: !0 } : null)),
            Xt((ha) =>
              ha.map((Ir) =>
                Ir.id !== dl.id
                  ? Ir
                  : P
                    ? {
                        ...Ir,
                        ledger: Ir.ledger.map((zl) =>
                          zl.id === P.id
                            ? { ...zl, status: "completed", reason: "재시도 완료" }
                            : zl,
                        ),
                      }
                    : {
                        ...Ir,
                        ledger: [
                          {
                            id: `led-${Date.now()}`,
                            repo: Lt,
                            action: ml,
                            number: Fe,
                            status: "completed",
                            reason: "등록 완료",
                            approvedKey: jc,
                          },
                          ...Ir.ledger,
                        ],
                      },
              ),
            );
        }, 180);
    },
    Bo = (P) => {
      Na(""), ia(""), Pa(!0);
      const Fe = typeof P == "boolean" ? P : ls.assigned;
      setTimeout(() => {
        if ((Pa(!1), ls.reviewer.toLowerCase().includes("fail"))) {
          Na("추적 기록 저장에 실패했습니다.");
          return;
        }
        const Lt = !!(
          ls.provenanceVerified &&
          /^[0-9a-f]{64}$/i.test(ls.buildSha256.trim()) &&
          ls.observedBuildRef.trim() &&
          ls.observedBuildRef.trim() === ls.buildSha256.trim() &&
          ls.premiseObserved &&
          ls.normalConfirmed
        );
        vn((Yn) => ({ ...Yn, assigned: Fe, lifecycle: Lt ? "배포 확인됨" : "배포 확인 대기" })),
          ia("수정·배포 추적 기록을 저장했습니다.");
      }, 180);
    },
    Ur = () => {
      Ki(!0), Ct("");
      const P = Qi.trim() || "0.2.0";
      setTimeout(() => {
        Ki(!1);
        const Fe = Vi
          ? Di === "포함"
            ? "승인 필요 재오픈"
            : Di === "미포함"
              ? "수정 미포함 확인"
              : "추가 확인 필요"
          : `구 kit 안내 (${P})`;
        Ct(Fe), ia(Fe);
      }, 160);
    },
    $a = () => {
      Qs("draft"),
        G("reopen"),
        qa && xt(qa.number),
        $("초안 확인 탭의 발송 동작을 reopen으로 맞췄습니다. 승인·발송은 직접 진행해 주세요.");
    },
    yr = () => {
      if ((_c(""), yl && Br && Jc && !uc.trim().startsWith("https://"))) {
        _c("서비스 응답 주소는 https://로 시작해야 합니다.");
        return;
      }
      const P = { maxConcurrency: 2 };
      yl &&
        Br &&
        (P.postMergeWatch = {
          enabled: Jc,
          durationSeconds: Math.max(0, Number(Va) || 0) * 60,
          environments: qc
            .split(",")
            .map((Fe) => Fe.trim())
            .filter(Boolean),
          healthUrl: uc.trim(),
          migrationPaths: $c
            ? []
            : jr
                .split(",")
                .map((Fe) => Fe.trim())
                .filter(Boolean),
        }),
        pr(JSON.stringify(P, null, 2)),
        Ba(!1);
    },
    zd = X === "전체" ? Hh : Hh.filter((P) => P.layer === X);
  return e.jsxs("div", {
    style: Vl,
    children: [
      e.jsx("nav", {
        className: "bar",
        "aria-label": "영역 전환",
        style: Ts,
        children: dM.map(([P, Fe]) =>
          e.jsx(
            NaraControls.Button,
            {
              type: "button",
              className: c === P ? "on" : void 0,
              "aria-pressed": c === P,
              onClick: () => u(P),
              children: Fe,
            },
            P,
          ),
        ),
      }),
      c === "qa" &&
        e.jsxs("div", {
          style: Vl,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Is,
              children: [
                e.jsx("h3", { children: "QA 화면 및 플랫폼 검증" }),
                e.jsxs("div", {
                  className: "bar",
                  style: Ts,
                  children: [
                    ["GPUI", "Web", "iOS", "Android"].map((P) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          className: p === P && x === "qa" ? "on" : void 0,
                          "aria-pressed": p === P && x === "qa",
                          onClick: () => {
                            y(P), Aa();
                          },
                          children: P,
                        },
                        P,
                      ),
                    ),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: x === "overview" ? "on" : void 0,
                      "aria-pressed": x === "overview",
                      onClick: () => j("overview"),
                      children: "개요로 이동",
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "pair",
                  children: [
                    e.jsx("span", { children: "노드 상태" }),
                    e.jsx("strong", {
                      style: ee === "online" ? ga : ee === "error" ? wi : ui,
                      children: O,
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: Ts,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: si,
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          style: ni,
                          checked: Y,
                          onChange: (P) => Q(P.target.checked),
                        }),
                        e.jsx("span", { children: "다음 노드 조회 보류" }),
                      ],
                    }),
                    ee === "pending" &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => {
                          ce("error"), ne("노드 목록 조회가 중단되었습니다.");
                        },
                        children: "조회 실패 유도",
                      }),
                    (ee === "error" || ee === "pending") &&
                      e.jsx(NaraControls.Button, { type: "button", onClick: Xa, children: "다시 확인" }),
                    x === "overview" &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: Aa,
                        children: "QA 탭",
                      }),
                  ],
                }),
              ],
            }),
            x === "overview"
              ? e.jsxs("div", {
                  className: "unit",
                  style: Is,
                  children: [
                    e.jsx("h3", { children: "프로젝트 개요" }),
                    e.jsx("p", {
                      children:
                        "QA 탭을 떠난 상태입니다. 위에서 보류 옵션을 켠 뒤 QA 탭으로 돌아가면 이전 온라인 결과가 있어도 요청 생성이 잠깁니다.",
                    }),
                  ],
                })
              : e.jsxs(e.Fragment, {
                  children: [
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsxs("div", {
                          className: "bar",
                          style: { ...Ts, justifyContent: "space-between" },
                          children: [
                            e.jsxs("h3", { children: ["요청 목록 (", g.length, "건)"] }),
                            e.jsxs("div", {
                              className: "bar",
                              style: Ts,
                              children: [
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  disabled: ee !== "online",
                                  onClick: () => D(!0),
                                  children: "새 QA 요청",
                                }),
                                p === "GPUI" &&
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => N((P) => !P),
                                    children: w ? "브라우저 닫기" : "브라우저 열기",
                                  }),
                              ],
                            }),
                          ],
                        }),
                        T &&
                          e.jsxs("div", {
                            className: "unit",
                            style: Is,
                            children: [
                              e.jsx("h3", { children: "새 모바일 QA 요청 만들기" }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "요청 제목" }),
                                  e.jsx(NaraControls.Input, {
                                    value: Z,
                                    onChange: (P) => H(P.target.value),
                                    placeholder: "예: 결제 완료 화면 점검",
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "테스트 스위트" }),
                                  e.jsxs(NaraControls.Select, {
                                    value: U,
                                    onChange: (P) => W(P.target.value),
                                    children: [
                                      e.jsx(NaraControls.Option, { value: "smoke", children: "smoke" }),
                                      e.jsx(NaraControls.Option, {
                                        value: "regression",
                                        children: "regression",
                                      }),
                                    ],
                                  }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "bar",
                                style: Ts,
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    disabled: ee !== "online",
                                    onClick: br,
                                    children: "요청 생성",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    onClick: () => D(!1),
                                    children: "닫기",
                                  }),
                                ],
                              }),
                            ],
                          }),
                        g.map((P) =>
                          e.jsxs(
                            NaraControls.Button,
                            {
                              type: "button",
                              className: (ms == null ? void 0 : ms.id) === P.id ? "on" : void 0,
                              "aria-pressed": (ms == null ? void 0 : ms.id) === P.id,
                              onClick: () => ua(P.id),
                              style: {
                                width: "100%",
                                justifyContent: "space-between",
                                flexWrap: "wrap",
                              },
                              children: [
                                e.jsxs("span", { children: [P.title, " · ", P.surface] }),
                                e.jsx("small", {
                                  children:
                                    P.status === "draft"
                                      ? "초안"
                                      : P.status === "approved"
                                        ? `승인됨 · ${P.verdict}`
                                        : "폐기됨",
                                }),
                              ],
                            },
                            P.id,
                          ),
                        ),
                      ],
                    }),
                    ms &&
                      e.jsxs("div", {
                        className: "unit",
                        style: Is,
                        children: [
                          e.jsx("h3", { children: ms.title }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "플랫폼" }),
                              e.jsx("span", { children: ms.surface }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "상태 / 판정" }),
                              e.jsx("strong", {
                                style:
                                  ms.verdict === "통과" ? ga : ms.status === "discarded" ? wi : ui,
                                children:
                                  ms.status === "draft"
                                    ? "초안 · 대기"
                                    : `${ms.status === "approved" ? "승인됨" : "폐기됨"} · ${ms.verdict}`,
                              }),
                            ],
                          }),
                          e.jsx("p", { style: ui, children: "QA 판정은 run.done이 아닙니다." }),
                          e.jsxs("div", {
                            className: "bar",
                            style: Ts,
                            children: [
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                disabled: ms.status !== "draft",
                                onClick: () => Ma(ms.id, "approved", "통과"),
                                children: "승인",
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                disabled: ms.status !== "draft",
                                onClick: () => Ma(ms.id, "discarded", "폐기"),
                                children: "폐기",
                              }),
                              ms.evidence &&
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  onClick: () => oe(!0),
                                  children: "증거 보기",
                                }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "6고리 결속" }),
                              e.jsx("small", {
                                children: "요청 → 커밋 → 노드 → 시도 → 산출물 → 판정",
                              }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "서버 요청 일치" }),
                              e.jsxs("small", {
                                children: ["/api/qa/requests · ", ms.id, " (", ms.status, ")"],
                              }),
                            ],
                          }),
                          e.jsx("div", {
                            className: "bar",
                            style: Ts,
                            children: ms.attempts.map((P) =>
                              e.jsx(
                                NaraControls.Button,
                                {
                                  type: "button",
                                  className: A === P.id ? "on" : void 0,
                                  "aria-pressed": A === P.id,
                                  onClick: () => {
                                    z(P.id), oe(!1);
                                  },
                                  children: P.label,
                                },
                                P.id,
                              ),
                            ),
                          }),
                          e.jsx("small", {
                            children:
                              ((Qr = ms.attempts.find((P) => P.id === A)) == null
                                ? void 0
                                : Qr.summary) ||
                              ((ao = ms.attempts[0]) == null ? void 0 : ao.summary),
                          }),
                        ],
                      }),
                    w &&
                      p === "GPUI" &&
                      e.jsxs("div", {
                        className: "unit",
                        style: Is,
                        children: [
                          e.jsx("h3", { children: "내장 QA 브라우저 패널" }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "브라우저 캔버스" }),
                              e.jsx("span", { children: "로컬 미리보기 연결됨 (1280×720)" }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "기기 목록" }),
                              e.jsx("span", {
                                children: "Pixel 9 · Android 15 / iPhone 16 · iOS 18",
                              }),
                            ],
                          }),
                        ],
                      }),
                    q &&
                      (ms == null ? void 0 : ms.evidence) &&
                      e.jsxs("div", {
                        className: "unit",
                        style: Is,
                        children: [
                          e.jsxs("h3", { children: ["증거 뷰어 · ", ms.evidence.name] }),
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "보안 안내" }),
                              e.jsx("strong", { style: ui, children: "세션 인증 필요" }),
                            ],
                          }),
                          e.jsx("p", { children: ms.evidence.body }),
                          e.jsxs("div", {
                            className: "bar",
                            style: Ts,
                            children: [
                              e.jsxs("a", {
                                href: `data:text/plain;charset=utf-8,${encodeURIComponent(ms.evidence.body)}`,
                                download: ms.evidence.name,
                                children: ["내려받기 (", ms.evidence.size, ")"],
                              }),
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                onClick: () => oe(!1),
                                children: "뷰어 닫기",
                              }),
                            ],
                          }),
                        ],
                      }),
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "수동 관찰·심사 자료" }),
                        e.jsx("p", {
                          style: ui,
                          children: "관찰·참고 자료 전용 · 최종 완료 검증 및 스토어 승인 아님",
                        }),
                        J === "loading" && e.jsx("p", { children: "수동 자료를 불러오는 중…" }),
                        J === "error" &&
                          e.jsxs("div", {
                            style: Vl,
                            children: [
                              e.jsx("p", {
                                style: wi,
                                children: "수동 자료를 불러오지 못했습니다.",
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "재시도 결과 시뮬레이션" }),
                                  e.jsxs(NaraControls.Select, {
                                    value: de,
                                    onChange: (P) => B(P.target.value),
                                    children: [
                                      e.jsx(NaraControls.Option, { value: "success", children: "성공" }),
                                      e.jsx(NaraControls.Option, { value: "error", children: "재실패" }),
                                    ],
                                  }),
                                ],
                              }),
                              e.jsx("div", {
                                className: "bar",
                                style: Ts,
                                children: e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  onClick: Pu,
                                  children: "다시 시도",
                                }),
                              }),
                            ],
                          }),
                        J === "ready" &&
                          e.jsxs("div", {
                            style: Vl,
                            children: [
                              e.jsxs("div", {
                                className: "bar",
                                style: Ts,
                                children: [
                                  e.jsxs(NaraControls.Button, {
                                    type: "button",
                                    className: X === "전체" ? "on" : void 0,
                                    "aria-pressed": X === "전체",
                                    onClick: () => F("전체"),
                                    children: ["전체 (", Hh.length, ")"],
                                  }),
                                  ["UI 관찰", "수동 확인", "스토어 심사"].map((P) =>
                                    e.jsxs(
                                      NaraControls.Button,
                                      {
                                        type: "button",
                                        className: X === P ? "on" : void 0,
                                        "aria-pressed": X === P,
                                        onClick: () => F(P),
                                        children: [
                                          P,
                                          " (",
                                          Hh.filter((Fe) => Fe.layer === P).length,
                                          ")",
                                        ],
                                      },
                                      P,
                                    ),
                                  ),
                                ],
                              }),
                              zd.map((P) =>
                                e.jsxs(
                                  "div",
                                  {
                                    className: "unit",
                                    style: Is,
                                    children: [
                                      e.jsxs("div", {
                                        className: "pair",
                                        children: [
                                          e.jsx("strong", { children: P.title }),
                                          e.jsx("small", { children: P.status }),
                                        ],
                                      }),
                                      P.build &&
                                        e.jsxs("div", {
                                          className: "pair",
                                          children: [
                                            e.jsx("span", { children: "제출 빌드" }),
                                            e.jsx("span", { children: P.build }),
                                          ],
                                        }),
                                      P.target &&
                                        e.jsxs("div", {
                                          className: "pair",
                                          children: [
                                            e.jsx("span", { children: "확인 대상" }),
                                            e.jsx("span", { children: P.target }),
                                          ],
                                        }),
                                      P.note && e.jsx("small", { children: P.note }),
                                    ],
                                  },
                                  P.id,
                                ),
                              ),
                            ],
                          }),
                      ],
                    }),
                  ],
                }),
          ],
        }),
      c === "mobile" &&
        e.jsxs("div", {
          style: Vl,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Is,
              children: [
                e.jsx("h3", { children: "모바일 기기 검사" }),
                e.jsxs(NaraControls.Label, {
                  children: [
                    e.jsx("span", { children: "테스트 기기" }),
                    e.jsx(NaraControls.Select, {
                      value: L,
                      onChange: (P) => wd(P.target.value),
                      children: xp.map((P) =>
                        e.jsxs(
                          NaraControls.Option,
                          {
                            value: P.id,
                            children: [
                              P.name,
                              " (",
                              P.state === "running" ? "실행 중" : "중지됨",
                              ")",
                            ],
                          },
                          P.id,
                        ),
                      ),
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: Ts,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      disabled: ie,
                      onClick: Md,
                      children: ie ? "조회 중…" : "기기 새로고침",
                    }),
                    e.jsxs(NaraControls.Label, {
                      style: si,
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          style: ni,
                          checked: pe,
                          onChange: (P) => Be(P.target.checked),
                        }),
                        e.jsx("span", { children: "읽기 전용 세션" }),
                      ],
                    }),
                  ],
                }),
                Hr.platform === "ios" &&
                  e.jsx("p", {
                    style: ui,
                    children: "iOS 기기 검사는 미지원 상태입니다. 동작 버튼이 잠깁니다.",
                  }),
                Hr.platform === "android" &&
                  Hr.state === "stopped" &&
                  e.jsx("p", {
                    style: ui,
                    children: "중지된 Android 기기입니다. 동작 버튼이 잠깁니다.",
                  }),
                !da &&
                  pe &&
                  e.jsx("p", {
                    style: ui,
                    children: "읽기 전용 세션입니다. 변경 동작과 기준 비교가 잠깁니다.",
                  }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Is,
              children: [
                e.jsx("h3", { children: "계층 및 프레임 통계" }),
                e.jsx("div", {
                  className: "bar",
                  style: Ts,
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    disabled: da,
                    onClick: () =>
                      Xe([
                        "Button · 확인",
                        "TextField · 검색어",
                        "Text · 최근 항목",
                        "Card · 결제 요약",
                      ]),
                    children: "계층 조회",
                  }),
                }),
                Ke &&
                  e.jsxs("div", {
                    style: Vl,
                    children: [
                      e.jsxs("div", {
                        className: "pair",
                        children: [
                          e.jsx("span", { children: "노드 수" }),
                          e.jsxs("strong", { children: [Ke.length, "개"] }),
                        ],
                      }),
                      e.jsx("small", { children: Ke.join(" / ") }),
                    ],
                  }),
                e.jsxs(NaraControls.Label, {
                  children: [
                    e.jsx("span", { children: "프레임 통계 패키지" }),
                    e.jsx(NaraControls.Input, {
                      value: Ge,
                      onChange: (P) => De(P.target.value),
                      placeholder: "com.nara.desk",
                    }),
                  ],
                }),
                e.jsx("div", {
                  className: "bar",
                  style: Ts,
                  children: e.jsx(NaraControls.Button, {
                    type: "button",
                    disabled: da,
                    onClick: Bu,
                    children: "프레임 통계 조회",
                  }),
                }),
                bt && e.jsx("p", { style: wi, children: bt }),
                Re && e.jsx("p", { children: Re }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Is,
              children: [
                e.jsx("h3", { children: "기준 캡처 및 비교" }),
                e.jsxs("div", {
                  className: "bar",
                  style: Ts,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      disabled: Po,
                      onClick: () => {
                        tt(""), He("1080×2400 · 노드 14개");
                      },
                      children: "기준 저장",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      disabled: Po,
                      onClick: () => {
                        if (!jt) {
                          lt(""), tt("저장된 기준이 없습니다. 먼저 기준을 저장해 주세요.");
                          return;
                        }
                        tt(""), lt("차이 비율 1.8% · 요소 증감 +1 / -0");
                      },
                      children: "기준 비교",
                    }),
                  ],
                }),
                jt &&
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "저장된 기준" }),
                      e.jsx("span", { children: jt }),
                    ],
                  }),
                Me && e.jsx("p", { style: wi, children: Me }),
                Ee && e.jsx("p", { style: ga, children: Ee }),
              ],
            }),
            e.jsxs("div", {
              className: "unit",
              style: Is,
              children: [
                e.jsx("h3", { children: "모바일 동작 실행" }),
                e.jsxs(NaraControls.Label, {
                  children: [
                    e.jsx("span", { children: "동작 종류" }),
                    e.jsxs(NaraControls.Select, {
                      value: it,
                      onChange: (P) => {
                        ft(P.target.value), ot(""), kt("");
                      },
                      children: [
                        e.jsx(NaraControls.Option, { value: "tap", children: "tap" }),
                        e.jsx(NaraControls.Option, { value: "input", children: "input" }),
                        e.jsx(NaraControls.Option, { value: "wait", children: "wait" }),
                        e.jsx(NaraControls.Option, { value: "scroll", children: "scroll" }),
                        e.jsx(NaraControls.Option, { value: "launch_app", children: "launch_app" }),
                      ],
                    }),
                  ],
                }),
                it !== "launch_app" &&
                  e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "리소스 ID" }),
                          e.jsx(NaraControls.Input, {
                            value: At,
                            onChange: (P) => Dt(P.target.value),
                            placeholder: "com.nara.desk:id/confirm",
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "텍스트 선택자" }),
                          e.jsx(NaraControls.Input, {
                            value: Mt,
                            onChange: (P) => ze(P.target.value),
                            placeholder: "확인",
                          }),
                        ],
                      }),
                    ],
                  }),
                it === "input" &&
                  e.jsxs(NaraControls.Label, {
                    children: [
                      e.jsx("span", { children: "입력 텍스트" }),
                      e.jsx(NaraControls.Input, {
                        value: st,
                        onChange: (P) => gt(P.target.value),
                        placeholder: "검색어를 입력하세요",
                      }),
                    ],
                  }),
                it === "wait" &&
                  e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "대기 제한(ms)" }),
                          e.jsx(NaraControls.Input, { value: le, onChange: (P) => me(P.target.value) }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "확인 간격(ms)" }),
                          e.jsx(NaraControls.Input, { value: et, onChange: (P) => at(P.target.value) }),
                        ],
                      }),
                    ],
                  }),
                it === "scroll" &&
                  e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "스크롤 방향" }),
                          e.jsxs(NaraControls.Select, {
                            value: It,
                            onChange: (P) => pt(P.target.value),
                            children: [
                              e.jsx(NaraControls.Option, { value: "down", children: "down" }),
                              e.jsx(NaraControls.Option, { value: "up", children: "up" }),
                              e.jsx(NaraControls.Option, { value: "left", children: "left" }),
                              e.jsx(NaraControls.Option, { value: "right", children: "right" }),
                            ],
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "스와이프 횟수" }),
                          e.jsx(NaraControls.Input, { value: St, onChange: (P) => Et(P.target.value) }),
                        ],
                      }),
                    ],
                  }),
                it === "launch_app" &&
                  e.jsxs(e.Fragment, {
                    children: [
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "실행 패키지" }),
                          e.jsx(NaraControls.Input, {
                            value: Ze,
                            onChange: (P) => Ie(P.target.value),
                            placeholder: "com.nara.desk",
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "액티비티 (선택)" }),
                          e.jsx(NaraControls.Input, {
                            value: Ce,
                            onChange: (P) => Je(P.target.value),
                            placeholder: ".MainActivity",
                          }),
                        ],
                      }),
                    ],
                  }),
                e.jsxs("div", {
                  className: "bar",
                  style: Ts,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      disabled: Po,
                      onClick: vi,
                      children: "실행",
                    }),
                    it !== "launch_app" &&
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        onClick: () => {
                          Dt(""), ze("");
                        },
                        children: "선택자 지우기",
                      }),
                  ],
                }),
                ye && e.jsx("p", { style: wi, children: ye }),
                be && e.jsx("p", { style: ga, children: be }),
              ],
            }),
          ],
        }),
      c === "studio" &&
        e.jsxs("div", {
          style: Vl,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Is,
              children: [
                e.jsxs("div", {
                  className: "bar",
                  style: { ...Ts, justifyContent: "space-between" },
                  children: [
                    e.jsx("h3", { children: "건강 스튜디오" }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      disabled: Ds,
                      onClick: ul,
                      children: Ds ? "불러오는 중…" : "새로고침",
                    }),
                  ],
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: Ts,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: ct === "health" ? "on" : void 0,
                      "aria-pressed": ct === "health",
                      onClick: () => Jt("health"),
                      children: "봇·스킬 건강",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: ct === "repro" ? "on" : void 0,
                      "aria-pressed": ct === "repro",
                      onClick: () => Jt("repro"),
                      children: lo > 0 ? `온콜 재현 (${lo})` : "온콜 재현",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: ct === "hill" ? "on" : void 0,
                      "aria-pressed": ct === "hill",
                      onClick: () => Jt("hill"),
                      children: "힐클라이밍",
                    }),
                  ],
                }),
                ts && e.jsx("small", { children: ts }),
              ],
            }),
            ct === "health" &&
              e.jsxs("div", {
                className: "unit",
                style: Is,
                children: [
                  e.jsx("h3", { children: "봇·스킬 건강 요약" }),
                  e.jsx("div", {
                    className: "bar",
                    style: Ts,
                    children: ["7일", "14일", "30일"].map((P) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          className: cs === P ? "on" : void 0,
                          "aria-pressed": cs === P,
                          onClick: () => Bs(P),
                          children: P,
                        },
                        P,
                      ),
                    ),
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "활성 봇" }),
                      e.jsx("strong", { children: Gh[cs].bots }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "통과율" }),
                      e.jsx("strong", { children: Gh[cs].passRate }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "실패 건수" }),
                      e.jsx("span", { children: Gh[cs].failures }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "pair",
                    children: [
                      e.jsx("span", { children: "평균 지연" }),
                      e.jsx("span", { children: Gh[cs].avgLatency }),
                    ],
                  }),
                ],
              }),
            ct === "hill" &&
              e.jsxs("div", {
                style: Vl,
                children: [
                  e.jsxs("div", {
                    className: "unit",
                    style: Is,
                    children: [
                      e.jsxs("div", {
                        className: "bar",
                        style: { ...Ts, justifyContent: "space-between" },
                        children: [
                          e.jsx("h3", { children: "힐클라이밍 실행" }),
                          e.jsxs(NaraControls.Label, {
                            style: si,
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                style: ni,
                                checked: Ft,
                                onChange: (P) => _t(P.target.checked),
                              }),
                              e.jsx("span", { children: "기록 오류 상태" }),
                            ],
                          }),
                        ],
                      }),
                      Ft
                        ? e.jsx("p", {
                            style: wi,
                            children: "힐클라이밍 기록을 불러오지 못해 입력 양식을 숨겼습니다.",
                          })
                        : e.jsxs("div", {
                            style: Vl,
                            children: [
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "스킬 ID" }),
                                  e.jsx(NaraControls.Input, {
                                    value: fs,
                                    onChange: (P) => wn(P.target.value),
                                    placeholder: "예: search-ranker",
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "스킬 파일 경로" }),
                                  e.jsx(NaraControls.Input, {
                                    value: Ks,
                                    onChange: (P) => ys(P.target.value),
                                    placeholder: "skills/search-ranker.md",
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "기준 벤치마크 경로" }),
                                  e.jsx(NaraControls.Input, {
                                    value: Ls,
                                    onChange: (P) => jn(P.target.value),
                                    placeholder: "bench/search-base.json",
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "최대 라운드" }),
                                  e.jsxs(NaraControls.Select, {
                                    value: Qt,
                                    onChange: (P) => Ue(P.target.value),
                                    children: [
                                      e.jsx(NaraControls.Option, { value: "1", children: "1라운드" }),
                                      e.jsx(NaraControls.Option, { value: "2", children: "2라운드" }),
                                      e.jsx(NaraControls.Option, { value: "3", children: "3라운드" }),
                                    ],
                                  }),
                                ],
                              }),
                              e.jsx("div", {
                                className: "bar",
                                style: Ts,
                                children: e.jsx(NaraControls.Button, {
                                  type: "button",
                                  onClick: () => Gt((P) => !P),
                                  children: ht ? "고급 입력 접기" : "고급 입력 펼치기",
                                }),
                              }),
                              ht &&
                                e.jsxs("div", {
                                  style: Vl,
                                  children: [
                                    e.jsxs(NaraControls.Label, {
                                      children: [
                                        e.jsx("span", { children: "봉인 파일 경로" }),
                                        e.jsx(NaraControls.Input, {
                                          value: Ot,
                                          onChange: (P) => vs(P.target.value),
                                          placeholder: "bench/seal.json",
                                        }),
                                      ],
                                    }),
                                    e.jsxs(NaraControls.Label, {
                                      children: [
                                        e.jsx("span", { children: "실행 추적 경로" }),
                                        e.jsx(NaraControls.Input, {
                                          value: Mn,
                                          onChange: (P) => _s(P.target.value),
                                          placeholder: "bench/traces.jsonl",
                                        }),
                                      ],
                                    }),
                                    e.jsxs(NaraControls.Label, {
                                      children: [
                                        e.jsx("span", {
                                          children: "후보 목록 (한 줄에 한 경로, 최대 3개)",
                                        }),
                                        e.jsx(NaraControls.Multiline, {
                                          rows: 4,
                                          value: xs,
                                          onChange: (P) => Yt(P.target.value),
                                          placeholder: `cand/a.md
cand/b.md`,
                                        }),
                                      ],
                                    }),
                                  ],
                                }),
                              e.jsx("div", {
                                className: "bar",
                                style: Ts,
                                children: e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  disabled: en,
                                  onClick: dn,
                                  children: en ? "개선 시험 실행 중…" : "개선 시험 실행",
                                }),
                              }),
                              nn && e.jsx("p", { style: wi, children: nn }),
                              Ws && e.jsx("p", { style: ga, children: Ws }),
                            ],
                          }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "unit",
                    style: Is,
                    children: [
                      e.jsx("h3", { children: "힐클라이밍 기록" }),
                      es.map((P) =>
                        e.jsxs(
                          "div",
                          {
                            className: "pair",
                            children: [
                              e.jsxs("span", {
                                children: [P.skillId, " (", P.maxRounds, "라운드)"],
                              }),
                              e.jsxs("small", { children: [P.result, " · ", P.at] }),
                            ],
                          },
                          P.id,
                        ),
                      ),
                    ],
                  }),
                ],
              }),
            ct === "repro" &&
              e.jsxs("div", {
                style: Vl,
                children: [
                  e.jsx("div", {
                    className: "unit",
                    style: Is,
                    children: e.jsxs(NaraControls.Label, {
                      style: si,
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          style: ni,
                          checked: yn,
                          onChange: (P) => Ys(P.target.checked),
                        }),
                        e.jsx("span", { children: "온콜 자동 재현 기능 켜기" }),
                      ],
                    }),
                  }),
                  yn
                    ? e.jsxs(e.Fragment, {
                        children: [
                          e.jsxs("div", {
                            className: "unit",
                            style: Is,
                            children: [
                              e.jsx("h3", { children: "온콜 재현 계획 생성" }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "장애 제목" }),
                                  e.jsx(NaraControls.Input, {
                                    value: js,
                                    onChange: (P) => an(P.target.value),
                                    placeholder: "예: 목록 스크롤 지연",
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "요약" }),
                                  e.jsx(NaraControls.Input, {
                                    value: Rt,
                                    onChange: (P) => Hs(P.target.value),
                                    placeholder: "재현 조건을 짧게 적어 주세요",
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "오류 로그" }),
                                  e.jsx(NaraControls.Multiline, {
                                    rows: 2,
                                    value: ps,
                                    onChange: (P) => Rn(P.target.value),
                                    placeholder: "에러 메시지",
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "대상 표면" }),
                                  e.jsxs(NaraControls.Select, {
                                    value: cl,
                                    onChange: (P) => An(P.target.value),
                                    children: [
                                      e.jsx(NaraControls.Option, { value: "웹", children: "웹" }),
                                      e.jsx(NaraControls.Option, { value: "데스크톱", children: "데스크톱" }),
                                      e.jsx(NaraControls.Option, { value: "서버 API", children: "서버 API" }),
                                      e.jsx(NaraControls.Option, { value: "iOS", children: "iOS" }),
                                      e.jsx(NaraControls.Option, { value: "Android", children: "Android" }),
                                    ],
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "기준 커밋" }),
                                  e.jsx(NaraControls.Input, {
                                    value: tl,
                                    onChange: (P) => gi(P.target.value),
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "비교 대상" }),
                                  e.jsx(NaraControls.Input, {
                                    value: Fs,
                                    onChange: (P) => Xl(P.target.value),
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "영향 경로 (선택)" }),
                                  e.jsx(NaraControls.Input, {
                                    value: ke,
                                    onChange: (P) => rt(P.target.value),
                                    placeholder: "app/src/...",
                                  }),
                                ],
                              }),
                              e.jsx("div", {
                                className: "bar",
                                style: Ts,
                                children: e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  disabled: Pt,
                                  onClick: gr,
                                  children: Pt ? "계획 생성 중…" : "재현 계획 생성",
                                }),
                              }),
                              Bl && e.jsx("p", { style: wi, children: Bl }),
                              Us && e.jsx("p", { style: ga, children: Us }),
                            ],
                          }),
                          e.jsxs("div", {
                            className: "unit",
                            style: Is,
                            children: [
                              e.jsx("h3", { children: "재현 계획 목록" }),
                              je.map((P) =>
                                e.jsxs(
                                  NaraControls.Button,
                                  {
                                    type: "button",
                                    className:
                                      (bs == null ? void 0 : bs.id) === P.id ? "on" : void 0,
                                    "aria-pressed": (bs == null ? void 0 : bs.id) === P.id,
                                    onClick: () => {
                                      Cs(P.id), Un(!1), xl("");
                                    },
                                    style: {
                                      width: "100%",
                                      justifyContent: "space-between",
                                      flexWrap: "wrap",
                                    },
                                    children: [
                                      e.jsxs("span", { children: [P.title, " · ", P.surface] }),
                                      e.jsx("small", {
                                        children:
                                          P.status === "pending"
                                            ? "승인 대기"
                                            : P.status === "approved"
                                              ? "승인됨"
                                              : P.status === "rejected"
                                                ? "거절됨"
                                                : "정리됨",
                                      }),
                                    ],
                                  },
                                  P.id,
                                ),
                              ),
                            ],
                          }),
                          bs &&
                            bs.status === "pending" &&
                            e.jsxs("div", {
                              className: "unit",
                              style: Is,
                              children: [
                                e.jsxs("h3", { children: ["사람 승인 기록 · ", bs.title] }),
                                e.jsx("p", { children: "승인해도 재현은 자동 실행되지 않습니다." }),
                                e.jsxs(NaraControls.Label, {
                                  children: [
                                    e.jsx("span", { children: "승인·거절 사유" }),
                                    e.jsx(NaraControls.Input, {
                                      value: Dn[bs.id] || "",
                                      onChange: (P) =>
                                        Sn((Fe) => ({ ...Fe, [bs.id]: P.target.value })),
                                      placeholder: "판단 사유를 입력해 주세요",
                                    }),
                                  ],
                                }),
                                e.jsxs("div", {
                                  className: "bar",
                                  style: Ts,
                                  children: [
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      className: "primary",
                                      disabled: Jn,
                                      onClick: () => qi("approved"),
                                      children: "승인 기록",
                                    }),
                                    e.jsx(NaraControls.Button, {
                                      type: "button",
                                      disabled: Jn,
                                      onClick: () => qi("rejected"),
                                      children: "거절",
                                    }),
                                  ],
                                }),
                                rn && e.jsx("p", { style: wi, children: rn }),
                              ],
                            }),
                          bs &&
                            (bs.status === "approved" || bs.status === "cleaned") &&
                            e.jsxs("div", {
                              className: "unit",
                              style: Is,
                              children: [
                                e.jsxs("h3", { children: ["기기 실행과 정리 · ", bs.title] }),
                                bs.surface !== "Android" && bs.surface !== "iOS"
                                  ? e.jsxs("p", {
                                      children: [
                                        "이 대상 표면(",
                                        bs.surface,
                                        ")은 기기 실행을 지원하지 않습니다.",
                                      ],
                                    })
                                  : e.jsxs("div", {
                                      style: Vl,
                                      children: [
                                        e.jsxs("div", {
                                          className: "pair",
                                          children: [
                                            e.jsx("span", { children: "실행 상태" }),
                                            e.jsx("strong", {
                                              children:
                                                bs.status === "cleaned"
                                                  ? "정리됨"
                                                  : bs.runState === "waiting"
                                                    ? "노드를 기다리는 중"
                                                    : "실행 대기",
                                            }),
                                          ],
                                        }),
                                        bs.assignedNode &&
                                          e.jsxs("div", {
                                            className: "pair",
                                            children: [
                                              e.jsx("span", { children: "배정 노드" }),
                                              e.jsx("span", {
                                                children:
                                                  ((vr = gy.find(
                                                    (P) => P.id === bs.assignedNode,
                                                  )) == null
                                                    ? void 0
                                                    : vr.label) || bs.assignedNode,
                                              }),
                                            ],
                                          }),
                                        e.jsxs(NaraControls.Label, {
                                          style: si,
                                          children: [
                                            e.jsx(NaraControls.Input, {
                                              type: "checkbox",
                                              style: ni,
                                              checked: Zs,
                                              onChange: (P) => us(P.target.checked),
                                            }),
                                            e.jsx("span", { children: "가용 노드 없음 상태" }),
                                          ],
                                        }),
                                        e.jsxs(NaraControls.Label, {
                                          children: [
                                            e.jsx("span", { children: "QA 노드 선택" }),
                                            e.jsx(NaraControls.Select, {
                                              value: Js,
                                              onChange: (P) => Zn(P.target.value),
                                              children: Gr.map((P) =>
                                                e.jsx(
                                                  NaraControls.Option,
                                                  { value: P.id, children: P.label },
                                                  P.id,
                                                ),
                                              ),
                                            }),
                                          ],
                                        }),
                                        e.jsxs("div", {
                                          className: "bar",
                                          style: Ts,
                                          children: [
                                            e.jsx(NaraControls.Button, {
                                              type: "button",
                                              className: "primary",
                                              disabled: bs.status === "cleaned" || Gr.length === 0,
                                              onClick: () =>
                                                ge((P) =>
                                                  P.map((Fe) => {
                                                    var Lt;
                                                    return Fe.id === bs.id
                                                      ? {
                                                          ...Fe,
                                                          runState: "waiting",
                                                          assignedNode:
                                                            Js ||
                                                            ((Lt = Gr[0]) == null ? void 0 : Lt.id),
                                                        }
                                                      : Fe;
                                                  }),
                                                ),
                                              children: "실행",
                                            }),
                                            bs.runState === "waiting" &&
                                              bs.status !== "cleaned" &&
                                              e.jsx(NaraControls.Button, {
                                                type: "button",
                                                disabled: Gr.length === 0,
                                                onClick: () =>
                                                  ge((P) =>
                                                    P.map((Fe) => {
                                                      var Lt;
                                                      return Fe.id === bs.id
                                                        ? {
                                                            ...Fe,
                                                            assignedNode:
                                                              Js ||
                                                              ((Lt = Gr[0]) == null
                                                                ? void 0
                                                                : Lt.id),
                                                          }
                                                        : Fe;
                                                    }),
                                                  ),
                                                children: "이 노드로 바꾸기",
                                              }),
                                            bs.status !== "cleaned" &&
                                              e.jsx(NaraControls.Button, {
                                                type: "button",
                                                onClick: () => Un(!0),
                                                children: "정리",
                                              }),
                                          ],
                                        }),
                                        cn &&
                                          e.jsxs("div", {
                                            className: "unit",
                                            style: Is,
                                            children: [
                                              e.jsx("p", {
                                                children:
                                                  "정리한 계획은 다시 실행하지 못합니다. 계속할까요?",
                                              }),
                                              e.jsxs("div", {
                                                className: "bar",
                                                style: Ts,
                                                children: [
                                                  e.jsx(NaraControls.Button, {
                                                    type: "button",
                                                    className: "primary",
                                                    onClick: () => {
                                                      ge((P) =>
                                                        P.map((Fe) =>
                                                          Fe.id === bs.id
                                                            ? {
                                                                ...Fe,
                                                                status: "cleaned",
                                                                runState: "idle",
                                                              }
                                                            : Fe,
                                                        ),
                                                      ),
                                                        Un(!1);
                                                    },
                                                    children: "정리 확인",
                                                  }),
                                                  e.jsx(NaraControls.Button, {
                                                    type: "button",
                                                    onClick: () => Un(!1),
                                                    children: "취소",
                                                  }),
                                                ],
                                              }),
                                            ],
                                          }),
                                      ],
                                    }),
                              ],
                            }),
                        ],
                      })
                    : e.jsx("div", {
                        className: "unit",
                        style: Is,
                        children: e.jsx("p", { children: "온콜 자동 재현을 사용할 수 없습니다." }),
                      }),
                ],
              }),
          ],
        }),
      c === "incident" &&
        e.jsxs("div", {
          style: Vl,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Is,
              children: [
                e.jsx("h3", { children: "장애 접수 초안" }),
                e.jsx("div", {
                  className: "bar",
                  style: Ts,
                  children: qs.map((P) =>
                    e.jsxs(
                      NaraControls.Button,
                      {
                        type: "button",
                        className: dl.id === P.id ? "on" : void 0,
                        "aria-pressed": dl.id === P.id,
                        onClick: () => Ad(P.id),
                        children: [P.title, " (", P.status, ")"],
                      },
                      P.id,
                    ),
                  ),
                }),
                e.jsxs("div", {
                  className: "bar",
                  style: Ts,
                  children: [
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: Hn === "draft" ? "on" : void 0,
                      "aria-pressed": Hn === "draft",
                      onClick: () => Qs("draft"),
                      children: "초안 확인",
                    }),
                    e.jsx(NaraControls.Button, {
                      type: "button",
                      className: Hn === "tracking" ? "on" : void 0,
                      "aria-pressed": Hn === "tracking",
                      onClick: () => Qs("tracking"),
                      children: "수정·배포 추적",
                    }),
                  ],
                }),
              ],
            }),
            Hn === "draft"
              ? e.jsxs("div", {
                  style: Vl,
                  children: [
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "책임 저장소 및 기존 이슈 연결" }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "책임 저장소" }),
                            e.jsxs(NaraControls.Select, {
                              value: Gn,
                              onChange: (P) => jl(P.target.value),
                              children: [
                                e.jsx(NaraControls.Option, { value: "core", children: "core" }),
                                e.jsx(NaraControls.Option, { value: "desk", children: "desk" }),
                                e.jsx(NaraControls.Option, { value: "both", children: "both" }),
                              ],
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: Ts,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            disabled: kl,
                            onClick: fr,
                            children: "저장소 변경",
                          }),
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "기존 이슈 참조" }),
                            e.jsx(NaraControls.Input, {
                              value: Ss,
                              onChange: (P) => ks(P.target.value),
                              placeholder: "owner/repo#number",
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: Ts,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            disabled: !Ss.trim() || ol,
                            onClick: Ou,
                            children: "이슈 연결",
                          }),
                        }),
                        qa &&
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "연결된 이슈" }),
                              e.jsxs("a", {
                                href: qa.url,
                                target: "_blank",
                                rel: "noopener noreferrer",
                                children: [qa.repo, "#", qa.number],
                              }),
                            ],
                          }),
                        Nl && e.jsx("p", { style: ga, children: Nl }),
                        Ye && e.jsx("p", { style: wi, children: Ye }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "신고 분리·합치기" }),
                        e.jsxs("div", {
                          className: "bar",
                          style: Ts,
                          children: [
                            dl.occurrences.map((P) =>
                              e.jsxs(
                                NaraControls.Label,
                                {
                                  style: si,
                                  children: [
                                    e.jsx(NaraControls.Input, {
                                      type: "checkbox",
                                      style: ni,
                                      checked: Vt.includes(P),
                                      onChange: (Fe) =>
                                        Ml((Lt) =>
                                          Fe.target.checked
                                            ? [...Lt, P]
                                            : Lt.filter((Yn) => Yn !== P),
                                        ),
                                    }),
                                    e.jsx("span", { children: P }),
                                  ],
                                },
                                P,
                              ),
                            ),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              disabled: Vt.length === 0 || Vt.length >= dl.occurrences.length,
                              onClick: Lu,
                              children: "분리",
                            }),
                          ],
                        }),
                        Wr.length > 0 &&
                          e.jsxs("div", {
                            style: Vl,
                            children: [
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "합칠 원본 초안" }),
                                  e.jsxs(NaraControls.Select, {
                                    value: Al,
                                    onChange: (P) => gl(P.target.value),
                                    children: [
                                      e.jsx(NaraControls.Option, { value: "", children: "초안 선택" }),
                                      Wr.map((P) =>
                                        e.jsx(NaraControls.Option, { value: P.id, children: P.title }, P.id),
                                      ),
                                    ],
                                  }),
                                ],
                              }),
                              e.jsx("div", {
                                className: "bar",
                                style: Ts,
                                children: e.jsx(NaraControls.Button, {
                                  type: "button",
                                  disabled: !Al,
                                  onClick: mc,
                                  children: "합치기",
                                }),
                              }),
                            ],
                          }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "외부 전송 설정 및 발송 승인" }),
                        e.jsx("small", {
                          children: "실제 외부 서비스에 보내지 않는 로컬 시뮬레이션입니다.",
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: Ts,
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: si,
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  style: ni,
                                  checked: nl,
                                  onChange: (P) => _l(P.target.checked),
                                }),
                                e.jsx("span", { children: "서버 발행 지원" }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: si,
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  style: ni,
                                  checked: Dl,
                                  onChange: (P) => fi(P.target.checked),
                                }),
                                e.jsx("span", { children: "가짜 수신기 연결됨" }),
                              ],
                            }),
                          ],
                        }),
                        !nl &&
                          e.jsx("p", {
                            style: ui,
                            children:
                              "외부 발행을 지원하지 않는 서버입니다. 발행 설정을 변경할 수 없습니다.",
                          }),
                        io &&
                          e.jsx("p", {
                            style: wi,
                            children: "민감·비공개·미분류 초안은 외부 발송이 차단됩니다.",
                          }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "외부 전송 상태" }),
                            e.jsx("strong", { children: dl.publishEnabled ? "켜짐" : "꺼짐" }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "대상 저장소" }),
                            e.jsx(NaraControls.Input, {
                              value: qn,
                              disabled: !nl,
                              onChange: (P) => pl(P.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "작성자 ID" }),
                            e.jsx(NaraControls.Input, {
                              value: ai,
                              disabled: !nl,
                              onChange: (P) => ri(P.target.value),
                              placeholder: "desk-local-writer",
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: Ts,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            disabled: !nl || !Dl || Tl,
                            onClick: Fr,
                            children: dl.publishEnabled ? "외부 전송 끄기" : "외부 전송 켜기",
                          }),
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "발송 동작" }),
                            e.jsxs(NaraControls.Select, {
                              value: ml,
                              disabled: !nl,
                              onChange: (P) => G(P.target.value),
                              children: [
                                e.jsx(NaraControls.Option, { value: "create", children: "create" }),
                                e.jsx(NaraControls.Option, { value: "update", children: "update" }),
                                e.jsx(NaraControls.Option, { value: "reopen", children: "reopen" }),
                              ],
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "이슈 번호" }),
                            e.jsx(NaraControls.Input, {
                              value: _e,
                              disabled: !nl || ml === "create",
                              onChange: (P) => xt(P.target.value),
                              placeholder: "양의 정수",
                            }),
                          ],
                        }),
                        Yr && e.jsx("p", { style: ui, children: "재승인 필요" }),
                        Tt &&
                          !Yr &&
                          !Tt.used &&
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "승인 ID" }),
                              e.jsx("strong", { style: ga, children: Tt.id }),
                            ],
                          }),
                        e.jsxs("div", {
                          className: "bar",
                          style: Ts,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              disabled: !nl || io || (ml !== "create" && !oM(_e)),
                              onClick: Dd,
                              children: "발송 동작 승인",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              disabled: !nl || !Dl || io || !Ji || Xn,
                              onClick: () => bc(null),
                              children: "발송기 실행",
                            }),
                          ],
                        }),
                        os && e.jsxs("p", { style: uM, children: ["최근 발송 결과: ", os] }),
                        dl.ledger.length > 0 &&
                          e.jsxs("div", {
                            style: Vl,
                            children: [
                              e.jsx("h3", { children: "발송 원장" }),
                              dl.ledger.map((P) => {
                                const Fe = Ji && (Tt == null ? void 0 : Tt.key) === P.approvedKey;
                                return e.jsxs(
                                  "div",
                                  {
                                    className: "unit",
                                    style: Is,
                                    children: [
                                      e.jsxs("div", {
                                        className: "pair",
                                        children: [
                                          e.jsxs("a", {
                                            href: `https://github.com/${P.repo}/issues/${P.number}`,
                                            target: "_blank",
                                            rel: "noopener noreferrer",
                                            children: [P.repo, "#", P.number],
                                          }),
                                          e.jsx("small", {
                                            children:
                                              P.status === "completed"
                                                ? "등록 완료"
                                                : `실패 · ${P.reason}`,
                                          }),
                                        ],
                                      }),
                                      P.status !== "completed" &&
                                        Fe &&
                                        e.jsx("div", {
                                          className: "bar",
                                          style: Ts,
                                          children: e.jsx(NaraControls.Button, {
                                            type: "button",
                                            disabled: !nl || !Dl || io || Xn,
                                            onClick: () => bc(P),
                                            children: "재시도",
                                          }),
                                        }),
                                    ],
                                  },
                                  P.id,
                                );
                              }),
                            ],
                          }),
                      ],
                    }),
                  ],
                })
              : e.jsxs("div", {
                  style: Vl,
                  children: [
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "결함 배정 및 수명주기" }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "수명주기 배지" }),
                            e.jsx("strong", {
                              style: ls.lifecycle === "배포 확인됨" ? ga : ui,
                              children: ls.lifecycle,
                            }),
                          ],
                        }),
                        dl.status !== "confirmed" &&
                          e.jsxs("p", {
                            style: ui,
                            children: ["미확정 초안(", dl.status, ")은 배정할 수 없습니다."],
                          }),
                        e.jsx("div", {
                          className: "bar",
                          style: Ts,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            disabled: dl.status !== "confirmed" || Ll,
                            onClick: () => Bo(!ls.assigned),
                            children: ls.assigned ? "배정 해제" : "확인된 결함 배정",
                          }),
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "재현 증거 및 수정 검증" }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "재현 상태" }),
                            e.jsxs(NaraControls.Select, {
                              value: ls.reproStatus,
                              onChange: (P) => vn((Fe) => ({ ...Fe, reproStatus: P.target.value })),
                              children: [
                                e.jsx(NaraControls.Option, { value: "미재현", children: "미재현" }),
                                e.jsx(NaraControls.Option, { value: "재현됨", children: "재현됨" }),
                              ],
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "재현 조건" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.reproCondition,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, reproCondition: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "기준 SHA" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.baseSha,
                              onChange: (P) => vn((Fe) => ({ ...Fe, baseSha: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "기준 SHA 실패 시험" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.baseFailedTest,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, baseFailedTest: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "수정 SHA" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.fixSha,
                              onChange: (P) => vn((Fe) => ({ ...Fe, fixSha: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: si,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              style: ni,
                              checked: ls.sameTestPassed,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, sameTestPassed: P.target.checked })),
                            }),
                            e.jsx("span", { children: "같은 시험 통과" }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: si,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              style: ni,
                              checked: ls.normalControlPassed,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, normalControlPassed: P.target.checked })),
                            }),
                            e.jsx("span", { children: "정상 대조 통과" }),
                          ],
                        }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "PR 기록 및 독립 리뷰" }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "PR 링크" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.prUrl,
                              onChange: (P) => vn((Fe) => ({ ...Fe, prUrl: P.target.value })),
                              placeholder: "https://github.com/owner/repo/pull/12",
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "PR 작성자" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.prAuthor,
                              onChange: (P) => vn((Fe) => ({ ...Fe, prAuthor: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "병합 SHA" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.mergeSha,
                              onChange: (P) => vn((Fe) => ({ ...Fe, mergeSha: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: si,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              style: ni,
                              checked: ls.prMerged,
                              onChange: (P) => vn((Fe) => ({ ...Fe, prMerged: P.target.checked })),
                            }),
                            e.jsx("span", {
                              children:
                                "PR 병합 완료 (링크 기록만 저장하고 직접 병합하지 않습니다)",
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "리뷰어" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.reviewer,
                              onChange: (P) => vn((Fe) => ({ ...Fe, reviewer: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "리뷰 판정" }),
                            e.jsxs(NaraControls.Select, {
                              value: ls.reviewVerdict,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, reviewVerdict: P.target.value })),
                              children: [
                                e.jsx(NaraControls.Option, { value: "리뷰 대기", children: "리뷰 대기" }),
                                e.jsx(NaraControls.Option, {
                                  value: "독립 리뷰 승인",
                                  children: "독립 리뷰 승인",
                                }),
                                e.jsx(NaraControls.Option, { value: "수정 요청", children: "수정 요청" }),
                              ],
                            }),
                          ],
                        }),
                        pc &&
                          e.jsx("p", {
                            style: wi,
                            children: "작성 봇은 자기 PR을 승인·병합할 수 없습니다.",
                          }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "배포 빌드 증거 및 관측 표본" }),
                        e.jsx("small", {
                          children: "병합만 됐거나 표본이 없으면 배포 확인 대기로 남습니다.",
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "빌드 버전" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.buildVersion,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, buildVersion: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "빌드 SHA-256 (64자리 16진수)" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.buildSha256,
                              onChange: (P) => vn((Fe) => ({ ...Fe, buildSha256: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: si,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              style: ni,
                              checked: ls.provenanceVerified,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, provenanceVerified: P.target.checked })),
                            }),
                            e.jsx("span", { children: "빌드 출처 검증됨" }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "표본 ID" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.sampleId,
                              onChange: (P) => vn((Fe) => ({ ...Fe, sampleId: P.target.value })),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "표본 관측 빌드 SHA-256" }),
                            e.jsx(NaraControls.Input, {
                              value: ls.observedBuildRef,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, observedBuildRef: P.target.value })),
                              placeholder: "위 빌드와 일치해야 합니다",
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: si,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              style: ni,
                              checked: ls.premiseObserved,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, premiseObserved: P.target.checked })),
                            }),
                            e.jsx("span", { children: "계약 전제 관측됨" }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: si,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              style: ni,
                              checked: ls.normalConfirmed,
                              onChange: (P) =>
                                vn((Fe) => ({ ...Fe, normalConfirmed: P.target.checked })),
                            }),
                            e.jsx("span", { children: "정상 결과 확인됨" }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: Ts,
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: Ll || pc,
                            onClick: () => Bo(),
                            children: "추적 기록 저장",
                          }),
                        }),
                        la && e.jsx("p", { style: ga, children: la }),
                        ka && e.jsx("p", { style: wi, children: ka }),
                      ],
                    }),
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsx("h3", { children: "재발 판정" }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "바이너리 버전" }),
                            e.jsx(NaraControls.Input, { value: Qi, onChange: (P) => K(P.target.value) }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "kit 버전" }),
                            e.jsx(NaraControls.Input, { value: Ae, onChange: (P) => vt(P.target.value) }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "Desk 버전" }),
                            e.jsx(NaraControls.Input, {
                              value: is,
                              onChange: (P) => aa(P.target.value),
                              placeholder: "미입력",
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "Desk 수정 포함 여부" }),
                            e.jsxs(NaraControls.Select, {
                              value: Di,
                              onChange: (P) => ki(P.target.value),
                              children: [
                                e.jsx(NaraControls.Option, { value: "미확인", children: "미확인" }),
                                e.jsx(NaraControls.Option, { value: "포함", children: "포함" }),
                                e.jsx(NaraControls.Option, { value: "미포함", children: "미포함" }),
                              ],
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: si,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              style: ni,
                              checked: Vi,
                              onChange: (P) => ur(P.target.checked),
                            }),
                            e.jsx("span", { children: "kit에 수정 포함" }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: Ts,
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              disabled: ra,
                              onClick: Ur,
                              children: "재발/구 kit 판정",
                            }),
                            te === "승인 필요 재오픈" &&
                              e.jsx(NaraControls.Button, {
                                type: "button",
                                className: "primary",
                                onClick: $a,
                                children: "재오픈 이동",
                              }),
                          ],
                        }),
                        te &&
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "판정 배지" }),
                              e.jsx("strong", { style: ui, children: te }),
                            ],
                          }),
                      ],
                    }),
                  ],
                }),
          ],
        }),
      c === "watch" &&
        e.jsxs("div", {
          style: Vl,
          children: [
            e.jsxs("div", {
              className: "unit",
              style: Is,
              children: [
                e.jsx("h3", { children: "병합 뒤 배포 감시" }),
                e.jsxs("div", {
                  style: Vl,
                  children: [
                    e.jsxs(NaraControls.Label, {
                      style: si,
                      children: [
                        e.jsx(NaraControls.Input, {
                          type: "checkbox",
                          style: ni,
                          checked: yl,
                          onChange: (P) => ae(P.target.checked),
                        }),
                        e.jsx("span", { children: "배포 감시 기능 표지 켜기" }),
                      ],
                    }),
                    e.jsxs(NaraControls.Label, {
                      children: [
                        e.jsx("span", { children: "일시 중지 사유" }),
                        e.jsxs(NaraControls.Select, {
                          value: Nt,
                          onChange: (P) => qt(P.target.value),
                          children: [
                            e.jsx(NaraControls.Option, { value: "regression", children: "regression" }),
                            e.jsx(NaraControls.Option, { value: "manual_check", children: "manual_check" }),
                            e.jsx(NaraControls.Option, { value: "none", children: "없음" }),
                          ],
                        }),
                      ],
                    }),
                  ],
                }),
                Nt !== "none" &&
                  e.jsxs("div", {
                    className: "unit",
                    style: Is,
                    children: [
                      e.jsx("p", {
                        style: ui,
                        children:
                          Nt === "regression"
                            ? "병합 뒤 실패가 확인돼 공장을 멈췄어요. 감시 상세와 되돌리기 PR을 확인한 뒤 재개해 주세요."
                            : `Paused: ${Nt}`,
                      }),
                      e.jsx("div", {
                        className: "bar",
                        style: Ts,
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: () => qt("none"),
                          children: "Resume",
                        }),
                      }),
                    ],
                  }),
              ],
            }),
            yl &&
              e.jsxs(e.Fragment, {
                children: [
                  e.jsxs("div", {
                    className: "unit",
                    style: Is,
                    children: [
                      e.jsx("h3", { children: "감시 목록" }),
                      $s.map((P) =>
                        e.jsx(
                          StatusListButton,
                          {
                            prefix: "PR " + P.pr,
                            title: P.title,
                            status: fy(P.status),
                            tone: P.status === "failed" ? wi : P.status === "passed" ? ga : ui,
                            active: pn?.id === P.id,
                            onSelect: () => Nd(P.id),
                          },
                          P.id,
                        ),
                      ),
                    ],
                  }),
                  pn &&
                    e.jsxs("div", {
                      className: "unit",
                      style: Is,
                      children: [
                        e.jsxs("h3", { children: ["배포 감시 상세 · PR ", pn.pr] }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "상태 배지" }),
                            e.jsx("strong", { children: fy(pn.status) }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "실패·관측 신호" }),
                            e.jsx("span", { children: pn.signal }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "pair",
                          children: [
                            e.jsx("span", { children: "시작 / 기한" }),
                            e.jsxs("small", { children: [pn.startedAt, " ~ ", pn.deadlineAt] }),
                          ],
                        }),
                        pn.noDeployRecord &&
                          e.jsx("p", {
                            style: ui,
                            children: "배포 기록 없음: 아직 배포 이벤트를 받지 못했습니다.",
                          }),
                        pn.reason &&
                          e.jsxs("div", {
                            className: "pair",
                            children: [
                              e.jsx("span", { children: "사람 확인 사유" }),
                              e.jsx("span", { children: pn.reason }),
                            ],
                          }),
                        pn.revert &&
                          e.jsxs("div", {
                            className: "unit",
                            style: Is,
                            children: [
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: "되돌리기 PR" }),
                                  aM(pn.revert.url)
                                    ? e.jsxs("a", {
                                        href: pn.revert.url,
                                        target: "_blank",
                                        rel: "noopener noreferrer",
                                        children: ["되돌리기 PR #", pn.revert.number],
                                      })
                                    : e.jsxs("small", {
                                        children: [
                                          "안전하지 않은 링크 차단됨 (#",
                                          pn.revert.number,
                                          ")",
                                        ],
                                      }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                children: [
                                  e.jsx("span", { children: "비교 결과 상태" }),
                                  e.jsxs(NaraControls.Select, {
                                    value: pn.revert.check,
                                    onChange: (P) =>
                                      on((Fe) =>
                                        Fe.map((Lt) =>
                                          Lt.id === pn.id
                                            ? {
                                                ...Lt,
                                                revert: { ...Lt.revert, check: P.target.value },
                                              }
                                            : Lt,
                                        ),
                                      ),
                                    children: [
                                      e.jsx(NaraControls.Option, { value: "exact", children: "exact" }),
                                      e.jsx(NaraControls.Option, { value: "pending", children: "pending" }),
                                      e.jsx(NaraControls.Option, {
                                        value: "different",
                                        children: "different",
                                      }),
                                      e.jsx(NaraControls.Option, { value: "conflict", children: "conflict" }),
                                      e.jsx(NaraControls.Option, {
                                        value: "unknown_check",
                                        children: "unknown_check",
                                      }),
                                    ],
                                  }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                children: [
                                  e.jsx("span", { children: "비교 결과" }),
                                  e.jsx("strong", { children: rM(pn.revert.check) }),
                                ],
                              }),
                            ],
                          }),
                      ],
                    }),
                  e.jsxs("div", {
                    className: "unit",
                    style: Is,
                    children: [
                      e.jsx("h3", { children: "배포 감시 설정" }),
                      e.jsxs(NaraControls.Label, {
                        style: si,
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            style: ni,
                            checked: Jc,
                            onChange: (P) => {
                              Ti(P.target.checked), Ba(!0);
                            },
                          }),
                          e.jsx("span", { children: "감시 켜기" }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "감시 시간 (분)" }),
                          e.jsx(NaraControls.Input, {
                            type: "number",
                            value: Va,
                            onChange: (P) => {
                              To(P.target.value), Ba(!0);
                            },
                          }),
                        ],
                      }),
                      e.jsxs("small", { children: ["저장 단위: ", (Number(Va) || 0) * 60, "초"] }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "배포 환경" }),
                          e.jsx(NaraControls.Input, {
                            value: qc,
                            onChange: (P) => {
                              zo(P.target.value), Ba(!0);
                            },
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        children: [
                          e.jsx("span", { children: "서비스 응답 주소 (https)" }),
                          e.jsx(NaraControls.Input, {
                            value: uc,
                            onChange: (P) => {
                              Xc(P.target.value), Ba(!0);
                            },
                          }),
                        ],
                      }),
                      e.jsxs(NaraControls.Label, {
                        style: si,
                        children: [
                          e.jsx(NaraControls.Input, {
                            type: "checkbox",
                            style: ni,
                            checked: $c,
                            onChange: (P) => {
                              xr(P.target.checked), Ba(!0);
                            },
                          }),
                          e.jsx("span", { children: "DB 마이그레이션 없음" }),
                        ],
                      }),
                      !$c &&
                        e.jsxs(NaraControls.Label, {
                          children: [
                            e.jsx("span", { children: "마이그레이션 경로" }),
                            e.jsx(NaraControls.Input, {
                              value: jr,
                              onChange: (P) => {
                                Pr(P.target.value), Ba(!0);
                              },
                            }),
                          ],
                        }),
                      e.jsx("div", {
                        className: "bar",
                        style: Ts,
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: yr,
                          children: "감시 설정 저장",
                        }),
                      }),
                      hc && e.jsx("p", { style: wi, children: hc }),
                      wa &&
                        e.jsxs("div", {
                          style: Vl,
                          children: [
                            e.jsx("small", {
                              children: wa.includes("postMergeWatch")
                                ? "postMergeWatch 포함됨"
                                : "postMergeWatch 생략됨",
                            }),
                            e.jsx("pre", {
                              style: { margin: 0, overflow: "auto", fontSize: 12 },
                              children: wa,
                            }),
                          ],
                        }),
                    ],
                  }),
                ],
              }),
          ],
        }),
      c === "checks" && e.jsx(NaraFlows.Example, { flow:CompletionEvidence, initial:i===855?"passed":"setup" }),
    ],
  });
}
const xM = {
  96: "mail",
  621: "mail",
  622: "mail",
  529: "wizard",
  530: "wizard",
  531: "wizard",
  532: "wizard",
  533: "wizard",
  534: "wizard",
  535: "wizard",
  536: "wizard",
  537: "wizard",
  538: "wizard",
  539: "wizard",
  544: "ticket",
  545: "ticket",
  546: "ticket",
  547: "ticket",
  548: "ticket",
  549: "ticket",
  550: "ticket",
  551: "ticket",
  587: "routing",
  588: "routing",
  589: "routing",
  590: "routing",
  591: "routing",
  592: "routing",
  593: "routing",
  594: "routing",
};
const jp = [
  { id: "slack", label: "Slack", oauth: !1 },
  { id: "telegram", label: "Telegram", oauth: !1 },
  { id: "discord", label: "Discord", oauth: !1 },
  { id: "imap", label: "IMAP / SMTP", oauth: !1 },
  { id: "google", label: "Google", oauth: !0 },
  { id: "outlook", label: "Outlook", oauth: !0 },
];
const jM = ["telegram", "slack", "discord", "whatsapp", "matrix", "webhook"];
const vy = ["approve", "decide", "read"];
const hm = [
  {
    id: "cli-codex",
    label: "cli-codex (로컬 CLI)",
    supportsEndpoint: !1,
    isHttp: !1,
    isMedia: !1,
  },
  {
    id: "http-openai",
    label: "http-openai (HTTP API)",
    supportsEndpoint: !0,
    isHttp: !0,
    isMedia: !1,
  },
  {
    id: "http-media",
    label: "http-media (HTTP 미디어)",
    supportsEndpoint: !0,
    isHttp: !0,
    isMedia: !0,
  },
];
const pM = [
  {
    id: "team-default-cli",
    model: "codex-mini",
    harness: "cli-codex",
    authMode: "host_cli_login",
    endpoint: "",
    vaultRef: "",
    adapter: "",
    bots: ["보리", "한결"],
    usable: !0,
    reason: "",
  },
  {
    id: "shared-api-route",
    model: "gpt-4o-mini",
    harness: "http-openai",
    authMode: "vault_ref",
    endpoint: "https://api.example.test/v1",
    vaultRef: "vault://test/openai-key",
    adapter: "",
    bots: ["보리", "입금 봇"],
    usable: !0,
    reason: "",
  },
  {
    id: "media-studio-http",
    model: "media-gen-v1",
    harness: "http-media",
    authMode: "api_key",
    endpoint: "https://media.example.test/v1",
    vaultRef: "",
    adapter: "image-rest-v1",
    bots: ["보리"],
    usable: !0,
    reason: "",
  },
  {
    id: "broken-vault-route",
    model: "legacy-chat",
    harness: "http-openai",
    authMode: "vault_ref",
    endpoint: "https://legacy.example.test/v1",
    vaultRef: "",
    adapter: "",
    bots: ["입금 봇"],
    usable: !1,
    reason: "보관함 참조가 비어 있어 이 바인딩으로 답할 수 없어요.",
  },
];
const mM = {
  display: "grid",
  gap: 12,
  width: "100%",
  maxWidth: 740,
  minWidth: 0,
  boxSizing: "border-box",
  color: "var(--fg)",
};
const ws = { display: "grid", gap: 4, minWidth: 0, fontSize: 13, color: "var(--fg2)" };
const Ms = {
  width: "100%",
  minWidth: 0,
  boxSizing: "border-box",
  padding: "8px 10px",
  borderRadius: 8,
  border: "1px solid var(--edge)",
  background: "var(--card)",
  color: "var(--fg)",
  fontSize: 14,
};
const ic = {
  display: "flex",
  alignItems: "center",
  gap: 8,
  fontSize: 13,
  color: "var(--fg2)",
  cursor: "pointer",
};
const Yh = {
  display: "grid",
  gap: 10,
  padding: 12,
  borderRadius: 12,
  border: "1px solid var(--line)",
  background: "var(--s1)",
  minWidth: 0,
  boxSizing: "border-box",
};
const Hl = {
  display: "grid",
  gap: 8,
  padding: 10,
  borderRadius: 10,
  border: "1px solid var(--line)",
  background: "var(--card)",
  minWidth: 0,
  boxSizing: "border-box",
};
function Gi(l) {
  return l === "error"
    ? {
        padding: "9px 12px",
        borderRadius: 10,
        border: "1px solid var(--red)",
        background: "var(--s1)",
        color: "var(--red)",
        fontSize: 13,
        lineHeight: 1.45,
        overflowWrap: "anywhere",
      }
    : l === "warn"
      ? {
          padding: "9px 12px",
          borderRadius: 10,
          border: "1px solid var(--amb)",
          background: "var(--ambs)",
          color: "var(--amb)",
          fontSize: 13,
          lineHeight: 1.45,
          overflowWrap: "anywhere",
        }
      : l === "ok"
        ? {
            padding: "9px 12px",
            borderRadius: 10,
            border: "1px solid var(--green)",
            background: "var(--s1)",
            color: "var(--green)",
            fontSize: 13,
            lineHeight: 1.45,
            overflowWrap: "anywhere",
          }
        : {
            padding: "9px 12px",
            borderRadius: 10,
            border: "1px solid var(--edge)",
            background: "var(--s2)",
            color: "var(--fg)",
            fontSize: 13,
            lineHeight: 1.45,
            overflowWrap: "anywhere",
          };
}
const rd = {
  display: "inline-flex",
  alignItems: "center",
  padding: "2px 8px",
  borderRadius: 999,
  border: "1px solid var(--edge)",
  background: "var(--s2)",
  color: "var(--fg2)",
  fontSize: 12,
  whiteSpace: "nowrap",
};
function Wh(l) {
  return {
    padding: "7px 12px",
    borderRadius: 8,
    border: l ? "1px solid var(--fg)" : "1px solid var(--line)",
    background: l ? "var(--s3)" : "var(--s1)",
    color: l ? "var(--fg)" : "var(--fg2)",
    fontWeight: l ? 700 : 500,
    fontSize: 13,
    cursor: "pointer",
  };
}
function Il(l = !1) {
  return {
    padding: "7px 11px",
    borderRadius: 8,
    border: l ? "1px solid var(--fg)" : "1px solid var(--edge)",
    background: l ? "var(--s3)" : "var(--s2)",
    color: "var(--fg)",
    fontWeight: l ? 700 : 500,
    fontSize: 13,
    cursor: "pointer",
  };
}
function pp({ index: l = 0, alt: i }) {
  return NaraBots.renderFace(React.createElement, {
    preset: l,
    wrap: true,
    size: 28,
    display: "inline-block",
    alt: i || true,
    ariaHidden: false,
  });
}
function Iy(l) {
  return hm.find((i) => i.id === l) || hm[0];
}
function bM(l) {
  return [534, 535, 536, 537, 538, 539].includes(l) ? "google" : l === 530 ? "imap" : "slack";
}
function gM({ line: l }) {
  const i = Number(l) || 529,
    r = React.useRef([]),
    c = React.useRef(null),
    u = React.useRef(null),
    d = (ae, Nt = 180) => {
      const qt = window.setTimeout(() => {
        (r.current = r.current.filter(($s) => $s !== qt)), ae();
      }, Nt);
      r.current.push(qt);
    };
  React.useEffect(
    () => () => {
      r.current.forEach((ae) => window.clearTimeout(ae)), (r.current = []);
    },
    [],
  );
  const [h, x] = React.useState(xM[i] || "wizard"),
    [j, p] = React.useState("normal"),
    [y, g] = React.useState(!1),
    [S, v] = React.useState(!1),
    [k, A] = React.useState(!1),
    [z, w] = React.useState(i === 621 || i === 622 ? "connector" : "account"),
    [N, T] = React.useState("work@example.com"),
    [D, Z] = React.useState(!1),
    [H, U] = React.useState(!1),
    [W, q] = React.useState(i === 622),
    [oe, J] = React.useState("sender@external.example"),
    [se, X] = React.useState("me@example.com"),
    [F, de] = React.useState("주간 일정 확인 요청"),
    [B, Y] = React.useState("첨부한 회의 일정을 확인하고 회신해 주세요."),
    [Q, ee] = React.useState(!1),
    [ce, O] = React.useState(null),
    [ne, ie] = React.useState(""),
    [E, L] = React.useState(bM(i)),
    [re, pe] = React.useState(i === 532 ? 2 : i === 533 ? 3 : 1),
    [Be, Ke] = React.useState(i === 533 ? "팀 알림 Slack" : ""),
    [Xe, Ge] = React.useState(""),
    [De, Re] = React.useState(""),
    [Le, bt] = React.useState(""),
    [Pe, jt] = React.useState(""),
    [He, Ee] = React.useState(""),
    [lt, Me] = React.useState(i === 533),
    [tt, it] = React.useState(!1),
    [ft, At] = React.useState("boss@example.com"),
    [Dt, Mt] = React.useState(!1),
    [ze, st] = React.useState(null),
    [gt, le] = React.useState(""),
    [me, et] = React.useState(null),
    [at, It] = React.useState([536, 537, 539].includes(i)),
    [pt, St] = React.useState("paste"),
    [Et, Ze] = React.useState(!1),
    [Ie, Ce] = React.useState(""),
    [Je, be] = React.useState(""),
    [kt, ye] = React.useState(""),
    [ot, dt] = React.useState(null),
    [ct, Jt] = React.useState(!1),
    [cs, Bs] = React.useState(i === 538),
    [Ds, Vs] = React.useState(""),
    [ts, Os] = React.useState(null),
    [yn, Ys] = React.useState(null),
    [Ft, _t] = React.useState(""),
    [es, zs] = React.useState(null),
    [fs, wn] = React.useState(
      [550, 551].includes(i) ? "inbound" : [546, 547, 548, 549].includes(i) ? "ticket" : "pairing",
    ),
    [Ks, ys] = React.useState("telegram"),
    [Ls, jn] = React.useState(""),
    [Qt, Ue] = React.useState(""),
    [ht, Gt] = React.useState(""),
    [Ot, vs] = React.useState({ approve: !0, decide: !1, read: !1 }),
    [Mn, _s] = React.useState(null),
    [xs, Yt] = React.useState(() =>
      [547, 548, 549].includes(i)
        ? [
            {
              id: "tg-1001",
              displayName: "김 팀장",
              provider: "telegram",
              scopes: ["approve", "decide"],
            },
          ]
        : [],
    ),
    [en, Rs] = React.useState(() => ([547, 548, 549].includes(i) ? "tg-1001" : "")),
    [nn, tn] = React.useState("approve"),
    [Ws, ln] = React.useState("0"),
    [je, ge] = React.useState(i === 547 ? "thread-42" : ""),
    [zt, Cs] = React.useState(i === 547 ? "send-summary-01" : ""),
    [js, an] = React.useState(i === 547 ? "주간 보고 메일 발송" : ""),
    [Rt, Hs] = React.useState(null),
    [ps, Rn] = React.useState(""),
    [cl, An] = React.useState(!1),
    [tl, gi] = React.useState(!1),
    [Fs, Xl] = React.useState(() =>
      [548, 549].includes(i)
        ? [
            {
              id: "TK-9041",
              senderId: "tg-1001",
              provider: "telegram",
              action: "approve",
              targetId: "thread-42",
              actionKey: "send-summary-01",
              summary: "주간 보고 메일 발송",
              status: "active",
            },
          ]
        : [],
    ),
    [ke, rt] = React.useState("Telegram"),
    [Pt, sl] = React.useState(""),
    [Bl, Cn] = React.useState(!1),
    [Us, Ln] = React.useState(null),
    [Dn, Sn] = React.useState(i !== 587),
    [Jn, Ol] = React.useState(!1),
    [rn, xl] = React.useState(pM),
    [Js, Zn] = React.useState(i === 589 ? "bot-pinned-pro" : ""),
    [Zs, us] = React.useState("team-default-cli"),
    [cn] = React.useState("nara-base-v1"),
    [Un, qs] = React.useState(""),
    [Xt, Xs] = React.useState(""),
    [Sl, Hn] = React.useState("cli-codex"),
    [Qs, Gn] = React.useState("host_cli_login"),
    [jl, kl] = React.useState(""),
    [$l, Nl] = React.useState(""),
    [$, Ye] = React.useState(""),
    [yt, Ss] = React.useState(!1),
    [ks, ol] = React.useState(null),
    [wl, Vt] = React.useState(""),
    [Ml, Al] = React.useState({}),
    [gl, nl] = React.useState(null),
    [_l, Dl] = React.useState(null),
    [fi, qn] = React.useState([]),
    [pl, ai] = React.useState(!1),
    [ri, Tl] = React.useState(null),
    En = React.useMemo(() => jp.find((ae) => ae.id === E) || jp[0], [E]),
    ml = React.useMemo(() => Iy(Sl), [Sl]),
    G = React.useMemo(() => rn.find((ae) => ae.id === Un.trim()) || null, [rn, Un]),
    _e = React.useMemo(() => xs.find((ae) => ae.id === en) || xs[0] || null, [xs, en]),
    xt = _e ? _e.provider : Ks,
    Tt = React.useMemo(() => {
      const ae = Js.trim();
      if (ae) return { model: ae, reason: "이 봇에 직접 고른 모델이 우선 적용돼요.", error: !1 };
      const Nt = rn.find((qt) => qt.id === Zs);
      return Nt
        ? Nt.usable
          ? { model: Nt.model, reason: `붙인 바인딩(${Nt.id})으로 답해요.`, error: !1 }
          : {
              model: `${Nt.model} (사용 불가)`,
              reason: Nt.reason || "붙인 바인딩으로 답할 수 없어요.",
              error: !0,
            }
        : { model: cn, reason: "봇 모델과 바인딩이 없어 기본값으로 답해요.", error: !1 };
    }, [Js, rn, Zs, cn]),
    Qn = () => {
      x("mail"),
        w("connector"),
        q(!0),
        ie(""),
        d(() => {
          u.current && u.current.focus();
        }, 30);
    },
    Xn = () => {
      if ((ie(""), O(null), !oe.trim() || !se.trim() || !F.trim() || !B.trim())) {
        ie("보낸 사람, 받는 사람, 제목, 본문을 모두 입력해 주세요.");
        return;
      }
      ee(!0),
        d(() => {
          if ((ee(!1), j === "request_error" || !oe.includes("@") || oe.includes("fail"))) {
            ie("안전 규칙 검증에 실패했어요. 주소 형식이나 연결 상태를 확인해 주세요.");
            return;
          }
          const Nt = ft
            .split(",")
            .map((qt) => qt.trim().toLowerCase())
            .filter(Boolean)
            .includes(oe.trim().toLowerCase());
          O({
            taint: Nt ? "trusted_allowlist" : "untrusted_external",
            authorityCeiling: Nt ? "draft_only" : "read_only",
            canApprove: !1,
            canSendOutbound: !1,
          });
        }, 180);
    },
    yi = (ae) => {
      L(ae), st(null), le(""), et(null), Bs(!1), Os(null), dt(null), zs(null), pe(1);
    },
    os = () => {
      if ((le(""), st(null), y)) {
        st({
          tone: "warn",
          text: "이미 걸린 비상잠금 상태라 저장만 해 두고, 잠금이 풀리면 연결을 확인해요.",
        }),
          et({
            kind: En.label,
            label: Be.trim() || `${En.label} 연결`,
            account: Xe.trim(),
            allowlist: ft.trim(),
            sentAllowSendFlag: !1,
          });
        return;
      }
      Mt(!0),
        d(() => {
          if ((Mt(!1), j === "request_error")) {
            le("요청 오류: 연결 저장 요청을 처리하지 못했어요.");
            return;
          }
          if (j === "connect_fail") {
            st({ tone: "error", text: "연결 실패: 입력한 토큰이나 앱 비밀번호를 확인해 주세요." });
            return;
          }
          const ae = Be.trim() || `${En.label} 연결`;
          st({ tone: "ok", text: `연결됨 (${En.label} · ${ae})` }),
            et({
              kind: En.label,
              label: ae,
              account: Xe.trim(),
              allowlist: ft.trim(),
              sentAllowSendFlag: !1,
            });
        }, 180);
    },
    fl = async (ae) => {
      const Nt = ae.target.files && ae.target.files[0];
      if (Nt) {
        dt(null), Os(null);
        try {
          const qt = await Nt.text(),
            $s = JSON.parse(qt),
            on = $s.installed || $s.web || $s;
          if (!on || typeof on.client_id != "string" || on.client_id.trim().length < 4) {
            ye(""),
              dt({
                tone: "error",
                text: "credentials.json 형식이 올바르지 않아요. client_id 항목을 확인해 주세요.",
              });
            return;
          }
          ye(Nt.name),
            Ce(on.client_id.trim()),
            typeof on.client_secret == "string" && be(on.client_secret),
            dt({
              tone: "ok",
              text: `${Nt.name} 파일을 불러왔어요. 이제 브라우저로 인증할 수 있어요.`,
            });
        } catch {
          ye(""),
            dt({
              tone: "error",
              text: "JSON 파일을 읽지 못했어요. 파일 형식을 다시 확인해 주세요.",
            });
        } finally {
          ae.target.value = "";
        }
      }
    },
    ls = () => {
      if ((Os(null), le(""), !!!kt && Ie.trim().length < 4)) {
        Os({
          tone: "error",
          text: "먼저 credentials.json을 불러오거나 고급 설정에서 Client ID를 4자 이상 입력해 주세요.",
        });
        return;
      }
      Jt(!0),
        d(() => {
          if ((Jt(!1), j === "request_error" || j === "connect_fail")) {
            Os({
              tone: "error",
              text: "브라우저 인증을 시작하지 못했어요. 설정과 네트워크 상태를 확인해 주세요.",
            });
            return;
          }
          Ys({ allowSend: Et, allowlist: ft.trim(), mode: pt }),
            Bs(!0),
            Os({
              tone: "info",
              text: "새 탭을 열었어요. 브라우저 로그인을 마친 뒤 인증 안내를 확인해 주세요.",
            });
        }, 180);
    },
    vn = () => {
      Ds.trim() &&
        (Jt(!0),
        Os(null),
        d(() => {
          if ((Jt(!1), j === "request_error" || Ds.trim().toLowerCase() === "fail")) {
            Os({
              tone: "error",
              text: "인증 코드 확인에 실패했어요. 코드를 다시 붙여 넣어 주세요.",
            });
            return;
          }
          Bs(!1), Vs(""), Os({ tone: "ok", text: `${En.label} 브라우저 인증이 완료됐어요.` });
        }, 180));
    },
    Ll = () => {
      !Ft.trim() ||
        y ||
        ct ||
        (Jt(!0),
        zs(null),
        d(() => {
          if ((Jt(!1), j === "request_error" || Ft.trim().toLowerCase().includes("error"))) {
            zs({
              tone: "error",
              text: "수동 토큰 연결 요청에 실패했어요. 입력한 값은 그대로 남겼어요.",
            });
            return;
          }
          _t(""), zs({ tone: "ok", text: `${En.label} 계정을 수동 토큰으로 연결했어요.` });
        }, 180));
    },
    Pa = (ae) => {
      vs((Nt) => ({ ...Nt, [ae]: !Nt[ae] }));
    },
    la = () => {
      _s(null);
      const ae = vy.filter((qt) => Ot[qt]);
      if (!Ls.trim() || !Qt.trim() || ae.length === 0) {
        _s({
          tone: "error",
          text: "발신자 ID, 표시 이름을 입력하고 허용 범위를 하나 이상 켜 주세요.",
        });
        return;
      }
      if (j === "request_error" || j === "connect_fail") {
        _s({ tone: "error", text: "페어링 요청을 만들지 못했어요. 잠시 뒤 다시 시도해 주세요." });
        return;
      }
      const Nt = {
        id: Ls.trim(),
        displayName: Qt.trim(),
        provider: Ks,
        scopes: ae,
        memo: ht.trim(),
      };
      Yt((qt) => [Nt, ...qt]),
        Rs(Nt.id),
        jn(""),
        Ue(""),
        Gt(""),
        _s({ tone: "ok", text: `${Nt.displayName} (${Nt.provider}) 페어링 요청을 등록했어요.` });
    },
    ia = () => {
      if ((Hs(null), !en.trim() || !je.trim() || !zt.trim() || !js.trim())) {
        Hs({ tone: "error", text: "발신자, 대상 ID, Action Key, 요청 요약을 모두 채워 주세요." });
        return;
      }
      if (j === "request_error" || j === "connect_fail") {
        Hs({
          tone: "error",
          text: "승인표 발급에 실패했어요. 입력값을 확인하고 다시 시도해 주세요.",
        });
        return;
      }
      const ae = xs.find(($s) => $s.id === en),
        Nt = `TK-${9042 + Fs.length}`,
        qt = {
          id: Nt,
          senderId: en,
          provider: ae ? ae.provider : Ks,
          action: nn,
          choiceIndex: nn === "decide" ? Ws : void 0,
          targetId: je.trim(),
          actionKey: zt.trim(),
          summary: js.trim(),
          status: "active",
        };
      Xl(($s) => [qt, ...$s]), Cs(""), Hs({ tone: "ok", text: `ActionTicket issued (${Nt})` });
    },
    ka = (ae) => {
      !cl ||
        !tl ||
        ps ||
        (Rn(ae.id),
        Hs(null),
        d(() => {
          if ((Rn(""), j === "request_error" || j === "connect_fail")) {
            Hs({ tone: "error", text: `${ae.provider} 카드 전송에 실패했어요.` });
            return;
          }
          Xl((Nt) => Nt.map((qt) => (qt.id === ae.id ? { ...qt, delivered: !0 } : qt))),
            Hs({ tone: "ok", text: `Delivered card for ${ae.id} (${ae.provider})` });
        }, 180));
    },
    Na = (ae) => {
      ps ||
        (Rn(ae.id),
        Hs(null),
        d(() => {
          if ((Rn(""), j === "request_error" || j === "connect_fail")) {
            Hs({ tone: "error", text: `${ae.id} 취소에 실패했어요.` });
            return;
          }
          Xl((Nt) => Nt.map((qt) => (qt.id === ae.id ? { ...qt, status: "revoked" } : qt))),
            Hs({ tone: "ok", text: `Revoked ${ae.id}` });
        }, 180));
    },
    Qi = () => {
      !Pt.trim() ||
        Bl ||
        (Cn(!0),
        Ln(null),
        d(() => {
          if ((Cn(!1), j === "request_error")) {
            Ln({ tone: "error", text: "확인 실패: 잠시 뒤 다시 시도해 주세요." });
            return;
          }
          const ae = Pt.toLowerCase(),
            Nt =
              ae.includes("차단") ||
              ae.includes("송금") ||
              ae.includes("비밀") ||
              ae.includes("http://");
          Ln(
            Nt
              ? { tone: "warn", text: "차단: 민감한 동작 또는 외부 링크가 감지됐어요." }
              : { tone: "ok", text: "허용: 일반 대화 규칙을 통과했어요." },
          );
        }, 180));
    },
    K = () => {
      if (Dn) {
        Sn(!1);
        return;
      }
      Sn(!0),
        Ol(!0),
        d(() => {
          Ol(!1);
        }, 180);
    },
    Ae = (ae) => {
      qs(ae.id),
        Xs(ae.model),
        Hn(ae.harness),
        Gn(ae.authMode),
        kl(ae.endpoint || ""),
        Nl(ae.vaultRef || ""),
        Ye(ae.adapter || ""),
        ol(null),
        ae.bots.length > 1
          ? Vt(`공유 바인딩 경고: 이 바인딩은 ${ae.bots.join(", ")} 봇이 함께 쓰고 있어요.`)
          : Vt("");
    },
    vt = (ae) => {
      const Nt = Iy(ae);
      if ((Hn(ae), !Nt.supportsEndpoint)) {
        Gn("host_cli_login"), kl(""), Nl(""), Ye("");
        return;
      }
      Qs === "host_cli_login" && Gn("api_key"), Nt.isMedia || Ye("");
    },
    is = (ae) => {
      if ((ol(null), !ae.usable)) {
        Al((Nt) => ({ ...Nt, [ae.id]: ae.reason }));
        return;
      }
      Al((Nt) => ({ ...Nt, [ae.id]: "" })),
        nl({ binding: ae, beforeModel: Tt.model, afterModel: ae.model, clearsPinned: !!Js.trim() });
    },
    aa = () => {
      if (!gl) return;
      const ae = gl.binding;
      Zn(""),
        us(ae.id),
        nl(null),
        ol({
          tone: "ok",
          text: `${ae.id} 바인딩으로 답하도록 바꿨어요. 직접 고른 모델은 지웠어요.`,
        });
    },
    Di = (ae) =>
      ae
        ? Xt.trim()
          ? ml.supportsEndpoint && !jl.trim()
            ? "HTTP 계열 하네스는 엔드포인트 주소를 입력해 주세요."
            : Qs === "vault_ref" && !$l.trim()
              ? "vault_ref 인증은 보관함 참조 이름을 입력해 주세요."
              : ml.isMedia && !$.trim()
                ? "http-media 하네스는 어댑터 이름을 입력해 주세요."
                : ""
          : "모델 이름을 입력해 주세요."
        : "바인딩 ID를 입력해 주세요.",
    ki = (ae, Nt) => {
      Ss(!0),
        Dl(null),
        ol(null),
        d(() => {
          if ((Ss(!1), j === "request_error")) {
            ol({ tone: "error", text: "바인딩 저장 요청에 실패했어요." });
            return;
          }
          const qt = {
            id: ae,
            model: Xt.trim(),
            harness: Sl,
            authMode: Qs,
            endpoint: ml.supportsEndpoint ? jl.trim() : "",
            vaultRef: Qs === "vault_ref" ? $l.trim() : "",
            adapter: ml.isMedia ? $.trim() : "",
            bots: G && ae === G.id ? G.bots : ["보리"],
            usable: !0,
            reason: "",
          };
          xl(($s) =>
            $s.some((hr) => hr.id === ae) ? $s.map((hr) => (hr.id === ae ? qt : hr)) : [...$s, qt],
          ),
            ae !== Un.trim() && qs(ae),
            ol({ tone: "ok", text: Nt || "바인딩 저장됨" });
        }, 180);
    },
    Vi = () => {
      const ae = Un.trim(),
        Nt = Di(ae);
      if (Nt) {
        ol({ tone: "error", text: Nt });
        return;
      }
      if (G && G.bots.length > 1 && G.model !== Xt.trim()) {
        Dl({ targetId: ae, bots: G.bots, beforeModel: G.model, afterModel: Xt.trim() });
        return;
      }
      ki(ae, "바인딩 저장됨");
    },
    ur = () => {
      const ae = Un.trim(),
        Nt = Di(ae);
      if (Nt) {
        ol({ tone: "error", text: Nt });
        return;
      }
      let qt = `${ae}-bot-copy`,
        $s = 2;
      for (; rn.some((on) => on.id === qt); ) (qt = `${ae}-bot-copy-${$s}`), ($s += 1);
      Vt(""), ki(qt, `이 봇 전용 복사본(${qt})으로 저장했어요.`);
    },
    ra = Jn || k || pl || y || S,
    Ki = y || S || yt,
    te = () => {
      Tl(null),
        qn((ae) => [
          ...ae,
          {
            uid: `step-${Date.now()}-${ae.length + 1}`,
            key: "",
            kind: "text",
            bindingId: rn[0] ? rn[0].id : "",
          },
        ]);
    },
    Ct = () => {
      Tl(null);
      for (let ae = 0; ae < fi.length; ae += 1) {
        const Nt = fi[ae];
        if (!Nt.key.trim() || !Nt.bindingId) {
          Tl({ tone: "error", text: `${ae + 1}단계의 단계 키와 바인딩을 모두 입력해 주세요.` });
          return;
        }
        const qt = rn.find((on) => on.id === Nt.bindingId);
        if ((Nt.kind === "image" || Nt.kind === "video") && (!qt || qt.harness !== "http-media")) {
          Tl({
            tone: "error",
            text: `${ae + 1}단계는 미디어 단계라 http-media 바인딩만 연결할 수 있어요.`,
          });
          return;
        }
        if (Nt.kind === "video" && ae !== fi.length - 1) {
          Tl({ tone: "error", text: "비디오 단계는 항상 마지막 단계여야 해요." });
          return;
        }
      }
      ai(!0),
        d(() => {
          if ((ai(!1), j === "request_error")) {
            Tl({ tone: "error", text: "라우트 단계 저장 요청에 실패했어요." });
            return;
          }
          Tl({
            tone: "ok",
            text:
              fi.length === 0
                ? "라우트 단계 저장됨 (빈 목록)"
                : `라우트 단계 저장됨 (${fi.length}개 단계)`,
          });
        }, 180);
    },
    yl = kt || Ie.trim().length >= 4 ? `${En.label}로 연결` : "브라우저로 인증하기";
  return e.jsxs("div", {
    style: mM,
    children: [
      e.jsxs("div", {
        className: "bar",
        role: "tablist",
        "aria-label": "연결 및 라우팅 영역",
        style: { display: "flex", flexWrap: "wrap", gap: 6 },
        children: [
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": h === "wizard",
            style: Wh(h === "wizard"),
            onClick: () => x("wizard"),
            children: "연결 마법사",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": h === "mail",
            style: Wh(h === "mail"),
            onClick: () => x("mail"),
            children: "메일·안전 규칙",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": h === "ticket",
            style: Wh(h === "ticket"),
            onClick: () => x("ticket"),
            children: "외부 수신·승인표",
          }),
          e.jsx(NaraControls.Button, {
            type: "button",
            role: "tab",
            "aria-selected": h === "routing",
            style: Wh(h === "routing"),
            onClick: () => x("routing"),
            children: "봇 바인딩·라우트",
          }),
        ],
      }),
      h === "mail" &&
        e.jsxs("section", {
          className: "unit",
          style: Yh,
          children: [
            e.jsxs("div", {
              style: { display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" },
              children: [
                e.jsx(pp, { index: 0, alt: "개인 비서" }),
                e.jsx("h3", {
                  style: { margin: 0, fontSize: 16 },
                  children: "개인 메일 및 커넥터",
                }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              style: { display: "flex", flexWrap: "wrap", gap: 6 },
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: Il(z === "account"),
                  onClick: () => w("account"),
                  children: "내 메일 연결",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: Il(z === "connector"),
                  onClick: () => w("connector"),
                  children: "커넥터·MCP",
                }),
              ],
            }),
            z === "account" &&
              e.jsxs("div", {
                style: Hl,
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "연결할 IMAP 메일함" }),
                      e.jsxs(NaraControls.Select, {
                        style: Ms,
                        value: N,
                        onChange: (ae) => T(ae.target.value),
                        children: [
                          e.jsx(NaraControls.Option, {
                            value: "work@example.com",
                            children: "업무 메일 (work@example.com)",
                          }),
                          e.jsx(NaraControls.Option, {
                            value: "personal@example.com",
                            children: "개인 메일 (personal@example.com)",
                          }),
                        ],
                      }),
                    ],
                  }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { display: "flex", flexWrap: "wrap", gap: 8 },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        onClick: () => Z(!0),
                        children: "개인 메일에 연결",
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: Il(),
                        onClick: Qn,
                        children: "이메일 미리보기 열기",
                      }),
                    ],
                  }),
                  D &&
                    e.jsxs("div", {
                      style: { display: "grid", gap: 8 },
                      children: [
                        e.jsxs("div", {
                          role: "status",
                          style: Gi("ok"),
                          children: [
                            e.jsx("b", { children: N }),
                            " 연결됨 · 기본은 ",
                            e.jsx("b", { children: "읽기 전용" }),
                            "이에요.",
                          ],
                        }),
                        e.jsxs("div", {
                          style: Hl,
                          children: [
                            e.jsxs("div", {
                              className: "pair",
                              style: {
                                display: "flex",
                                justifyContent: "space-between",
                                gap: 8,
                                flexWrap: "wrap",
                              },
                              children: [
                                e.jsx("b", { children: "읽기 전용 권한" }),
                                e.jsx("span", { children: "켜짐 · 메일 읽기와 아침 요약만 가능" }),
                              ],
                            }),
                            e.jsx("small", {
                              style: { color: "var(--fg3)" },
                              children: "읽기 전용 연결은 메일을 지우거나 외부로 보내지 않아요.",
                            }),
                          ],
                        }),
                        e.jsxs("div", {
                          style: Hl,
                          children: [
                            e.jsxs("div", {
                              className: "pair",
                              style: {
                                display: "flex",
                                justifyContent: "space-between",
                                gap: 8,
                                flexWrap: "wrap",
                              },
                              children: [
                                e.jsx("b", { children: "보내기 권한" }),
                                e.jsx("span", {
                                  children: H
                                    ? "켜짐 · 보낼 때마다 확인 요청"
                                    : "꺼짐 · 별도로 켜야 함",
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: ic,
                              children: [
                                e.jsx(NaraControls.Input, {
                                  type: "checkbox",
                                  checked: H,
                                  onChange: (ae) => U(ae.target.checked),
                                }),
                                e.jsx("span", {
                                  children: "보내기 권한 따로 켜기 (항상 승인 후 발송)",
                                }),
                              ],
                            }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            z === "connector" &&
              e.jsxs("div", {
                style: Hl,
                children: [
                  e.jsxs("div", {
                    style: {
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      gap: 8,
                      flexWrap: "wrap",
                    },
                    children: [
                      e.jsxs("div", {
                        children: [
                          e.jsx("h3", {
                            style: { margin: 0, fontSize: 15 },
                            children: "수신 이메일 트리거",
                          }),
                          e.jsx("small", {
                            style: { color: "var(--fg3)" },
                            children: "외부 메일이 들어올 때 적용되는 안전 규칙을 미리 점검해요.",
                          }),
                        ],
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "aria-expanded": W,
                        style: Il(W),
                        onClick: () => {
                          q((ae) => !ae), ie("");
                        },
                        children: W ? "안전 규칙 시뮬레이션 닫기" : "안전 규칙 시뮬레이션 열기",
                      }),
                    ],
                  }),
                  W &&
                    e.jsxs("div", {
                      style: {
                        display: "grid",
                        gap: 8,
                        paddingTop: 6,
                        borderTop: "1px solid var(--line)",
                      },
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "보낸 사람" }),
                            e.jsx(NaraControls.Input, {
                              ref: u,
                              type: "text",
                              style: Ms,
                              value: oe,
                              onChange: (ae) => J(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "받는 사람" }),
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ms,
                              value: se,
                              onChange: (ae) => X(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "제목" }),
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ms,
                              value: F,
                              onChange: (ae) => de(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "본문" }),
                            e.jsx(NaraControls.Multiline, {
                              rows: 3,
                              style: { ...Ms, resize: "vertical" },
                              value: B,
                              onChange: (ae) => Y(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsx("div", {
                          className: "bar",
                          style: { display: "flex", flexWrap: "wrap", gap: 8 },
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            disabled: Q,
                            onClick: Xn,
                            children: Q ? "검증 중…" : "안전 규칙 검증 실행",
                          }),
                        }),
                        ne && e.jsx("div", { role: "alert", style: Gi("error"), children: ne }),
                        ce &&
                          e.jsxs("div", {
                            role: "status",
                            style: Hl,
                            children: [
                              e.jsxs("div", {
                                className: "pair",
                                style: { display: "flex", justifyContent: "space-between", gap: 8 },
                                children: [
                                  e.jsx("span", { children: "taint" }),
                                  e.jsx("b", { children: ce.taint }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                style: { display: "flex", justifyContent: "space-between", gap: 8 },
                                children: [
                                  e.jsx("span", { children: "authorityCeiling" }),
                                  e.jsx("b", { children: ce.authorityCeiling }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                style: { display: "flex", justifyContent: "space-between", gap: 8 },
                                children: [
                                  e.jsx("span", { children: "canApprove" }),
                                  e.jsx("b", { children: String(ce.canApprove) }),
                                ],
                              }),
                              e.jsxs("div", {
                                className: "pair",
                                style: { display: "flex", justifyContent: "space-between", gap: 8 },
                                children: [
                                  e.jsx("span", { children: "canSendOutbound" }),
                                  e.jsx("b", { children: String(ce.canSendOutbound) }),
                                ],
                              }),
                            ],
                          }),
                      ],
                    }),
                ],
              }),
          ],
        }),
      h === "wizard" &&
        e.jsxs("section", {
          className: "unit",
          style: Yh,
          children: [
            e.jsxs("div", {
              style: {
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 8,
                flexWrap: "wrap",
              },
              children: [
                e.jsx("h3", {
                  style: { margin: 0, fontSize: 16 },
                  children: "새 채널·메일 연결 마법사",
                }),
                !En.oauth && e.jsxs("span", { style: rd, children: [re, " / 3단계"] }),
                En.oauth && e.jsx("span", { style: rd, children: "브라우저 인증" }),
              ],
            }),
            gt && e.jsx("div", { role: "alert", style: Gi("error"), children: gt }),
            e.jsxs(NaraControls.Label, {
              style: ws,
              children: [
                e.jsx("span", { children: "채널 종류" }),
                e.jsx(NaraControls.Select, {
                  style: Ms,
                  value: E,
                  onChange: (ae) => yi(ae.target.value),
                  children: jp.map((ae) =>
                    e.jsx(NaraControls.Option, { value: ae.id, children: ae.label }, ae.id),
                  ),
                }),
              ],
            }),
            !En.oauth &&
              e.jsxs("div", {
                style: Hl,
                children: [
                  re === 1 &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "표시 이름" }),
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ms,
                              placeholder: "예: 팀 알림 채널",
                              value: Be,
                              onChange: (ae) => Ke(ae.target.value),
                            }),
                          ],
                        }),
                        E === "imap" &&
                          e.jsxs(NaraControls.Label, {
                            style: ws,
                            children: [
                              e.jsx("span", { children: "이메일 주소" }),
                              e.jsx(NaraControls.Input, {
                                type: "email",
                                style: Ms,
                                placeholder: "you@example.com",
                                value: Xe,
                                onChange: (ae) => Ge(ae.target.value),
                              }),
                            ],
                          }),
                        E === "slack" &&
                          e.jsxs(e.Fragment, {
                            children: [
                              e.jsxs(NaraControls.Label, {
                                style: ws,
                                children: [
                                  e.jsx("span", { children: "App Token" }),
                                  e.jsx(NaraControls.Input, {
                                    type: "password",
                                    style: Ms,
                                    placeholder: "xapp-...",
                                    value: De,
                                    onChange: (ae) => Re(ae.target.value),
                                  }),
                                ],
                              }),
                              e.jsxs(NaraControls.Label, {
                                style: ws,
                                children: [
                                  e.jsx("span", { children: "Bot Token" }),
                                  e.jsx(NaraControls.Input, {
                                    type: "password",
                                    style: Ms,
                                    placeholder: "xoxb-...",
                                    value: Le,
                                    onChange: (ae) => bt(ae.target.value),
                                  }),
                                ],
                              }),
                            ],
                          }),
                        (E === "telegram" || E === "discord") &&
                          e.jsxs(NaraControls.Label, {
                            style: ws,
                            children: [
                              e.jsx("span", { children: "Bot Token" }),
                              e.jsx(NaraControls.Input, {
                                type: "password",
                                style: Ms,
                                placeholder: "토큰 입력",
                                value: Pe,
                                onChange: (ae) => jt(ae.target.value),
                              }),
                            ],
                          }),
                        E === "imap" &&
                          e.jsxs(NaraControls.Label, {
                            style: ws,
                            children: [
                              e.jsx("span", { children: "앱 비밀번호" }),
                              e.jsx(NaraControls.Input, {
                                type: "password",
                                style: Ms,
                                placeholder: "앱 비밀번호 입력",
                                value: He,
                                onChange: (ae) => Ee(ae.target.value),
                              }),
                            ],
                          }),
                        e.jsx("div", {
                          className: "bar",
                          style: { display: "flex", justifyContent: "flex-end", gap: 8 },
                          children: e.jsx(NaraControls.Button, {
                            type: "button",
                            className: "primary",
                            onClick: () => pe(2),
                            children: "다음",
                          }),
                        }),
                      ],
                    }),
                  re === 2 &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs(NaraControls.Label, {
                          style: ic,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: tt,
                              onChange: (ae) => it(ae.target.checked),
                            }),
                            e.jsx("span", { children: "외부 전송 허용" }),
                          ],
                        }),
                        e.jsx("small", {
                          style: { color: "var(--fg3)" },
                          children:
                            "2단계 외부 전송 체크는 저장 요청에 쓰이지 않고 안내 기준으로만 유지돼요.",
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "허용 발신자" }),
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ms,
                              placeholder: "boss@example.com, ops@example.com",
                              value: ft,
                              onChange: (ae) => At(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ic,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: lt,
                              onChange: (ae) => Me(ae.target.checked),
                            }),
                            e.jsx("span", { children: "보안 및 외부 전송 정책을 확인했어요" }),
                          ],
                        }),
                        e.jsxs("div", {
                          className: "bar",
                          style: {
                            display: "flex",
                            justifyContent: "space-between",
                            flexWrap: "wrap",
                            gap: 8,
                          },
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: Il(),
                              onClick: () => pe(1),
                              children: "이전",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              disabled: !lt,
                              onClick: () => pe(3),
                              children: "다음",
                            }),
                          ],
                        }),
                      ],
                    }),
                  re === 3 &&
                    e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs("div", {
                          style: Hl,
                          children: [
                            e.jsxs("div", {
                              className: "pair",
                              style: { display: "flex", justifyContent: "space-between", gap: 8 },
                              children: [
                                e.jsx("span", { children: "종류" }),
                                e.jsx("b", { children: En.label }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              style: { display: "flex", justifyContent: "space-between", gap: 8 },
                              children: [
                                e.jsx("span", { children: "표시 이름" }),
                                e.jsx("b", { children: Be.trim() || `${En.label} 연결` }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              style: { display: "flex", justifyContent: "space-between", gap: 8 },
                              children: [
                                e.jsx("span", { children: "허용 발신자" }),
                                e.jsx("b", { children: ft.trim() || "없음" }),
                              ],
                            }),
                            e.jsxs("div", {
                              className: "pair",
                              style: { display: "flex", justifyContent: "space-between", gap: 8 },
                              children: [
                                e.jsx("span", { children: "저장 요청 외부 전송 플래그" }),
                                e.jsx("b", { children: "미포함 (2단계 전용)" }),
                              ],
                            }),
                          ],
                        }),
                        ze &&
                          e.jsx("div", {
                            role: ze.tone === "error" ? "alert" : "status",
                            style: Gi(ze.tone),
                            children: ze.text,
                          }),
                        me &&
                          e.jsxs("small", {
                            style: { color: "var(--fg3)" },
                            children: ["저장 기록: ", me.kind, " · ", me.label],
                          }),
                        e.jsxs("div", {
                          className: "bar",
                          style: {
                            display: "flex",
                            justifyContent: "space-between",
                            flexWrap: "wrap",
                            gap: 8,
                          },
                          children: [
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              style: Il(),
                              onClick: () => pe(2),
                              children: "이전",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              disabled: Dt,
                              onClick: os,
                              children: Dt ? "확인 중…" : "연결 확인 및 저장",
                            }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
            En.oauth &&
              e.jsxs("div", {
                style: Hl,
                children: [
                  e.jsxs("div", {
                    className: "bar",
                    style: { display: "flex", alignItems: "center", flexWrap: "wrap", gap: 8 },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        style: Il(),
                        onClick: () => c.current && c.current.click(),
                        children: "credentials.json 불러오기",
                      }),
                      e.jsx(NaraControls.Input, {
                        ref: c,
                        type: "file",
                        accept: ".json,application/json",
                        "aria-label": "credentials.json 파일",
                        style: { display: "none" },
                        onChange: fl,
                      }),
                      kt && e.jsxs("span", { style: rd, children: [kt, " 불러옴"] }),
                    ],
                  }),
                  ot &&
                    e.jsx("div", {
                      role: ot.tone === "error" ? "alert" : "status",
                      style: Gi(ot.tone),
                      children: ot.text,
                    }),
                  e.jsxs("div", {
                    className: "bar",
                    style: { display: "flex", flexWrap: "wrap", gap: 8 },
                    children: [
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        className: "primary",
                        disabled: ct || y,
                        onClick: ls,
                        children: ct && !cs ? "브라우저 여는 중…" : yl,
                      }),
                      e.jsx(NaraControls.Button, {
                        type: "button",
                        "aria-expanded": at,
                        style: Il(at),
                        onClick: () => It((ae) => !ae),
                        children: "고급 / 수동 설정",
                      }),
                    ],
                  }),
                  ts &&
                    e.jsx("div", {
                      role: ts.tone === "error" ? "alert" : "status",
                      style: Gi(ts.tone),
                      children: ts.text,
                    }),
                  cs &&
                    e.jsxs("div", {
                      style: Hl,
                      children: [
                        e.jsx("b", { children: "새 탭 인증 대기 안내" }),
                        e.jsxs("small", {
                          style: { color: "var(--fg3)" },
                          children: [
                            "새 탭에서 ",
                            En.label,
                            " 로그인을 진행 중이에요.",
                            yn && ` (인증 시작 외부 전송: ${yn.allowSend ? "허용" : "비허용"})`,
                          ],
                        }),
                        pt === "paste"
                          ? e.jsxs(e.Fragment, {
                              children: [
                                e.jsxs(NaraControls.Label, {
                                  style: ws,
                                  children: [
                                    e.jsx("span", { children: "인증 코드" }),
                                    e.jsx(NaraControls.Input, {
                                      type: "text",
                                      style: Ms,
                                      placeholder: "브라우저에서 복사한 코드",
                                      value: Ds,
                                      onChange: (ae) => Vs(ae.target.value),
                                    }),
                                  ],
                                }),
                                e.jsx("div", {
                                  className: "bar",
                                  style: { display: "flex", gap: 8 },
                                  children: e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    disabled: !Ds.trim() || ct,
                                    onClick: vn,
                                    children: ct ? "확인 중…" : "인증 완료",
                                  }),
                                }),
                              ],
                            })
                          : e.jsx("small", {
                              style: { color: "var(--fg3)" },
                              children:
                                "자동 방식에서는 인증 코드 입력 칸이 아래 고급 설정 패널에 표시돼요.",
                            }),
                      ],
                    }),
                  at &&
                    e.jsxs("div", {
                      style: Hl,
                      children: [
                        e.jsxs("div", {
                          className: "bar",
                          style: {
                            display: "flex",
                            alignItems: "center",
                            flexWrap: "wrap",
                            gap: 6,
                          },
                          children: [
                            e.jsx("small", {
                              style: { color: "var(--fg3)" },
                              children: "인증 방식",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "aria-pressed": pt === "auto",
                              style: Il(pt === "auto"),
                              onClick: () => St("auto"),
                              children: "자동",
                            }),
                            e.jsx(NaraControls.Button, {
                              type: "button",
                              "aria-pressed": pt === "paste",
                              style: Il(pt === "paste"),
                              onClick: () => St("paste"),
                              children: "붙여넣기",
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "표시 이름 (선택)" }),
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ms,
                              value: Be,
                              onChange: (ae) => Ke(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "이메일 주소 (선택)" }),
                            e.jsx(NaraControls.Input, {
                              type: "email",
                              style: Ms,
                              value: Xe,
                              onChange: (ae) => Ge(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "Client ID" }),
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ms,
                              placeholder: "4자 이상 입력",
                              value: Ie,
                              onChange: (ae) => Ce(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "Client Secret" }),
                            e.jsx(NaraControls.Input, {
                              type: "password",
                              style: Ms,
                              value: Je,
                              onChange: (ae) => be(ae.target.value),
                            }),
                          ],
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ic,
                          children: [
                            e.jsx(NaraControls.Input, {
                              type: "checkbox",
                              checked: Et,
                              onChange: (ae) => Ze(ae.target.checked),
                            }),
                            e.jsx("span", { children: "외부 전송 허용" }),
                          ],
                        }),
                        e.jsx("small", {
                          style: { color: "var(--fg3)" },
                          children: "고급 패널의 외부 전송 체크는 인증 시작 요청에 포함돼요.",
                        }),
                        e.jsxs(NaraControls.Label, {
                          style: ws,
                          children: [
                            e.jsx("span", { children: "허용 발신자" }),
                            e.jsx(NaraControls.Input, {
                              type: "text",
                              style: Ms,
                              value: ft,
                              onChange: (ae) => At(ae.target.value),
                            }),
                          ],
                        }),
                        cs &&
                          pt === "auto" &&
                          e.jsxs(NaraControls.Label, {
                            style: ws,
                            children: [
                              e.jsx("span", { children: "인증 코드" }),
                              e.jsx(NaraControls.Input, {
                                type: "text",
                                style: Ms,
                                placeholder: "자동 콜백 코드",
                                value: Ds,
                                onChange: (ae) => Vs(ae.target.value),
                              }),
                            ],
                          }),
                        e.jsxs("div", {
                          style: {
                            display: "grid",
                            gap: 8,
                            paddingTop: 8,
                            borderTop: "1px solid var(--line)",
                          },
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: ws,
                              children: [
                                e.jsx("span", { children: "수동 토큰" }),
                                e.jsx(NaraControls.Input, {
                                  type: "password",
                                  style: Ms,
                                  placeholder: "토큰 직접 입력",
                                  value: Ft,
                                  onChange: (ae) => _t(ae.target.value),
                                }),
                              ],
                            }),
                            e.jsx("div", {
                              className: "bar",
                              style: { display: "flex", flexWrap: "wrap", gap: 8 },
                              children: e.jsx(NaraControls.Button, {
                                type: "button",
                                disabled: !Ft.trim() || ct || y,
                                style: Il(),
                                onClick: Ll,
                                children: "직접 연결",
                              }),
                            }),
                            es &&
                              e.jsx("div", {
                                role: es.tone === "error" ? "alert" : "status",
                                style: Gi(es.tone),
                                children: es.text,
                              }),
                          ],
                        }),
                      ],
                    }),
                ],
              }),
          ],
        }),
      h === "ticket" &&
        e.jsxs("section", {
          className: "unit",
          style: Yh,
          children: [
            e.jsxs("div", {
              style: { display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" },
              children: [
                e.jsx(pp, { index: 2, alt: "승인 봇" }),
                e.jsx("h3", {
                  style: { margin: 0, fontSize: 16 },
                  children: "외부 수신 · 전송 승인표",
                }),
              ],
            }),
            e.jsxs("div", {
              className: "bar",
              style: { display: "flex", flexWrap: "wrap", gap: 6 },
              children: [
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: Il(fs === "pairing"),
                  onClick: () => wn("pairing"),
                  children: "페어링",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: Il(fs === "ticket"),
                  onClick: () => wn("ticket"),
                  children: "승인표",
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  style: Il(fs === "inbound"),
                  onClick: () => wn("inbound"),
                  children: "수신 확인",
                }),
              ],
            }),
            fs === "pairing" &&
              e.jsxs("div", {
                style: Hl,
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "제공자" }),
                      e.jsx(NaraControls.Select, {
                        style: Ms,
                        value: Ks,
                        onChange: (ae) => ys(ae.target.value),
                        children: jM.map((ae) => e.jsx(NaraControls.Option, { value: ae, children: ae }, ae)),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "발신자 ID" }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        style: Ms,
                        placeholder: "예: tg-1024",
                        value: Ls,
                        onChange: (ae) => jn(ae.target.value),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "표시 이름" }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        style: Ms,
                        placeholder: "예: 김 팀장",
                        value: Qt,
                        onChange: (ae) => Ue(ae.target.value),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "요청 메모" }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        style: Ms,
                        placeholder: "선택 메모",
                        value: ht,
                        onChange: (ae) => Gt(ae.target.value),
                      }),
                    ],
                  }),
                  e.jsx("div", {
                    className: "bar",
                    role: "group",
                    "aria-label": "허용 범위",
                    style: { display: "flex", flexWrap: "wrap", gap: 6 },
                    children: vy.map((ae) =>
                      e.jsx(
                        NaraControls.Button,
                        {
                          type: "button",
                          "aria-pressed": Ot[ae],
                          style: Il(Ot[ae]),
                          onClick: () => Pa(ae),
                          children: ae,
                        },
                        ae,
                      ),
                    ),
                  }),
                  Mn &&
                    e.jsx("div", {
                      role: Mn.tone === "error" ? "alert" : "status",
                      style: Gi(Mn.tone),
                      children: Mn.text,
                    }),
                  e.jsx("div", {
                    className: "bar",
                    style: { display: "flex", flexWrap: "wrap", gap: 8 },
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: la,
                      children: "Create Pairing Request",
                    }),
                  }),
                ],
              }),
            fs === "ticket" &&
              e.jsxs("div", {
                style: Hl,
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "발신자" }),
                      e.jsx(NaraControls.Select, {
                        style: Ms,
                        value: xs.length ? en || xs[0].id : "",
                        onChange: (ae) => Rs(ae.target.value),
                        children:
                          xs.length === 0
                            ? e.jsx(NaraControls.Option, { value: "", children: "No active paired senders" })
                            : xs.map((ae) =>
                                e.jsxs(
                                  NaraControls.Option,
                                  {
                                    value: ae.id,
                                    children: [
                                      ae.displayName,
                                      " (",
                                      ae.provider,
                                      " · ",
                                      ae.id,
                                      ")",
                                    ],
                                  },
                                  ae.id,
                                ),
                              ),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "작업" }),
                      e.jsxs(NaraControls.Select, {
                        style: Ms,
                        value: nn,
                        onChange: (ae) => tn(ae.target.value),
                        children: [
                          e.jsx(NaraControls.Option, { value: "approve", children: "approve" }),
                          e.jsx(NaraControls.Option, { value: "decide", children: "decide" }),
                        ],
                      }),
                    ],
                  }),
                  nn === "decide"
                    ? e.jsxs(NaraControls.Label, {
                        style: ws,
                        children: [
                          e.jsx("span", { children: "Choice Index" }),
                          e.jsx(NaraControls.Input, {
                            type: "number",
                            style: Ms,
                            value: Ws,
                            onChange: (ae) => ln(ae.target.value),
                          }),
                        ],
                      })
                    : e.jsx("p", {
                        style: { margin: 0, fontSize: 13, color: "var(--fg3)" },
                        children: "approve 작업은 외부 채널에서 단 한 번 승인 응답을 받아요.",
                      }),
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "대상 ID" }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        style: Ms,
                        value: je,
                        onChange: (ae) => ge(ae.target.value),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "Action Key" }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        style: Ms,
                        value: zt,
                        onChange: (ae) => Cs(ae.target.value),
                      }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "요청 요약" }),
                      e.jsx(NaraControls.Input, {
                        type: "text",
                        style: Ms,
                        value: js,
                        onChange: (ae) => an(ae.target.value),
                      }),
                    ],
                  }),
                  Rt &&
                    e.jsx("div", {
                      role: Rt.tone === "error" ? "alert" : "status",
                      style: Gi(Rt.tone),
                      children: Rt.text,
                    }),
                  e.jsx("div", {
                    className: "bar",
                    style: { display: "flex", flexWrap: "wrap", gap: 8 },
                    children: e.jsx(NaraControls.Button, {
                      type: "button",
                      className: "primary",
                      onClick: ia,
                      children: "Issue ActionTicket",
                    }),
                  }),
                  e.jsxs("div", {
                    style: {
                      display: "grid",
                      gap: 8,
                      paddingTop: 6,
                      borderTop: "1px solid var(--line)",
                    },
                    children: [
                      e.jsxs("div", {
                        className: "bar",
                        style: { display: "flex", flexWrap: "wrap", gap: 12 },
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: ic,
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: cl,
                                onChange: (ae) => An(ae.target.checked),
                              }),
                              e.jsx("span", { children: "가짜 수신기·전송 계층" }),
                            ],
                          }),
                          e.jsxs(NaraControls.Label, {
                            style: ic,
                            children: [
                              e.jsx(NaraControls.Input, {
                                type: "checkbox",
                                checked: tl,
                                onChange: (ae) => gi(ae.target.checked),
                              }),
                              e.jsx("span", { children: "가상 자격 증명" }),
                            ],
                          }),
                        ],
                      }),
                      (!cl || !tl) &&
                        e.jsx("small", {
                          style: { color: "var(--amb)" },
                          children:
                            "가짜 수신기·전송 계층과 가상 자격 증명이 모두 준비되기 전에는 카드 전송이 차단돼요.",
                        }),
                      Fs.map((ae) =>
                        e.jsxs(
                          "div",
                          {
                            style: Hl,
                            children: [
                              e.jsxs("div", {
                                className: "pair",
                                style: {
                                  display: "flex",
                                  justifyContent: "space-between",
                                  gap: 8,
                                  flexWrap: "wrap",
                                },
                                children: [
                                  e.jsxs("b", { children: [ae.id, " · ", ae.summary] }),
                                  e.jsx("span", {
                                    style: rd,
                                    children:
                                      ae.status === "revoked"
                                        ? "취소됨"
                                        : ae.delivered
                                          ? "전송됨"
                                          : "대기",
                                  }),
                                ],
                              }),
                              e.jsxs("small", {
                                style: { color: "var(--fg3)" },
                                children: [ae.provider, " · ", ae.action, " · ", ae.targetId],
                              }),
                              e.jsxs("div", {
                                className: "bar",
                                style: { display: "flex", flexWrap: "wrap", gap: 8 },
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    disabled: !cl || !tl || ae.status === "revoked" || ps === ae.id,
                                    style: Il(),
                                    onClick: () => ka(ae),
                                    children: `Deliver Card to ${ae.provider || xt}`,
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    disabled: ae.status === "revoked" || ps === ae.id,
                                    style: Il(),
                                    onClick: () => Na(ae),
                                    children: "Revoke Ticket",
                                  }),
                                ],
                              }),
                            ],
                          },
                          ae.id,
                        ),
                      ),
                    ],
                  }),
                ],
              }),
            fs === "inbound" &&
              e.jsxs("div", {
                style: Hl,
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: ws,
                    children: [
                      e.jsx("span", { children: "수신 채널" }),
                      e.jsxs(NaraControls.Select, {
                        style: Ms,
                        value: ke,
                        onChange: (ae) => {
                          rt(ae.target.value), Ln(null);
                        },
                        children: [
                          e.jsx(NaraControls.Option, { value: "Telegram", children: "Telegram" }),
                          e.jsx(NaraControls.Option, { value: "Slack", children: "Slack" }),
                          e.jsx(NaraControls.Option, { value: "이메일", children: "이메일" }),
                        ],
                      }),
                    ],
                  }),
                  ke === "이메일"
                    ? e.jsx("div", {
                        className: "bar",
                        style: { display: "flex", flexWrap: "wrap", gap: 8 },
                        children: e.jsx(NaraControls.Button, {
                          type: "button",
                          className: "primary",
                          onClick: Qn,
                          children: "이메일 미리보기 열기",
                        }),
                      })
                    : e.jsxs(e.Fragment, {
                        children: [
                          e.jsxs(NaraControls.Label, {
                            style: ws,
                            children: [
                              e.jsx("span", { children: "테스트 메시지" }),
                              e.jsx(NaraControls.Input, {
                                type: "text",
                                style: Ms,
                                disabled: Bl,
                                placeholder: "허용 여부를 확인할 문구",
                                value: Pt,
                                onChange: (ae) => {
                                  sl(ae.target.value), Ln(null);
                                },
                              }),
                            ],
                          }),
                          e.jsx("div", {
                            className: "bar",
                            style: { display: "flex", flexWrap: "wrap", gap: 8 },
                            children: e.jsx(NaraControls.Button, {
                              type: "button",
                              className: "primary",
                              disabled: !Pt.trim() || Bl,
                              onClick: Qi,
                              children: Bl ? "확인 중…" : "허용 여부 확인",
                            }),
                          }),
                          Us &&
                            e.jsx("div", {
                              role: Us.tone === "error" ? "alert" : "status",
                              style: Gi(Us.tone),
                              children: Us.text,
                            }),
                        ],
                      }),
                ],
              }),
          ],
        }),
      h === "routing" &&
        e.jsxs("section", {
          className: "unit",
          style: Yh,
          children: [
            e.jsxs("div", {
              style: {
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 8,
                flexWrap: "wrap",
              },
              children: [
                e.jsxs("div", {
                  style: { display: "flex", alignItems: "center", gap: 8 },
                  children: [
                    e.jsx(pp, { index: 15, alt: "보리" }),
                    e.jsx("h3", { style: { margin: 0, fontSize: 16 }, children: "봇 설정 · 보리" }),
                  ],
                }),
                e.jsx(NaraControls.Button, {
                  type: "button",
                  "aria-expanded": Dn,
                  style: Il(Dn),
                  onClick: K,
                  children: "프로바이더 바인딩과 라우트 단계",
                }),
              ],
            }),
            Dn &&
              e.jsx("div", {
                style: { display: "grid", gap: 12 },
                children: Jn
                  ? e.jsx("div", {
                      role: "status",
                      style: Gi("info"),
                      children: "바인딩 목록을 불러오는 중…",
                    })
                  : e.jsxs(e.Fragment, {
                      children: [
                        e.jsxs("div", {
                          style: Tt.error ? Gi("error") : Hl,
                          role: Tt.error ? "alert" : "status",
                          children: [
                            e.jsxs("div", {
                              className: "pair",
                              style: {
                                display: "flex",
                                justifyContent: "space-between",
                                gap: 8,
                                flexWrap: "wrap",
                              },
                              children: [
                                e.jsx("b", { children: "지금 답하는 모델" }),
                                e.jsx("span", { children: Tt.model }),
                              ],
                            }),
                            e.jsx("small", {
                              style: { color: Tt.error ? "var(--red)" : "var(--fg3)" },
                              children: Tt.reason,
                            }),
                            Js &&
                              e.jsx("div", {
                                className: "bar",
                                style: { display: "flex", gap: 8 },
                                children: e.jsx(NaraControls.Button, {
                                  type: "button",
                                  style: Il(),
                                  onClick: () => Zn(""),
                                  children: "봇에 고른 모델 비우기",
                                }),
                              }),
                          ],
                        }),
                        e.jsxs("div", {
                          style: Hl,
                          children: [
                            e.jsx("b", { style: { fontSize: 13 }, children: "기존 바인딩" }),
                            rn.map((ae) => {
                              const Nt = !Js.trim() && Zs === ae.id;
                              return e.jsxs(
                                "div",
                                {
                                  role: "group",
                                  "aria-label": ae.id,
                                  style: { ...Hl, gap: 6 },
                                  children: [
                                    e.jsxs("div", {
                                      style: {
                                        display: "flex",
                                        justifyContent: "space-between",
                                        alignItems: "center",
                                        gap: 8,
                                        flexWrap: "wrap",
                                      },
                                      children: [
                                        e.jsxs(NaraControls.Button, {
                                          type: "button",
                                          style: {
                                            border: "none",
                                            background: "transparent",
                                            padding: 0,
                                            color: "var(--fg)",
                                            fontWeight: 600,
                                            fontSize: 13,
                                            textAlign: "left",
                                            cursor: "pointer",
                                          },
                                          onClick: () => Ae(ae),
                                          children: [ae.id, " · ", ae.model],
                                        }),
                                        e.jsxs("div", {
                                          style: {
                                            display: "flex",
                                            alignItems: "center",
                                            gap: 6,
                                            flexWrap: "wrap",
                                          },
                                          children: [
                                            e.jsx("span", { style: rd, children: ae.harness }),
                                            Nt
                                              ? e.jsx("span", { style: rd, children: "사용 중" })
                                              : e.jsx(NaraControls.Button, {
                                                  type: "button",
                                                  disabled: Ki,
                                                  style: Il(),
                                                  onClick: () => is(ae),
                                                  children: "이 바인딩으로 답하기",
                                                }),
                                          ],
                                        }),
                                      ],
                                    }),
                                    Ml[ae.id] &&
                                      e.jsx("div", {
                                        role: "alert",
                                        style: Gi("error"),
                                        children: Ml[ae.id],
                                      }),
                                  ],
                                },
                                ae.id,
                              );
                            }),
                          ],
                        }),
                        wl && e.jsx("div", { role: "status", style: Gi("warn"), children: wl }),
                        e.jsxs("div", {
                          style: Hl,
                          children: [
                            e.jsxs(NaraControls.Label, {
                              style: ws,
                              children: [
                                e.jsx("span", { children: "바인딩 ID" }),
                                e.jsx(NaraControls.Input, {
                                  type: "text",
                                  style: Ms,
                                  placeholder: "예: my-bot-openai",
                                  value: Un,
                                  onChange: (ae) => qs(ae.target.value),
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: ws,
                              children: [
                                e.jsx("span", { children: "모델" }),
                                e.jsx(NaraControls.Input, {
                                  type: "text",
                                  style: Ms,
                                  placeholder: "예: gpt-4o-mini",
                                  value: Xt,
                                  onChange: (ae) => Xs(ae.target.value),
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: ws,
                              children: [
                                e.jsx("span", { children: "하네스" }),
                                e.jsx(NaraControls.Select, {
                                  style: Ms,
                                  value: Sl,
                                  onChange: (ae) => vt(ae.target.value),
                                  children: hm.map((ae) =>
                                    e.jsx(NaraControls.Option, { value: ae.id, children: ae.label }, ae.id),
                                  ),
                                }),
                              ],
                            }),
                            e.jsxs(NaraControls.Label, {
                              style: ws,
                              children: [
                                e.jsx("span", { children: "인증 방식" }),
                                e.jsxs(NaraControls.Select, {
                                  style: Ms,
                                  value: Qs,
                                  onChange: (ae) => {
                                    const Nt = ae.target.value;
                                    Gn(Nt), Nt !== "vault_ref" && Nl("");
                                  },
                                  children: [
                                    !ml.isHttp &&
                                      e.jsx(NaraControls.Option, {
                                        value: "host_cli_login",
                                        children: "host_cli_login",
                                      }),
                                    e.jsx(NaraControls.Option, { value: "api_key", children: "api_key" }),
                                    e.jsx(NaraControls.Option, { value: "vault_ref", children: "vault_ref" }),
                                  ],
                                }),
                              ],
                            }),
                            ml.isMedia &&
                              e.jsxs(NaraControls.Label, {
                                style: ws,
                                children: [
                                  e.jsx("span", { children: "어댑터" }),
                                  e.jsx(NaraControls.Input, {
                                    type: "text",
                                    style: Ms,
                                    placeholder: "예: image-rest-v1",
                                    value: $,
                                    onChange: (ae) => Ye(ae.target.value),
                                  }),
                                ],
                              }),
                            ml.supportsEndpoint &&
                              e.jsxs(NaraControls.Label, {
                                style: ws,
                                children: [
                                  e.jsx("span", { children: "엔드포인트" }),
                                  e.jsx(NaraControls.Input, {
                                    type: "text",
                                    style: Ms,
                                    placeholder: "https://api.example.test/v1",
                                    value: jl,
                                    onChange: (ae) => kl(ae.target.value),
                                  }),
                                ],
                              }),
                            Qs === "vault_ref" &&
                              e.jsxs(NaraControls.Label, {
                                style: ws,
                                children: [
                                  e.jsx("span", { children: "보관함 참조" }),
                                  e.jsx(NaraControls.Input, {
                                    type: "text",
                                    style: Ms,
                                    placeholder: "vault://test/ref-name",
                                    value: $l,
                                    onChange: (ae) => Nl(ae.target.value),
                                  }),
                                ],
                              }),
                            ks &&
                              e.jsx("div", {
                                role: ks.tone === "error" ? "alert" : "status",
                                style: Gi(ks.tone),
                                children: ks.text,
                              }),
                            e.jsxs("div", {
                              className: "bar",
                              style: { display: "flex", flexWrap: "wrap", gap: 8 },
                              children: [
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  disabled: Ki,
                                  onClick: Vi,
                                  children: yt ? "저장 중…" : "바인딩 저장",
                                }),
                                G &&
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    disabled: Ki,
                                    style: Il(),
                                    onClick: ur,
                                    children: "이 봇 전용 복사본 만들기",
                                  }),
                              ],
                            }),
                          ],
                        }),
                        gl &&
                          e.jsxs(NaraControls.DialogPanel, {
                            role: "dialog",
                            "aria-label": "바인딩으로 답하기 확인",
                            style: { ...Hl, border: "1px solid var(--fg)" },
                            children: [
                              e.jsx("b", { children: "바인딩으로 답하기 확인" }),
                              e.jsxs("p", {
                                style: { margin: 0, fontSize: 13 },
                                children: [gl.beforeModel, " → ", gl.afterModel],
                              }),
                              gl.clearsPinned &&
                                e.jsxs("small", {
                                  style: { color: "var(--amb)" },
                                  children: [
                                    "확인하면 이 봇에 직접 고른 모델을 지우고 ",
                                    gl.binding.id,
                                    " 바인딩을 붙여요.",
                                  ],
                                }),
                              e.jsxs("div", {
                                className: "bar",
                                style: { display: "flex", justifyContent: "flex-end", gap: 8 },
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    style: Il(),
                                    onClick: () => nl(null),
                                    children: "취소",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    onClick: aa,
                                    children: "확인",
                                  }),
                                ],
                              }),
                            ],
                          }),
                        _l &&
                          e.jsxs(NaraControls.DialogPanel, {
                            role: "dialog",
                            "aria-label": "바꾸면 답하는 모델이 바뀌는 봇 확인",
                            style: { ...Hl, border: "1px solid var(--amb)" },
                            children: [
                              e.jsx("b", { children: "바꾸면 답하는 모델이 바뀌는 봇이 있어요" }),
                              e.jsxs("p", {
                                style: { margin: 0, fontSize: 13 },
                                children: [
                                  "대상 봇: ",
                                  _l.bots.join(", "),
                                  " (",
                                  _l.beforeModel,
                                  " → ",
                                  _l.afterModel,
                                  ")",
                                ],
                              }),
                              e.jsxs("div", {
                                className: "bar",
                                style: { display: "flex", justifyContent: "flex-end", gap: 8 },
                                children: [
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    style: Il(),
                                    onClick: () => Dl(null),
                                    children: "취소",
                                  }),
                                  e.jsx(NaraControls.Button, {
                                    type: "button",
                                    className: "primary",
                                    onClick: () => ki(_l.targetId, "바인딩 저장됨"),
                                    children: "저장 계속",
                                  }),
                                ],
                              }),
                            ],
                          }),
                        e.jsxs("div", {
                          style: Hl,
                          children: [
                            e.jsxs("div", {
                              children: [
                                e.jsx("h3", {
                                  style: { margin: 0, fontSize: 15 },
                                  children: "라우트 단계",
                                }),
                                e.jsx("p", {
                                  style: { margin: "4px 0 0", fontSize: 13, color: "var(--fg3)" },
                                  children: "아직 답변에 쓰이지 않아요.",
                                }),
                              ],
                            }),
                            fi.map((ae, Nt) =>
                              e.jsxs(
                                "div",
                                {
                                  style: Hl,
                                  children: [
                                    e.jsxs("div", {
                                      className: "pair",
                                      style: {
                                        display: "flex",
                                        justifyContent: "space-between",
                                        alignItems: "center",
                                        gap: 8,
                                      },
                                      children: [
                                        e.jsxs("b", { children: [Nt + 1, "단계"] }),
                                        e.jsx(NaraControls.Button, {
                                          type: "button",
                                          style: Il(),
                                          onClick: () =>
                                            qn((qt) => qt.filter(($s) => $s.uid !== ae.uid)),
                                          children: "삭제",
                                        }),
                                      ],
                                    }),
                                    e.jsxs(NaraControls.Label, {
                                      style: ws,
                                      children: [
                                        e.jsx("span", { children: "단계 키" }),
                                        e.jsx(NaraControls.Input, {
                                          type: "text",
                                          style: Ms,
                                          placeholder: "예: draft-text",
                                          value: ae.key,
                                          onChange: (qt) =>
                                            qn(($s) =>
                                              $s.map((on) =>
                                                on.uid === ae.uid
                                                  ? { ...on, key: qt.target.value }
                                                  : on,
                                              ),
                                            ),
                                        }),
                                      ],
                                    }),
                                    e.jsxs(NaraControls.Label, {
                                      style: ws,
                                      children: [
                                        e.jsx("span", { children: "단계 종류" }),
                                        e.jsxs(NaraControls.Select, {
                                          style: Ms,
                                          value: ae.kind,
                                          onChange: (qt) =>
                                            qn(($s) =>
                                              $s.map((on) =>
                                                on.uid === ae.uid
                                                  ? { ...on, kind: qt.target.value }
                                                  : on,
                                              ),
                                            ),
                                          children: [
                                            e.jsx(NaraControls.Option, { value: "text", children: "text" }),
                                            e.jsx(NaraControls.Option, { value: "image", children: "image" }),
                                            e.jsx(NaraControls.Option, { value: "video", children: "video" }),
                                          ],
                                        }),
                                      ],
                                    }),
                                    e.jsxs(NaraControls.Label, {
                                      style: ws,
                                      children: [
                                        e.jsx("span", { children: "단계 바인딩" }),
                                        e.jsxs(NaraControls.Select, {
                                          style: Ms,
                                          value: ae.bindingId,
                                          onChange: (qt) =>
                                            qn(($s) =>
                                              $s.map((on) =>
                                                on.uid === ae.uid
                                                  ? { ...on, bindingId: qt.target.value }
                                                  : on,
                                              ),
                                            ),
                                          children: [
                                            e.jsx(NaraControls.Option, { value: "", children: "선택 안 함" }),
                                            rn.map((qt) =>
                                              e.jsxs(
                                                NaraControls.Option,
                                                {
                                                  value: qt.id,
                                                  children: [qt.id, " (", qt.harness, ")"],
                                                },
                                                qt.id,
                                              ),
                                            ),
                                          ],
                                        }),
                                      ],
                                    }),
                                  ],
                                },
                                ae.uid,
                              ),
                            ),
                            ri &&
                              e.jsx("div", {
                                role: ri.tone === "error" ? "alert" : "status",
                                style: Gi(ri.tone),
                                children: ri.text,
                              }),
                            e.jsxs("div", {
                              className: "bar",
                              style: { display: "flex", flexWrap: "wrap", gap: 8 },
                              children: [
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  disabled: ra,
                                  style: Il(),
                                  onClick: te,
                                  children: "단계 추가",
                                }),
                                e.jsx(NaraControls.Button, {
                                  type: "button",
                                  className: "primary",
                                  disabled: ra,
                                  onClick: Ct,
                                  children: pl ? "저장 중…" : "라우트 단계 저장",
                                }),
                              ],
                            }),
                          ],
                        }),
                      ],
                    }),
              }),
          ],
        }),
      e.jsxs("details", {
        style: { ...Hl, fontSize: 12, color: "var(--fg3)" },
        children: [
          e.jsx("summary", {
            style: { cursor: "pointer", color: "var(--fg2)" },
            children: "미리보기 조건",
          }),
          e.jsxs("div", {
            style: { display: "grid", gap: 8, paddingTop: 8 },
            children: [
              e.jsxs(NaraControls.Label, {
                style: ws,
                children: [
                  e.jsx("span", { children: "응답 시나리오" }),
                  e.jsxs(NaraControls.Select, {
                    style: Ms,
                    value: j,
                    onChange: (ae) => p(ae.target.value),
                    children: [
                      e.jsx(NaraControls.Option, { value: "normal", children: "정상 응답" }),
                      e.jsx(NaraControls.Option, { value: "connect_fail", children: "연결 실패" }),
                      e.jsx(NaraControls.Option, { value: "request_error", children: "요청 오류" }),
                    ],
                  }),
                ],
              }),
              e.jsxs("div", {
                className: "bar",
                style: { display: "flex", flexWrap: "wrap", gap: 12 },
                children: [
                  e.jsxs(NaraControls.Label, {
                    style: ic,
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: y,
                        onChange: (ae) => g(ae.target.checked),
                      }),
                      e.jsx("span", { children: "일시 멈춤 상태" }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: ic,
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: S,
                        onChange: (ae) => v(ae.target.checked),
                      }),
                      e.jsx("span", { children: "보기 전용" }),
                    ],
                  }),
                  e.jsxs(NaraControls.Label, {
                    style: ic,
                    children: [
                      e.jsx(NaraControls.Input, {
                        type: "checkbox",
                        checked: k,
                        onChange: (ae) => A(ae.target.checked),
                      }),
                      e.jsx("span", { children: "불러오기 실패" }),
                    ],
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
