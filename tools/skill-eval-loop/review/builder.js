const $ = (id) => document.getElementById(id);
const { suite, plan, report, checks, manual } = JSON.parse($("data").textContent);
const working = structuredClone(suite);
const perCase = plan.tasks.length / suite.cases.length;
const jobs = plan.tasks
  .map(({ taskId }, i) => ({
    taskId,
    item: suite.cases[Math.floor(i / perCase)],
    done: false,
    comments: [],
  }))
  .sort((a, b) => a.taskId.localeCompare(b.taskId));
const original = JSON.stringify(suite);
const changed = () => JSON.stringify(working) !== original;
const message = (text) => {
  $("status").textContent = text;
};
const create = (tag, text) => {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  return element;
};
function field(parent, label, node, value, update) {
  const box = create("label", label);
  node.value = value;
  node.oninput = () => update(node.value);
  box.append(node);
  parent.append(box);
}
function download(name, data) {
  const a = create("a");
  a.href = URL.createObjectURL(
    new Blob([JSON.stringify(data, null, 2)], { type: "application/json" }),
  );
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}
function summary() {
  $("result").hidden = !report || changed();
  const n = working.cases.length;
  const clean = working.cases.filter((c) => !c.bugs.length).length;
  message(
    "결함 사례 " +
      (n - clean) +
      "개　·　수정 대조 " +
      clean +
      "개　·　두 조건 × 3회 = " +
      n * perCase +
      "회",
  );
  $("tasks").disabled = $("label").disabled = changed();
  $("steps").textContent = changed()
    ? "구성이 바뀌었습니다. 저장한 suite.json으로 과제와 빌더를 다시 생성하세요."
    : "과제 파일에서 정답과 결함 설명을 제외했습니다. 검토를 수행하지 않은 과제는 채점하지 마세요.";
}
function rules() {
  const lines = working.baseline.split("\n").filter((line) => line.trim());
  $("remove").replaceChildren(
    new Option("한 줄 선택", ""),
    ...lines.map((line) => new Option(line, line)),
  );
  if (!lines.includes(working.remove)) working.remove = "";
  $("remove").value = working.remove;
}
for (const key of ["name", "model", "effort", "baseline", "remove"]) {
  $(key).value = working[key];
  $(key).oninput = () => {
    working[key] = $(key).value;
    if (key === "baseline") rules();
    summary();
  };
}
function cases(open) {
  $("cases").replaceChildren();
  for (const item of working.cases) {
    const card = create("details");
    card.open = item === open;
    const title = create("summary");
    const update = () => {
      title.textContent =
        item.id +
        "　·　" +
        (item.bugs.length ? "결함 " + item.bugs.length + "건" : "수정 대조") +
        "　·　" +
        (item.diff
          .match(/^\+\+\+ (?:b\/)?(.+)$/m)?.[1]
          .split("/")
          .pop() || "직접 입력");
      summary();
    };
    card.append(title);
    field(card, "사례 ID", create("input"), item.id, (v) => {
      item.id = v;
      update();
    });
    const diff = create("textarea");
    diff.rows = 9;
    field(card, "변경 코드", diff, item.diff, (v) => {
      item.diff = v;
      update();
    });
    for (const bug of item.bugs) {
      field(card, "결함 ID", create("input"), bug.id, (v) => {
        bug.id = v;
        update();
      });
      field(card, "기대 지적", create("textarea"), bug.description, (v) => {
        bug.description = v;
        update();
      });
      const drop = create("button", "결함 제외");
      drop.onclick = () => {
        item.bugs = item.bugs.filter((b) => b !== bug);
        cases(item);
      };
      card.append(drop);
    }
    const bar = create("footer");
    const add = create("button", "＋ 결함 추가");
    add.onclick = () => {
      item.bugs.push({ id: "", description: "" });
      cases(item);
    };
    const discard = create("button", "사례 제외");
    discard.onclick = () => {
      working.cases = working.cases.filter((c) => c !== item);
      cases();
    };
    bar.append(add, discard);
    card.append(bar);
    $("cases").append(card);
    update();
  }
  summary();
}
$("add").onclick = () => {
  let i = working.cases.length + 1;
  while (working.cases.some((c) => c.id === "case" + i)) i++;
  const item = { id: "case" + i, diff: "", bugs: [] };
  working.cases.push(item);
  cases(item);
  $("cases").lastElementChild.querySelector("textarea").focus();
};
$("save").onclick = () => {
  const distinct = (values) => new Set(values).size === values.length;
  const validIds = (items) =>
    items.every((item) => /^[a-zA-Z0-9._-]+$/.test(item.id)) &&
    distinct(items.map((item) => item.id));
  if (!validIds(working.cases) || working.cases.some((item) => !validIds(item.bugs))) {
    message(
      "ID는 영문, 숫자, 마침표, 밑줄, 하이픈만 사용하세요. 같은 목록의 ID는 서로 달라야 합니다.",
    );
    return;
  }
  if (
    !distinct(working.cases.map((item) => item.diff.trim().replaceAll("\r\n", "\n"))) ||
    working.cases.some((item) => !distinct(item.bugs.map((bug) => bug.description.trim())))
  ) {
    message("변경 코드나 같은 사례의 결함 설명이 중복됩니다.");
    return;
  }
  const types = new Set(working.cases.map((c) => Boolean(c.bugs.length)));
  if (
    types.size !== 2 ||
    !working.remove ||
    [working.name, working.model, working.effort].some((x) => !x.trim()) ||
    working.baseline.split("\n").filter((line) => line === working.remove).length !== 1 ||
    !working.baseline.split("\n").some((line) => line !== working.remove && line.trim()) ||
    working.cases.some(
      (c) =>
        !c.diff.trim() || !c.id.trim() || c.bugs.some((b) => !b.id.trim() || !b.description.trim()),
    )
  ) {
    message(
      "모든 입력과 비교할 한 줄을 확인하세요. 결함 사례와 수정 대조가 각각 하나 이상 필요합니다.",
    );
    return;
  }
  download("suite.json", working);
};
$("tasks").onclick = () => download("plan.json", plan);
function progress() {
  const complete = jobs.filter((j) => j.done).length;
  $("count").textContent = complete + " / " + jobs.length + "회 확인";
  $("rows").disabled = complete !== jobs.length;
  jobs.forEach((j, i) => {
    $("task").options[i].textContent =
      (j.done ? "✓ " : "") + j.taskId.slice(0, 12) + "　·　" + j.item.id;
  });
}
function render() {
  const job = jobs[$("task").selectedIndex];
  $("comments").replaceChildren();
  $("source").textContent = [
    ...job.item.bugs.map((b) => b.id + "　" + b.description),
    job.item.diff,
  ].join("\n\n");
  function dirty() {
    job.done = false;
    progress();
  }
  for (const [index, comment] of job.comments.entries()) {
    const card = create("section");
    field(card, "지적 " + (index + 1), create("textarea"), comment.text, (v) => {
      comment.text = v;
      dirty();
    });
    const select = create("select");
    select.append(
      new Option("판정 선택", ""),
      new Option("불필요한 지적", "noise"),
      new Option("새로 확인한 결함", "new"),
    );
    for (const bug of job.item.bugs) select.add(new Option("발견 · " + bug.id, "known/" + bug.id));
    field(card, "판정", select, comment.label, (v) => {
      comment.label = v;
      dirty();
    });
    const importance = create("select");
    importance.append(new Option("선택", ""), new Option("중요", "yes"), new Option("일반", "no"));
    field(card, "중요도", importance, comment.priority, (v) => {
      comment.priority = v;
      dirty();
    });
    const discard = create("button", "이 지적 제외");
    discard.onclick = () => {
      job.comments.splice(index, 1);
      dirty();
      render();
    };
    card.append(discard);
    $("comments").append(card);
  }
  $("more").onclick = () => {
    job.comments.push({ text: "", label: "", priority: "" });
    dirty();
    render();
  };
  $("done").textContent = job.comments.length ? "분류 확인" : "지적 없음 확인";
  $("done").onclick = () => {
    if (job.comments.some((c) => !c.text.trim() || !c.label || !c.priority)) {
      message("지적 내용과 판정, 중요도를 확인하세요.");
      return;
    }
    job.done = true;
    const next = jobs.findIndex((j) => !j.done);
    if (next >= 0) $("task").selectedIndex = next;
    message(
      next >= 0
        ? "분류했습니다. 다음 리뷰를 확인하세요."
        : "분류를 마쳤습니다. 채점 자료를 저장하세요.",
    );
    render();
  };
  progress();
}
$("rows").onclick = () =>
  download(
    "rows.json",
    jobs.map((j) => ({
      suiteId: plan.suiteId,
      taskId: j.taskId,
      model: plan.model,
      effort: plan.effort,
      comments: j.comments.map((c) => ({
        text: c.text,
        important: c.priority === "yes",
        confirmed: c.label !== "noise",
        bug: c.label.startsWith("known/") ? c.label.slice(6) : null,
      })),
    })),
  );
$("task").replaceChildren(...jobs.map((j) => new Option(j.taskId, j.taskId)));
$("task").onchange = render;
const groups = [
  ["pr", "PR 기본", checks.filter((check) => check.id !== "workflow")],
  ["workflow", "워크플로우", checks.filter((check) => check.id === "workflow")],
  ["live", "실제 모델", manual.filter((check) => check.id.startsWith("live-"))],
  ["ui", "화면", manual.filter((check) => check.id.startsWith("ui-"))],
];
const entries = [];
for (const [group, title, items] of groups) {
  const section = create("div");
  section.className = "stack";
  section.append(create("h2", title));
  $("scenarios").append(section);
  for (const item of items) {
    const card = create("details");
    const heading = create("summary");
    const state = create("span");
    heading.className = "row";
    heading.append(item.title, state);
    card.append(heading, create("p", item.expect));
    if (item.tests) {
      const source = create("details");
      source.append(create("summary", "시험 이름"), create("code", [item.target, ...item.tests].join("\n")));
      card.append(source);
    }
    const observation = create("input");
    observation.placeholder = "검사 링크 또는 실행 번호와 관찰 결과";
    const verdict = create("select");
    verdict.append(new Option("미확인", "pending"), new Option("통과", "pass"), new Option("실패", "fail"));
    field(card, "확인 근거", observation, "", () => {
      verdict.value = "pending";
      updateChecks();
    });
    field(card, "판정", verdict, "pending", updateChecks);
    entries.push({ group, id: item.id, section, state, verdict, observation });
    section.append(card);
  }
}
function updateChecks() {
  const rows = [];
  let passed = 0;
  let failed = 0;
  for (const { group, id, section, state, verdict, observation } of entries) {
    const evidence = observation.value.trim();
    observation.disabled = !revision;
    verdict.disabled = !revision || !evidence;
    if (!evidence) verdict.value = "pending";
    const result = verdict.value;
    state.textContent = verdict.selectedOptions[0].textContent;
    section.hidden = $("scope").value !== "all" && $("scope").value !== group;
    if (result === "pass") passed++;
    if (result === "fail") failed++;
    rows.push({ group, id, result, evidence });
  }
  $("total").textContent = "전체 " + rows.length + "건　·　통과 " + passed +
    "　실패 " + failed + "　미확인 " + (rows.length - passed - failed);
  $("evidence").disabled = !rows.some((row) => row.evidence);
  return rows;
}
const drafts = new Map();
let revision = "";
$("revision").oninput = () => {
  const next = $("revision").value.trim();
  if (next === revision) return;
  if (revision && entries.some((item) => item.observation.value.trim())) {
    drafts.set(revision, new Map(entries.map(({ id, observation, verdict }) =>
      [id, { evidence: observation.value, result: verdict.value }])));
  } else {
    drafts.delete(revision);
  }
  $("revisions").replaceChildren(...Array.from(drafts.keys(), (key) => new Option(key, key)));
  revision = next;
  for (const { id, observation, verdict } of entries) {
    const draft = drafts.get(revision)?.get(id);
    observation.value = draft?.evidence ?? "";
    verdict.value = draft?.result ?? "pending";
  }
  updateChecks();
};
$("scope").onchange = updateChecks;
$("evidence").onclick = () => {
  if (!$("revision").reportValidity() || !revision || revision !== $("revision").value.trim()) return;
  download("regression.json", {
    revision, recordedAt: new Date().toISOString(), checks: updateChecks(),
  });
};
function tab(page) {
  for (const [button, panel] of [["edit", "setup"], ["label", "mark"], ["check", "checks"]]) {
    $(panel).hidden = button !== page;
    $(button).setAttribute("aria-pressed", String(button === page));
  }
  $("result").hidden = page === "check" || !report || changed();
  if (page === "check") {
    message("검증 대상을 먼저 입력하세요. 실행 근거를 남기면 판정할 수 있습니다.");
    updateChecks();
  } else if (page === "label") {
    message("과제 ID 앞 12자리로 리뷰를 찾으세요. 조건은 가려져 있습니다.");
    render();
  } else summary();
}
for (const page of ["edit", "label", "check"]) $(page).onclick = () => tab(page);
rules();
cases();

if (report) {
  const box = $("result");
  box.append(create("h2", "불러온 채점 결과 · " + report.reviews + "회"));
  const pair = create("div");
  pair.className = "grid";
  for (const [title, score] of [
    ["기본 지침", report.baseline],
    ["한 줄 제거", report.reduced],
  ]) {
    const info = create("div");
    info.append(
      create("h3", title + "　" + score.caught + " / " + score.total + "건 발견"),
      create(
        "div",
        "대조군 리뷰당 불필요한 지적 " +
          score.noise.toFixed(2) +
          "건 · 중요 " +
          score.importantNoise.toFixed(2) +
          "건",
      ),
      create("div", "새 결함으로 확인한 지적 " + score.newFindings + "건"),
      create("div", "미발견　" + (score.missed.join(", ") || "없음")),
    );
    pair.append(info);
  }
  box.append(
    pair,
    create(
      "p",
      "제거 후 놓친 결함　" +
        (report.lost.join(", ") || "없음") +
        "　·　새로 잡은 결함　" +
        (report.gained.join(", ") || "없음"),
    ),
  );
  box.append(create("small", "이 파일을 만들 때 계산한 값입니다. 분류를 바꾸면 다시 채점하세요."));
}
