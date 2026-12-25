import { readFileSync } from "node:fs";

const argv = process.argv.slice(2);
const emit = (value) => process.stdout.write(`${JSON.stringify(value)}\n`);

if (argv[0] === "--version") {
  process.stdout.write("2.1.353 (Claude Code)\n");
  process.exit(0);
}
if (argv[0] === "auth") {
  emit({
    loggedIn: true,
    authMethod: "claude.ai",
    apiProvider: "firstParty",
    apiKeySource: "none",
    subscriptionType: "max",
  });
  process.exit(0);
}
if (!argv.includes("-p")) process.exit(0);

const servers = argv.flatMap((arg, i) =>
  arg === "--mcp-config"
    ? Object.entries(JSON.parse(readFileSync(argv[i + 1], "utf8")).mcpServers ?? {})
    : [],
);

async function call(server, name, args) {
  const target = servers.find(([key]) => key === server)?.[1];
  if (!target) throw new Error(`no ${server} server`);
  const res = await fetch(target.url, {
    method: "POST",
    headers: { ...target.headers, "content-type": "application/json" },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: { name, arguments: args },
    }),
  });
  const reply = await res.text();
  if (!res.ok || JSON.parse(reply).error || JSON.parse(reply).result?.isError) {
    process.stderr.write(`${name}: ${reply}\n`);
    process.exit(3);
  }
}

const work = (name, args) => call("afdesk_work_items", `desk.session.work.${name}`, args);
const slice = (ref, title, kind, completion) => ({
  ref,
  title,
  kind,
  completion,
  task: `${title} 작업을 해요`,
  provider: "claude",
  model: "claude-sonnet-4-5",
});
const send = () =>
  work("request_send", {
    connectorId: "team-channel",
    recipients: ["C_PROMO"],
    body: "내일 10시에 신청을 엽니다.",
  });

async function readFirstLine() {
  const chunks = [];
  for await (const chunk of process.stdin) {
    const buf = Buffer.from(chunk);
    const end = buf.indexOf(0x0a);
    if (end >= 0) {
      chunks.push(buf.subarray(0, end));
      process.stdin.destroy();
      return Buffer.concat(chunks).toString("utf8");
    }
    chunks.push(buf);
  }
  return Buffer.concat(chunks).toString("utf8");
}

const prompt = argv.includes("--input-format")
  ? JSON.parse(await readFirstLine()).message.content
  : readFileSync(0, "utf8");
const said = prompt.split("\n[User Message]\n").at(-1);
const steps = [
  [
    "# 포스터 시안",
    () =>
      work("submit_result", {
        title: "포스터 시안을 골라 주세요",
        options: ["따뜻한 색", "차가운 색"].map((title) => ({
          title,
          format: "html",
          content: `<p>${title}</p>`,
        })),
      }),
  ],
  [
    "# 모집 문구",
    () => work("submit_result", { title: "문구를 확인해 주세요", content: "내일 신청하세요" }),
  ],
  [
    "# 지역 조사",
    () => work("ask_owner", { question: "어느 지역을 볼까요?", options: ["서울", "부산"] }),
  ],
  ["# 채널 공지", send],
  [
    "부산",
    () => work("submit_result", { title: "조사 결과를 확인해 주세요", content: "부산 3곳" }),
  ],
  ["발송하지 못했어요", send],
  [
    "봄밤 낭독회 모집",
    () =>
      call("afdesk_pm", "plan_slices", {
        slices: [
          slice("poster", "포스터 시안", "design", "human_choice"),
          slice("copy", "모집 문구", "ad", "human_approval"),
          slice("survey", "지역 조사", "research", "human_approval"),
          slice("notice", "채널 공지", "ad", "human_approval"),
        ],
      }),
  ],
];

const sessionId = `scripted-${process.pid}`;
emit({ type: "system", subtype: "init", session_id: sessionId });
await steps.find(([when]) => said.includes(when))?.[1]();
emit({
  type: "assistant",
  message: { id: `m-${sessionId}`, content: [{ type: "text", text: "네, 했어요." }] },
});
emit({ type: "result", subtype: "success", session_id: sessionId, result: "네, 했어요." });
