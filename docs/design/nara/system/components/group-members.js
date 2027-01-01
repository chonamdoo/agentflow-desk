const NaraGroupMembers = (() => {
  const h = (...args) => React.createElement(...args);
  const cases = {
    closed: { label: "대화" }, loading: { label: "멤버 확인 중" },
    readFailed: { label: "멤버 조회 실패" }, editing: { label: "멤버 편집" },
    tooFew: { label: "최소 인원 미달" }, saving: { label: "저장 중" },
    conflict: { label: "다른 기기에서 변경" }, failed: { label: "저장 실패" },
  };
  const sample = line => line === 107 && Object.hasOwn(cases, urlParams.get("memberCase"))
    ? urlParams.get("memberCase") : "closed";
  const source = room => ({ id:room.id, revision:room.revision ?? 0, ids:[...room.memberIds] });
  function useRoomValue(id, initial) {
    const [items, set] = React.useState({});
    return [items[id] ?? initial, next => set(prev => ({...prev, [id]:
      typeof next === "function" ? next(prev[id] ?? initial) : next}))];
  }
  function open(room, variant = "editing") {
    if (variant === "closed") return null;
    if (variant === "loading" || variant === "readFailed") return {variant};
    const original = source(room);
    const ids = variant === "tooFew" ? original.ids.slice(0, 1)
      : variant === "conflict" ? original.ids.slice(0, -1) : original.ids;
    return { original, ids, variant };
  }
  function received(room, variant, bots) {
    if (variant !== "conflict") return room;
    const extra = bots.find(bot => !room.memberIds.includes(bot.id));
    return extra ? {...room, revision:(room.revision ?? 0)+1, memberIds:[...room.memberIds,extra.id]} : room;
  }
  const request = room => ({variant:"loading", roomId:room.id});
  const name = (bot, paused) => paused[bot.id] ? bot.name+"(다음 실행 일시정지됨)" : bot.name;
  function changed(room, original) {
    return !original || room.id !== original.id || (room.revision ?? 0) !== original.revision ||
      room.memberIds.length !== original.ids.length || room.memberIds.some((id,i)=>id !== original.ids[i]);
  }
  function Editor({room, draft, setDraft, bots, paused, close, save, locked, offline}) {
    const {original, ids, variant} = draft;
    React.useEffect(() => {
      if (variant !== "loading" || draft.roomId !== room.id) return;
      const timer = setTimeout(() => {
        setDraft(active => active !== draft ? active : open(room, locked ? "readFailed" : "editing"));
      }, locked ? 0 : 200);
      return () => clearTimeout(timer);
    }, [draft, room, locked, variant, setDraft]);
    if (!original) {
      const loading = variant === "loading";
      return h(NaraControls.DialogPanel, {
        className:"unit flowBody flowPanel", role:"dialog", "aria-label":"그룹 멤버 편집",
        "data-part":"group-members", "data-case":variant, "aria-busy":loading,
      },
        h("h3",null,"그룹 멤버 편집"),
        h("small",{role:loading ? "status" : "alert"},
          loading ? "최신 멤버를 확인하고 있어요." : "멤버를 불러오지 못했어요."),
        h("div",{className:"textActions"},
          h(Button,{className:"textAction",onClick:close},"취소"),
          !loading && h(Button,{className:"textAction","data-priority":"primary",disabled:locked,
            onClick:()=>setDraft(request(room))},"다시 시도")));
    }
    const stale = changed(room, original);
    const busy = variant === "saving";
    const failed = variant === "failed";
    const message = stale ? "편집 중 그룹 대화가 바뀌었어요. 선택은 이 창에 남아 있어요. 닫고 다시 열어 최신 멤버를 확인해 주세요."
      : offline ? "연결이 끊겨 저장할 수 없어요. 선택한 멤버는 그대로예요."
      : ids.length < 2 ? "봇을 2명 이상 선택하세요."
      : failed ? "저장하지 못했어요. 선택한 멤버는 그대로예요." : "";
    const disabled = locked || busy || stale || ids.length < 2;
    const toggle = id => setDraft({...draft, variant:"editing",
      ids:ids.includes(id) ? ids.filter(item=>item !== id) : [...ids,id]});
    return h(NaraControls.DialogPanel, {
      className:"unit flowBody flowPanel", role:"dialog", "aria-label":"그룹 멤버 편집",
      "data-part":"group-members", "data-case":stale?"conflict":ids.length<2?"tooFew":variant, "aria-busy":busy,
    },
      h("h3",null,"그룹 멤버 편집"),
      h("div",{role:"group","aria-label":"편집할 봇 선택",className:"bar"},
        bots.map(bot => h(NaraControls.Label,{key:bot.id,className:"flowOption"},
          h(NaraControls.Input,{type:"checkbox",checked:ids.includes(bot.id),
            disabled:locked || busy || stale,onChange:()=>toggle(bot.id)}),
          h(od,{preset:bot.preset,size:22}),h("span",null,name(bot,paused))))),
      message && h("small",{role:"alert"},message),
      failed ? h("div",{className:"textActions"},
        h(Button,{className:"textAction",onClick:close},"취소"),
        h(Button,{className:"textAction","data-priority":"primary",disabled,onClick:()=>save(ids)},"다시 시도"))
      : h("div",{className:"bar"},
        h(Button,{className:"primary",disabled,onClick:()=>save(ids)},busy?"저장 중…":"저장"),
        h(Button,{onClick:close},stale || busy ? "닫기" : "취소")));
  }
  return {cases, sample, useRoomValue, open, received, request, name, changed, Editor};
})();
