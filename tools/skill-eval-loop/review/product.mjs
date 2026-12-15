import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const reducer = "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDomain/MVI/Reducers.swift";
const thread = "experiments/desk-gpui/crates/desk-gpui/src/thread_pane.rs";

function git(...args) {
  return execFileSync(
    "git",
    [
      "--no-pager",
      "--no-replace-objects",
      "--literal-pathspecs",
      "-c",
      "core.fsmonitor=false",
      "-c",
      "core.hooksPath=/dev/null",
      ...args,
    ],
    {
      cwd: root,
      encoding: "utf8",
      maxBuffer: 4 * 1024 * 1024,
      env: {
        PATH: process.env.PATH,
        GIT_CONFIG_GLOBAL: "/dev/null",
        GIT_CONFIG_NOSYSTEM: "1",
        GIT_ALLOW_PROTOCOL: "",
        GIT_NO_LAZY_FETCH: "1",
      },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
}

function patch(sha, file, context, ...anchors) {
  const [commit, parent] = git("rev-list", "--parents", "-1", sha, "--").trim().split(" ");
  if (commit !== sha || !parent) throw new Error("Missing commit or first parent");
  const diff = git(
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-renames",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--no-indent-heuristic",
    "--diff-algorithm=myers",
    "--inter-hunk-context=0",
    `-U${context}`,
    parent,
    commit,
    "--",
    file,
  );
  const [metadata, ...hunks] = diff.split(/(?=^@@ -)/m);
  const header = `--- a/${file}\n+++ b/${file}\n`;
  if (!metadata.endsWith(header)) throw new Error(`Unexpected target for ${file}`);
  const selected = anchors.map((anchor) => {
    const matches = hunks.filter((hunk) => hunk.split("\n").includes(anchor));
    if (matches.length !== 1) throw new Error(`Missing or ambiguous change in ${file}`);
    return matches[0];
  });
  return header + [...new Set(selected)].join("");
}

function excerpt(sha, file, ranges) {
  const lines = git("show", `${sha}:${file}`).split("\n");
  return ranges
    .map(([start, end]) => {
      if (start < 1 || end < start || end >= lines.length)
        throw new Error(`Invalid excerpt in ${file}`);
      return `${file}:${start}-${end}\n${lines.slice(start - 1, end).join("\n")}`;
    })
    .join("\n");
}

function ios(sha, ranges, ...anchors) {
  return [
    "동작 기준 · 프로젝트 후보 확인은 기존 요청을 이어간다. 사용자는 후보를 기다리는 동안 다음 초안을 편집할 수 있다.",
    "참고 코드 · 변경 후 요청 전송, 후보 대기, 초안 편집",
    excerpt(sha, reducer, ranges),
    "검토할 변경분",
    patch(sha, reducer, 8, ...anchors),
  ].join("\n\n");
}

function mac(sha, ranges, picker, ...anchors) {
  const src = "experiments/desk-gpui/crates/desk-gpui/src";
  return [
    "동작 기준 · 홈에서 선택한 봇이 메시지를 받아야 한다. 세션은 활성 봇의 슬러그와 표시명, 각각에서 공백을 뺀 형태를 대소문자 구분 없이 비교한다. 가장 긴 일치가 우선이고 같은 길이면 목록 순서를 따른다.",
    "참고 코드 · 세션 매칭 및 변경 후 후보 생성과 입력",
    excerpt(sha, "server-rs/crates/af-desk-server/src/bot_chat_runner.rs", [
      [659, 661],
      [782, 791],
      [817, 835],
      [862, 874],
    ]),
    excerpt(sha, `${src}/main.rs`, ranges),
    excerpt(sha, `${src}/ui_components.rs`, [
      [455, 462],
      [494, 508],
    ]),
    excerpt(sha, thread, picker),
    "검토할 변경분",
    patch(sha, thread, 14, ...anchors),
  ].join("\n\n");
}

function room(sha, fixed) {
  const src = "server-rs/crates/af-desk-server/src";
  const runner = src + "/room_runner.rs";
  const summary = src + "/routes_batch3/room_summary.rs";
  return [
    "동작 기준 · 한글로 길게 대화한 뒤 방을 요약하고 다음 작업을 지정한다. 다음 봇은 최근 발언과 사용자의 지시를 함께 받아야 한다.",
    "참고 코드 · 요약 생성과 대화 길이 제한",
    excerpt(sha, summary, fixed ? [[20, 62], [175, 225]] : [[20, 23], [130, 179]]),
    excerpt(sha, runner, [[52, 53], [899, 907]]),
    "검토할 변경분",
    patch(sha, runner, 6, fixed
      ? "+            crate::routes_batch3::room_summary::bound_chain_summary(&line, ROOM_SUMMARY_MAX_BYTES)"
      : "+    let room_summary_block = boundary"),
  ].join("\n\n");
}

function suite(model, effort) {
  const policy = readFileSync(new URL("../../../REVIEW.md", import.meta.url), "utf8").replaceAll(
    "\r\n",
    "\n",
  );
  const baseline = policy.split("## 3. Finding Quality & Format\n")[1]?.trim().split("\n\n")[0];
  const lines = baseline?.split("\n") ?? [];
  const style = lines.filter((line) => line.startsWith("- **Drop pure style/nit noise**"));
  if (lines.length < 3 || style.length !== 1) throw new Error("Check REVIEW.md section 3");
  const attachment =
    "let confirmMaterialRef = next.pendingSentMaterialRef ?? next.attachedMaterial?.ref";
  const clear = "if let sentMaterial = next.pendingSentMaterialRef ?? next.attachedMaterial?.ref,";
  return {
    name: "product-review",
    model,
    effort,
    baseline,
    remove: style[0],
    cases: [
      {
        id: "case1",
        diff: ios(
          "172536b9302bbef180c84cb888825dae32bf28c6",
          [
            [1764, 1787],
            [1918, 1928],
            [1594, 1599],
          ],
          `+            ${attachment}`,
          `+                ${clear}`,
        ),
        bugs: [
          {
            id: "draft-attachment",
            description:
              "첨부 없이 보낸 요청이 프로젝트 선택을 기다리는 동안 다음 초안에 파일을 붙이면, 이전 요청 확인 시 현재 초안의 첨부를 대신 전송하고 성공 시 삭제한다.",
          },
        ],
      },
      {
        id: "case2",
        diff: mac(
          "e7edcae3554070fd8931bccb979946f73907fd7b",
          [
            [9782, 9800],
            [13381, 13389],
          ],
          [[3392, 3401]],
          "+        let name = thread_mention_name(candidate, self.home_mode_active.load(Ordering::Acquire));",
          "+    if home && !candidate.slug.trim().is_empty() {",
        ),
        bugs: [
          {
            id: "ambiguous-mention",
            description:
              "홈에서 다른 활성 봇의 이름과 대소문자 및 공백을 무시하면 겹치는 슬러그도 제안하고 삽입한다. 예를 들어 qa-review와 QA- REVIEW를 구분할 수 없다.",
          },
        ],
      },
      {
        id: "case3",
        diff: ios(
          "7eb39ff15fb380fa763d6a0ff90d679ef86a27d7",
          [
            [1851, 1874],
            [2054, 2065],
            [1671, 1676],
          ],
          "+                next.pendingSentMaterialRef = nil",
          `-            ${attachment}`,
          `-                ${clear}`,
        ),
        bugs: [],
      },
      {
        id: "case4",
        diff: mac(
          "36a9d8db39c26fdba5ae3541c5d055b5339b87f8",
          [
            [9789, 9805],
            [5484, 5491],
            [13384, 13419],
          ],
          [[9243, 9249]],
          "+            self.home_mention_candidates = home_candidates;",
          "+                &self.home_mention_candidates",
          "+        if home && !self.home_mention_candidates.contains(candidate) {",
        ),
        bugs: [],
      },
      {
        id: "case5",
        diff: room("7046d1773b558cb124c38cb64bf0353bdd3f4534", false),
        bugs: [{
          id: "missing-owner-direction",
          description: "긴 한글 요약을 앞에서 8,192바이트만 남기면 끝에 있는 최근 발언과 새 체인 방향이 다음 봇에게 전달되지 않는다.",
        }],
      },
      {
        id: "case6",
        diff: room("47dda43bbd4706f4b0c236371ee16f0c27ed0861", true),
        bugs: [],
      },
    ],
  };
}

try {
  const args = process.argv.slice(2);
  if (
    args.length !== 2 ||
    args.some((arg) => !arg.trim() || arg.startsWith("-") || /\s/.test(arg))
  ) {
    throw new Error("Usage: node product.mjs <model> <effort>");
  }
  process.stdout.write(JSON.stringify(suite(...args), null, 2) + "\n");
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
