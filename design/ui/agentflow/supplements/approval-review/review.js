const $ = (s) => document.querySelector(s),
  app = $("#app"),
  main = $("main"),
  foot = $("footer"),
  layer = $(".overlay");
const paths = {
  back: "M15 5l-7 7 7 7",
  folder:
    "M3 6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z",
  dots: "M5 12h.15M12 12h.15M19 12h.15",
  file: "M13 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9L13 2Zm0 0v7h7M8 13h8M8 17h5",
  down: "M5 9l7 7 7-7",
  check: "M4 12l5 5L20 6",
  plus: "M5 12h14M12 5v14",
  minus: "M5 12h14",
  up: "M12 20V4m-7 7 7-7 7 7",
  edit: "M4 20l5-1L21 7l-4-4L5 15l-1 5Zm10-14 4 4",
  arrow: "M5 19L19 5M6 5h13v13",
  moon: "M20 15A9 9 0 0 1 9 3a9 9 0 1 0 11 12Z",
  reset: "M3 11a9 9 0 1 1 2 7M3 4v7h7",
  next: "M9 5l7 7-7 7",
};
const ic = (n) =>
  '<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="' +
  (n === "dots" ? 4.2 : 2.1) +
  '" stroke-linecap="round" stroke-linejoin="round"><path d="' +
  paths[n] +
  '"/></svg>';
const bot =
  '<svg viewBox="0 0 32 32" aria-hidden="true"><path fill="#bda2fc" d="M16 1.5Q18 1.5 20 2.6L27 6.7Q29.5 8.1 29.5 11v10q0 3-2.5 4.4l-8.5 4.8q-2.5 1.4-5 0L5 25.4Q2.5 24 2.5 21V11q0-3 2.5-4.3L13 2.2Q14.5 1.5 16 1.5"/><g fill="#2c2041" transform="rotate(-12 16 16)"><ellipse cx="11.5" cy="14.5" rx="2.4" ry="3.4"/><ellipse cx="20.5" cy="14.5" rx="2.4" ry="3.4"/></g></svg>';
const params = new URLSearchParams(location.search);
const platform = params.get("p") || "ios",
  mode = params.get("case") || "normal";
const desk = ["web", "mac"].includes(platform);
const root = document.documentElement;
root.classList.add(
  desk ? "desktop" : "mobile",
  ...["mac", "web", "ios", "android"].filter((x) => x === platform),
);
root.classList.toggle("light", params.get("theme") === "light");
root.classList.toggle("wire", params.has("wire"));
const large = mode === "long";
root.classList.toggle("large", large);
const count = large ? 1000 : 3;
const names = [
  "로그인 화면 문구 수정",
  "결제 오류 안내 보완",
  "시작 가이드 업데이트",
];
const files = ["README.md", "HELP.md", "GUIDE.md"];
const projects = ["agentflow-desk", "atlas-web", "atlas-api"];
const docs = ["로그인", "결제", "시작"];
const queue = $("#queue"),
  rail = $("#rail");
let selected = 0,
  screen = ["home", "list"].includes(params.get("view"))
    ? params.get("view")
    : "detail";
let term = "",
  limit = 25,
  offset = 0,
  homeDraft = "",
  previous = "list",
  offline = mode === "offline";
const records = new Map();
function record(id) {
  if (!records.has(id))
    records.set(id, { state: "pending", draft: "", sent: "" });
  return records.get(id);
}
const topic = (id) =>
  names[id % 3] +
  (large
    ? " · " +
      (id + 1) +
      "차 검토 · 가입부터 재인증까지 모든 계정 상태와 접근 권한 관련 문구를 함께 확인해 주세요"
    : "");
const file = (id) =>
  (large ? "docs/ko/" + "stable-release-notes-2026-".repeat(4) + "/" : "") +
  files[id % 3];
const idText = (id) => "AF-" + String(id + 1).padStart(4, "0");
const project = (id) => projects[id % 3];
const label = (id = selected) =>
  ({
    pending: "승인 대기",
    accept: "승인됨",
    reject: "거절됨",
    revise: "수정 요청됨",
  })[record(id).state];
const blocked = () => offline || ["stale", "view", "missing"].includes(mode);
function problem() {
  const message = offline
    ? "연결이 끊겼어요. 현재 승인 상태를 다시 확인하세요."
    : {
        stale: "다른 기기에서 처리한 요청입니다. 다시 승인할 수 없어요.",
        view: "보기 전용으로 연결했어요. 승인과 거절은 소유자만 할 수 있어요.",
        missing: "파일 내용이 없어 변경 범위를 확인할 수 없어요.",
      }[mode];
  return (
    '<div class="problem" role="status">' +
    message +
    (offline ? '<button data-act="retry">다시 연결하고 확인</button>' : "") +
    "</div>"
  );
}
Object.assign(paths, {
  home: "M3 10l9-7 9 7v10H14v-7h-4v7H3Z",
  shield: "M12 2l9 4v6q0 6-9 10-9-4-9-10V6zM8 12l3 3 5-6",
  search: "M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0M15 15l6 6",
});
function railView() {
  if (!desk) return "";
  return (
    '<div class="brand line"><span>A</span>AgentFlow</div>' +
    [
      ["home", "홈", "home"],
      ["list", "확인", "shield"],
    ]
      .map(
        ([k, t, i]) =>
          '<button class="tool ' +
          ((screen === "home") === (k === "home") ? "sel" : "") +
          '" data-act="' +
          k +
          '">' +
          ic(i) +
          t +
          "</button>",
      )
      .join("") +
    '<div class="scrollname">프로젝트</div>' +
    projects
      .map(
        (name, id) =>
          '<button class="tool" data-act="jump" data-key="' +
          id +
          '">' +
          ic("folder") +
          name +
          "</button>",
      )
      .join("") +
    '<div class="state">' +
    (offline ? "연결 끊김" : "Studio Mac 연결됨") +
    "</div>"
  );
}
function item(id) {
  return (
    '<button class="item" data-act="open" data-key="' +
    id +
    '" aria-current="' +
    (screen === "detail" && id === selected) +
    '">' +
    (id === 0 ? bot : ic("file")) +
    '<span class="grow">' +
    topic(id) +
    "<small>" +
    project(id) +
    " · " +
    idText(id) +
    '</small><small class="amber">' +
    (blocked() ? (mode === "stale" ? "처리됨" : "상태 확인 필요") : label(id)) +
    "</small></span>" +
    ic("next") +
    "</button>"
  );
}
function results() {
  const q = term.toLowerCase().trim(),
    matches = Array.from({ length: count }, (_, i) => i).filter((i) =>
      [topic(i), project(i), idText(i), file(i)]
        .join(" ")
        .toLowerCase()
        .includes(q),
    );
  return (
    '<div class="group"><b>요청 ' +
    matches.length.toLocaleString("ko-KR") +
    "건</b>" +
    (term ? '<button data-act="clear">지우기</button>' : "") +
    "</div>" +
    (matches.slice(0, limit).map(item).join("") ||
      '<p class="note">일치하는 요청이 없어요.</p>') +
    (matches.length > limit
      ? '<button class="more" data-act="moreRows">25건 더 보기</button>'
      : "")
  );
}
function inbox() {
  return (
    '<div class="stick"><label class="search">' +
    ic("search") +
    '<input type="search" placeholder="제목, 파일 또는 요청 번호" aria-label="요청 검색"></label></div><div id="results">' +
    results() +
    "</div>"
  );
}
function home() {
  const pending = record(0).state === "pending" && !blocked();
  main.innerHTML =
    '<h2 class="home">무엇을 맡길까요?</h2>' +
    (blocked() ? problem() : "") +
    '<div class="group"><b>' +
    (pending ? "확인 필요" : "최근 요청") +
    "</b></div>" +
    item(0) +
    '<h3 class="subhead">이어서 확인할 일</h3><button class="item" data-act="resume">' +
    ic("reset") +
    '<span class="grow">로그인 오류 확인<small>로그인 만료로 중단 · 이전 대화 보기</small></span>' +
    ic("next") +
    "</button><details " +
    (pending ? "" : "open") +
    '><summary>새 요청 예시</summary><button class="suggestion" data-act="sample">주요 폴더와 처음 읽을 파일을 알려 줘' +
    ic("arrow") +
    "</button></details>";
  foot.innerHTML =
    '<div class="box"><div class="scope line"><span>' +
    ic("folder") +
    ' agentflow-desk</span><span>읽기 전용</span></div><div class="hint" id="hint">' +
    (blocked()
      ? "상태 확인 전까지 초안만 작성할 수 있어요."
      : pending
        ? "이전 요청을 승인하거나 거절한 뒤 보낼 수 있어요."
        : "담당 PM에게 보낼 내용만 미리 볼 수 있어요.") +
    '</div><form><textarea rows="1" aria-label="새 요청" aria-describedby="hint" placeholder="메시지를 입력하세요"></textarea><button class="round send" aria-label="전송 전 미리보기">' +
    ic("up") +
    "</button></form></div>";
  const t = $("textarea");
  t.value = homeDraft;
  t.oninput = () => {
    homeDraft = t.value;
    resizeComposer(t);
    $(".send").disabled = pending || blocked() || !homeDraft.trim();
    $("details").hidden = !!homeDraft || blocked();
  };
  t.oninput();
  $("form").onsubmit = (e) => {
    e.preventDefault();
    if (!$(".send").disabled) ask("preview");
  };
}
function resizeComposer(t) {
  t.style.height = "24px";
  t.style.height = Math.min(96, t.scrollHeight) + "px";
}
function render() {
  const detail = screen === "detail",
    isHome = screen === "home";
  const { state, sent, draft } = record(selected);
  $("header").innerHTML =
    '<button data-act="' +
    (screen === "list" ? "home" : "back") +
    '" aria-label="' +
    (isHome
      ? "확인 목록"
      : screen === "list" || previous === "home"
        ? "홈으로"
        : "확인 목록") +
    '">' +
    ic(isHome ? "shield" : "back") +
    "</button><div><h1>" +
    (isHome ? "홈" : detail ? "변경 검토" : "확인") +
    '</h1><div class="scope line">' +
    ic("folder") +
    (detail ? project(selected) : isHome ? project(0) : "모든 프로젝트") +
    '</div></div><button data-act="more" aria-label="시안 옵션">' +
    ic("dots") +
    "</button>";
  rail.innerHTML = railView();
  queue.innerHTML = desk && detail ? "<h2>확인</h2>" + inbox() : "";
  $(".desk").classList.toggle("hasQueue", !!queue.innerHTML);
  foot.hidden =
    screen === "list" || (detail && (state !== "pending" || blocked()));
  main.scrollTop = 0;
  if (isHome) return home();
  if (!detail) {
    main.innerHTML = inbox();
    $("input").value = term;
    main.scrollTop = offset;
    return;
  }
  if (desk) {
    $("input").value = term;
    queue.scrollTop = offset;
  }
  const topicName = docs[selected % 3];
  const info =
    mode === "missing"
      ? "문서 변경 요청입니다."
      : selected % 3 === 0
        ? "이 제안은 문서만 수정해요.<br>앱의 로그인 화면은 그대로예요."
        : topicName + " 안내 문서의 문구만 바꿔요.";
  const example =
    selected % 3 === 0
      ? ["인증 후 서비스를 이용하세요.", "로그인하면 바로 시작할 수 있어요."]
      : [
          topicName + " 안내를 참고하세요.",
          topicName + " 안내에서 다음 단계를 확인하세요.",
        ];
  const detailText = (idx) =>
    example[idx] +
    (large
      ? Array.from(
          { length: 12 },
          (_, n) =>
            "<p>" +
            (n + 1) +
            "단계 · " +
            (idx
              ? "상태를 확인하고 작업을 이어가세요."
              : "설정이 필요합니다.") +
            " " +
            ("document_reference_" + n).repeat(5) +
            "</p>",
        ).join("")
      : "");
  const hasEdit = selected % 3 === 0 && mode !== "missing";
  main.innerHTML =
    '<div class="bubble">' +
    topic(selected) +
    '</div><div class="by line">' +
    bot +
    "담당 PM <time>오후 12:26 · " +
    idText(selected) +
    '</time></div><p class="copy">' +
    info +
    "</p>" +
    (blocked() ? problem() : "") +
    (mode === "missing"
      ? ""
      : '<div class="panel"><button class="file" data-act="diff" aria-expanded="true" aria-controls="diff">' +
        ic("file") +
        '<span class="grow">' +
        file(selected) +
        '</span><span class="' +
        (state === "pending" ? "pending line" : "scope") +
        '">' +
        (blocked() ? (mode === "stale" ? "처리됨" : "상태 확인") : label()) +
        "</span>" +
        ic("down") +
        "</button>" +
        '<div id="diff" class="diff"><div class="example">' +
        ic("minus") +
        '<div><span class="vary">현재</span>' +
        detailText(0) +
        '</div></div><div class="example">' +
        ic("plus") +
        '<div><span class="vary">변경 제안</span>' +
        detailText(1) +
        "</div></div></div>" +
        (blocked()
          ? ""
          : state === "pending"
            ? '<div class="actions"><button data-act="reject">거절</button><button class="primary" data-act="accept">' +
              ic("check") +
              "문서 변경 승인</button></div>"
            : '<div class="resolved line">' +
              ic("check") +
              {
                accept: "이 문서의 변경만 승인했어요. 적용 전이에요.",
                reject: "거절했어요. 파일은 바뀌지 않았어요.",
                revise: "기존 문서 변경은 승인하지 않았어요.",
              }[state] +
              "</div>") +
        "</div>") +
    (blocked()
      ? ""
      : state === "pending"
        ? hasEdit
          ? '<button id="edit" data-act="edit">로그인 화면만 수정해 줘' +
            ic("arrow") +
            "</button>"
          : ""
        : '<div id="sent" class="bubble" style="margin-top:20px" hidden></div><p class="note">시안에서만 처리했어요. 실제 요청과 파일 변경은 없습니다.</p><button class="round" data-act="reset" aria-label="처음부터">' +
          ic("reset") +
          "</button>");
  if (sent && !blocked()) {
    $("#sent").hidden = false;
    $("#sent").textContent = sent;
  }
  foot.innerHTML = foot.hidden
    ? ""
    : "<form>" +
      ic("edit") +
      '<textarea aria-label="담당 PM에게 수정 요청" rows="1" placeholder="수정할 내용을 입력하세요"></textarea><button class="send round" aria-label="수정 요청 보내기">' +
      ic("up") +
      "</button></form>";
  if (!foot.hidden) {
    $("textarea").value = draft;
    $("textarea").oninput = sync;
    sync();
    $("form").onsubmit = (e) => {
      e.preventDefault();
      if (record(selected).draft.trim() && state === "pending" && !blocked())
        ask("revise");
    };
  }
}

function sync() {
  const t = $("textarea"),
    d = record(selected);
  d.draft = t.value;
  resizeComposer(t);
  $(".send").disabled = !d.draft.trim();
  if ($("#edit")) $("#edit").hidden = !!d.draft;
  $(".actions").hidden = !!d.draft.trim();
}
function closeSheet() {
  layer.hidden = true;
  [$("header"), main, foot, rail, queue].forEach((e) => (e.inert = false));
  backFocus?.focus();
}
function ask(k) {
  backFocus = document.activeElement;
  const sheet = $(".sheet"),
    more = k === "more";
  const titles = {
    preview: "담당 PM에게 보낼 초안",
    resume: "로그인 오류 확인",
    more: "시안 옵션",
    accept: "문서 변경을 승인할까요?",
    reject: "이 제안을 거절할까요?",
    revise: "담당 PM에게 수정을 요청할까요?",
  };
  const desc = {
    preview: "시안에서는 전송하지 않아요.",
    resume:
      "로그인이 만료되어 중단됐어요. 다시 로그인해도 자동으로 재실행하지 않아요.",
    accept:
      "" +
      project(selected) +
      " · " +
      idText(selected) +
      " 요청에서 " +
      file(selected) +
      " 파일만 이번 한 번 수정할 수 있어요.",
    reject: "담당 PM의 문서 변경 제안을 닫아요. 파일은 바뀌지 않아요.",
    revise: "문서 변경을 승인하지 않고 수정할 내용을 보냅니다.",
  };
  sheet.innerHTML =
    '<h2 id="dialog">' +
    titles[k] +
    "</h2>" +
    (more
      ? '<p>오프라인 예시입니다. 실제로 메시지를 보내거나 파일을 바꾸지 않아요.</p><button data-act="theme">' +
        ic("moon") +
        ($("html").classList.contains("light") ? "다크" : "라이트") +
        ' 테마</button><button data-act="reset">' +
        ic("reset") +
        "처음부터</button>"
      : "<p>" +
        desc[k] +
        '</p><p id="detail"></p><button class="primary" data-act="finish-' +
        k +
        '">' +
        {
          accept: "이번 한 번 승인",
          reject: "제안 거절",
          revise: "수정 요청 보내기",
        }[k] +
        "</button>") +
    '<button class="cancel" data-act="cancel">' +
    (more ? "닫기" : "취소") +
    "</button>";
  if (k === "revise") $("#detail").textContent = record(selected).draft;
  if (["preview", "resume"].includes(k)) {
    $(".sheet .primary").remove();
    if (k === "preview") $("#detail").textContent = homeDraft;
    $(".cancel").textContent = "닫기";
  }
  layer.hidden = false;
  [$("header"), main, foot, rail, queue].forEach((e) => (e.inert = true));
  $(".cancel").focus();
}

function go(where, focus) {
  screen = where;
  render();
  if (focus) $(focus)?.focus({ preventScroll: true });
}
document.addEventListener("input", (e) => {
  if (!e.target.matches("input[type=search]")) return;
  term = e.target.value;
  limit = 25;
  offset = 0;
  $("#results").innerHTML = results();
  (screen === "list" ? main : queue).scrollTop = 0;
});
document.addEventListener("click", (e) => {
  const button = e.target.closest("button"),
    k = button?.dataset.act;
  if (e.target === layer || k === "cancel") return closeSheet();
  if (!k) return;
  if (k === "theme") {
    root.classList.toggle("light");
    return closeSheet();
  }
  if (k === "reset") {
    if (!layer.hidden) closeSheet();
    location.reload();
    return;
  }
  if (k === "sample") {
    const t = $("textarea");
    if (!t.value) {
      t.value = "주요 폴더와 처음 읽을 파일을 알려 줘";
      t.oninput();
    }
    t.focus();
    return;
  }
  if (k === "retry") {
    offline = false;
    render();
    $("#status").textContent = "연결 상태를 확인했어요";
    return;
  }
  if (k === "diff") {
    const closed = ($("#diff").hidden = !$("#diff").hidden);
    button.setAttribute("aria-expanded", String(!closed));
    return;
  }
  if (k === "edit") {
    const t = $("textarea");
    if (!t.value)
      t.value = "문서는 그대로 두고 로그인 화면의 안내 문구만 수정해 줘.";
    sync();
    t.focus();
    return;
  }
  if (k === "moreRows") {
    const first = limit;
    limit += 25;
    $("#results").innerHTML = results();
    $("#results").querySelectorAll("button.item")[first]?.focus();
    return;
  }
  if (k === "clear") {
    term = "";
    limit = 25;
    $("input").value = "";
    $("#results").innerHTML = results();
    $("input").focus();
    return;
  }
  if (k === "back") {
    const dest = screen === "home" ? "list" : previous;
    go(
      dest,
      dest === "list"
        ? '[data-act=open][data-key="' + selected + '"]'
        : "main .item",
    );
    if (dest === "list" && document.activeElement.closest("main .item"))
      document.activeElement.scrollIntoView({ block: "nearest" });
    if (dest === "list" && document.activeElement === document.body)
      $("input").focus();
    return;
  }
  if (k === "list" || k === "home") {
    go(k, k === "list" ? "input" : "main .item");
    return;
  }
  if (k === "open" || k === "jump") {
    if (k === "jump") {
      term = "";
      offset = 0;
      limit = 25;
    } else if (screen !== "home")
      offset = (screen === "list" ? main : queue).scrollTop;
    previous = screen === "home" && k === "open" ? "home" : "list";
    selected = Number(button.dataset.key);
    go("detail", "header button");
    return;
  }
  if (k.startsWith("finish-")) {
    const d = record(selected);
    if (blocked() || d.state !== "pending" || layer.hidden) return;
    d.state = k.slice(7);
    if (d.state === "revise") d.sent = d.draft;
    d.draft = "";
    closeSheet();
    render();
    $("#status").textContent = label();
    $(".file").focus();
    return;
  }
  ask(k);
});
document.addEventListener("keydown", (e) => {
  if (layer.hidden) {
    if (e.key === "Escape" && screen === "detail" && !e.isComposing)
      $("header button").click();
    return;
  }
  if (e.key === "Escape") closeSheet();
  if (e.key === "Tab") {
    const all = [...layer.querySelectorAll("button")];
    if (e.shiftKey && document.activeElement === all[0]) {
      e.preventDefault();
      all.at(-1).focus();
    } else if (!e.shiftKey && document.activeElement === all.at(-1)) {
      e.preventDefault();
      all[0].focus();
    }
  }
});
render();
