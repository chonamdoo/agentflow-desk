function ModelHandoff({ from, to, chain, state, onRetry, onRestore, disabled }) {
  const history = Array.isArray(chain) && chain.length > 0 ? chain : (from ? [from] : []);
  const prev = from || history.at(-1);
  if (!prev || !to || (history.length <= 1 && prev.id === to.id && (prev.badge || "") === (to.badge || "")) || !Object.hasOwn(ModelHandoff.states, state) || state === "ready") return null;
  const h = React.createElement;
  const pending = state === "pending";
  const failed = state === "failed";
  const done = state === "done";
  const icon = failed ? "warn" : "swap";
  const resume = prev.name + " 계속 사용";
  const identity = (entry, suffix, key) => h("span", { key, className: "handoffEntry", title: [entry.provider, entry.badge, entry.name].filter(Boolean).join(" · ") },
    h("span", { className: "handoffIdentity", "aria-hidden": true },
      typeof ProviderLogo === "function" ? h(ProviderLogo, { i: entry.id, n: 17 }) : null,
      entry.badge && h("em", { className: "handoffBadge", "data-badge-kind": entry.badgeKind || "multi" }, entry.badge)),
    h("span", { className: "handoffName" }, entry.name, suffix || ""));
  const renderChain = () => h("span", { className: "handoffChain" },
    h("span", { className: "handoffPrefix" }, "컨텍스트 인계"),
    history.map((entry, idx) => identity(entry, idx < history.length - 1 ? "," : "", "h-" + idx)),
    h("span", { className: "handoffArrow", "aria-hidden": true }, "→"),
    identity(to, "", "target"));
  const title = done
    ? renderChain()
    : pending
      ? h("div", { className: "handoffTitle" }, "다음 답변부터 ", h("strong", null, to.name),
          history.length > 1 && h("div", { className: "handoffSubChain" }, renderChain()))
      : state === "sending"
        ? h("div", { className: "handoffTitle" }, h("strong", null, to.name), "에 대화를 전달하고 있어요",
            h("div", { className: "handoffSubChain" }, renderChain()))
        : h("div", { className: "handoffTitle" }, h("strong", null, to.name), "에 대화를 전달하지 못했어요.");
  const note = pending ? "보낼 때 지금까지 나눈 대화의 요점도 함께 전달해요."
    : failed ? "이전 대화와 작성 중인 글은 그대로 남아 있어요." : "";
  const actions = (pending || failed) && h(InlineActions, {
    kind: failed ? "retryHandoff" : "cancelChange",
    value: prev.name,
    primaryTitle: pending ? resume : undefined,
    secondaryTitle: failed ? resume : undefined,
    onSecondary: onRestore,
    onPrimary: failed ? onRetry : onRestore,
    disabled,
  });
  return h("div", {
    className: "modelHandoff",
    "data-state": state,
    "data-part": "model-handoff",
    "data-chain-count": history.length,
  },
    h("div", { className: "handoffContent" },
      h("svg", { className: "handoffIcon", viewBox: "0 0 24 24", "aria-hidden": true,
        fill: "none", stroke: "currentColor", strokeWidth: 1.7, strokeLinecap: "round", strokeLinejoin: "round" },
        h("path", { d: NaraIcons.paths[icon] })),
      h("div", { className: "handoffCopy", role: failed ? "alert" : "status", "aria-atomic": true,
        title: "이전 모델 · " + history.map(item => [item.provider, item.badge, item.name].filter(Boolean).join(" ")).join(" → ") },
        title, note && h("div", { className: "handoffNote" }, note)),
      pending && actions),
    failed && actions);
}
ModelHandoff.states = { ready: "변경 전", pending: "다음 메시지 대기", sending: "대화 전달 중", done: "전달 완료", failed: "전달 실패" };
