function handoffModel(choice, badge) {
  const accountBadge = badge ?? choice.badge ?? "";
  return {
    id: choice.i,
    name: choice.x,
    provider: providerNames[choice.i] ?? "추가한 프로바이더",
    badge: accountBadge,
    badgeKind: choice.badgeKind || (accountBadge ? "multi" : "single"),
    choice,
  };
}
function conversationModelExample(state) {
  if (NaraAccounts.active()) return { [defaultThreadTitle]: { selected:NaraAccounts.initial().choice } };
  const team=TeamWork.cases[urlParams.get("teamCase")];
  if (team) {
    const i=team.modelIndex;
    return { [defaultThreadTitle]:{selected:{i,x:providerModels[i][0],email:"personal@example.com"}} };
  }
  const modeCase = ModelModes.current();
  if (modeCase) return { [defaultThreadTitle]: { selected: ModelModes.fixture(modeCase) } };
  if (!Object.hasOwn(ModelHandoff.states, state) || state === "ready") return {};
  const first = handoffModel({ i: 2, x: providerModels[2][0], badge: "AN" });
  const second = handoffModel({ i: 1, x: providerModels[1][0], badge: "CL" });
  const origin = { i: 0, x: providerModels[0][0] };
  const selected = { i: 2, x: providerModels[2][0], badge: "AN" };
  const chain = [first, second, handoffModel(origin)];
  const notice = { from: handoffModel(origin), to: handoffModel(selected), chain, state, at: 0 };
  return {
    [defaultThreadTitle]: state === "done"
      ? { selected, chain: [...chain, handoffModel(selected)], records: [notice] }
      : { selected, chain, pending: notice },
  };
}

const pmIllustration = urlParams.has("pmWorkTasks");
function useConversationModels(initialState) {
  const [threads, setThreads] = React.useState(() => conversationModelExample(initialState));
  const [session, setSession] = React.useState({ key:"pm", role:"대표 PM" });
  React.useLayoutEffect(() => {
    if (!pmIllustration) return;
    const switchThread = event => setSession(event.detail);
    document.addEventListener("nara-pm-context",switchThread);
    return () => document.removeEventListener("nara-pm-context",switchThread);
  },[]);
  return (thread) => {
    const pm = pmIllustration && thread === defaultThreadTitle;
    if (pm) thread = "pm/" + session.key;
    const current = threads[thread] ?? (pm ? {selected:{i:1,x:providerModels[1][0],email:"personal@example.com"}} : {});
    const { selected, pending, records = [], chain = [] } = current;
    const update = (value) => setThreads((all) => ({ ...all, [thread]: value }));
    const switching = pending?.state === "sending";
    const sameEntry = (a, b) => a && b && a.id === b.id && (a.badge || "") === (b.badge || "");
    const choose = (next, previous, at) => {
      if (switching) return;
      const from = pending?.from ?? handoffModel(previous);
      const to = handoffModel(next);
      const sameModel = sameEntry(from, to);
      const baseChain = chain.length
        ? (sameEntry(chain[chain.length - 1], from) ? chain : [...chain, from])
        : [from];
      const nextChain = pending?.chain ?? baseChain;
      update({
        selected: next,
        records,
        chain,
        pending: !sameModel && (thread !== "새 대화" || at > 0)
          ? { from, to, chain: nextChain, at, state: "pending" }
          : null,
      });
    };
    const focusInput = () => requestAnimationFrame(() => document.querySelector('[data-part="input"] textarea')?.focus());
    const restore = () => {
      update({ selected: pending.from.choice, records, chain });
      focusInput();
    };
    const retry = () => {
      update({ ...current, pending: { ...pending, state: "pending" } });
      focusInput();
    };
    const send = () => {
      if (!pending) return;
      const nextChain = [...(pending.chain || [pending.from]), pending.to];
      update({ selected, chain: nextChain, records: [...records, { ...pending, state: "done" }] });
    };
    const set = (value) => update({ selected: value, records, chain });
    const busy = switching || pending?.state === "failed";
    return { selected, pending, records, choose, retry, restore, send, set, busy, switching, role:pm && session.role };
  };
}

function PmHistory({ models, blocked }) {
  const portal = ReactDOM.createPortal ?? YS().createPortal;
  const ref = React.useRef(null);
  const [slots, updateSlots] = React.useState([]);
  const { pending, restore, retry } = models;
  React.useLayoutEffect(() => {
    const host = ref.current;
    host.updateSlots = updateSlots;
    host.beforeSend = (turn) => {
      if (!pending) return;
      turn.handoff = { ...pending, state:"done" };
      models.send();
    };
  });
  React.useLayoutEffect(() => {
    const host = ref.current;
    const log = host.closest(".historyLog");
    if (host.summary) {
      log.scrollTop += host.summary.getBoundingClientRect().top - log.getBoundingClientRect().top - 8;
      delete host.summary;
    } else if (pending || host.follow) log.scrollTop = log.scrollHeight;
    else if (host.restoreTop != null) log.scrollTop = host.restoreTop;
    delete host.restoreTop;
    delete host.follow;
  },[slots,pending]);
  return e.jsx("div", {
    className:"scroll historyLog", "aria-label":"대화 내용", tabIndex:0,
    children:e.jsxs("article",{children:[
      e.jsx("div", { ref, "data-pm-body":"" }),
      slots.map(({ target, turn }, i) => portal(e.jsxs(e.Fragment,{children:[
        turn.handoff && e.jsx(ModelHandoff,turn.handoff),
        e.jsx(SentMessage,{text:turn.text, file:turn.text ? undefined : turn.atts?.join(", "),sentAt:turn.at}),
      ]}), target, i)),
      pending && e.jsx("div",{className:"naraPmCenterScroll", children:e.jsx(ModelHandoff,{
        ...pending,disabled:blocked,onRestore:restore,onRetry:retry,
      })}),
    ]}),
  });
}

function ConversationTail({ messages, models, blocked, offset = 0 }) {
  const rows = [];
  const { pending, records, retry, restore } = models;
  for (let index = 0; index <= messages.length; index++) {
    const at = index + offset;
    records.filter((entry) => entry.at === at).forEach((record, recIndex) => {
      rows.push(e.jsx(ModelHandoff, record, "handoff-" + at + "-" + recIndex));
    });
    if (pending && pending.at === at) {
      rows.push(e.jsx(ModelHandoff, { ...pending, disabled: blocked, onRetry: retry, onRestore: restore }, "pending"));
    }
    if (index < messages.length) {
      rows.push(e.jsx(SentMessage, messages[index], at));
    }
  }
  if (urlParams.get("settingsReview") === "forkConfirm") {
    rows.push(e.jsx(NaraControls.Button, {
      ref: window.naraMountForkExample, type: "button",
      className: "textAction", "data-fork-open": true, disabled: blocked,
      onClick: event => window.naraOpenForkConfirm(urlParams.get("forkCase"), event.currentTarget),
      children: "여기서 새 대화로 갈라내기",
    }, "fork-confirm"));
  }
  if (UsageTime.active) rows.push(e.jsx(UsageTime.Alert, { blocked }, "usage-alert"));
  if (urlParams.get("limitView") === "card") {
    rows.push(e.jsx(SettingsDetail.Panel, { name: "limitCard" }, "usage-limit"));
  }
  return rows;
}
