function ModelHandoff({ from, to, state, onRetry, onRestore, disabled }) {
  if (!from || !to || from.id === to.id || !Object.hasOwn(ModelHandoff.states, state) || state === "ready") return null;
  const h = React.createElement;
  const pending = state === "pending";
  const failed = state === "failed";
  const done = state === "done";
  const icon = done ? "ok" : failed ? "warn" : "continueChat";
  const resume = from.name + " 계속 사용";
  const label = {
    pending: ["다음 답변부터 ", to.name, ""],
    sending: ["", to.name, "에 대화를 전달하고 있어요"],
    done: ["대화를 이어받은 모델 · ", to.name, ""],
    failed: ["", to.name, "에 대화를 전달하지 못했어요"],
  }[state];
  const title = h("div", { className: "handoffTitle" },
    label[0], h("strong", null, label[1]), label[2]);
  const note = pending ? "보낼 때 지금까지 나눈 대화의 요점도 함께 전달해요."
    : failed ? "이전 대화와 작성 중인 글은 그대로 남아 있어요." : "";
  const actions = (pending || failed) && h(InlineActions, {
    kind: failed ? "retryWithModel" : "cancelChange",
    value: from.name,
    primaryTitle: pending ? resume : undefined,
    onSecondary: onRestore,
    onPrimary: failed ? onRetry : onRestore,
    disabled,
  });
  return h("div", { className: "modelHandoff", "data-state": state, "data-part": "model-handoff" },
    h("div", { className: "handoffContent" },
      h("svg", { className: "handoffIcon", viewBox: "0 0 24 24", "aria-hidden": true,
        fill: "none", stroke: "currentColor", strokeWidth: 1.7, strokeLinecap: "round", strokeLinejoin: "round" },
        h("path", { d: NaraIcons.paths[icon] })),
      h("div", { className: "handoffCopy", role: failed ? "alert" : "status", "aria-atomic": true,
        title: "이전 모델 · " + from.provider + " " + from.name },
        title, note && h("div", { className: "handoffNote" }, note)),
      pending && actions),
    failed && actions);
}
ModelHandoff.states = { ready: "변경 전", pending: "다음 메시지 대기", sending: "대화 전달 중", done: "전달 완료", failed: "전달 실패" };
