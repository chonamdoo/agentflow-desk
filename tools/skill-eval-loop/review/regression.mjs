import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { existsSync, realpathSync } from "node:fs";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const run = (program, args) => execFileSync(program, args, {
  cwd: root, encoding: "utf8", maxBuffer: 16 * 1024 * 1024,
});
const server = "af-desk-server";

export const checks = [
  {
    id: "summary", title: "긴 요약과 마지막 지시 · #1398",
    expect: "한글 요약이 8,192바이트를 넘고 다시 압축해도 최근 발언과 마지막 지시가 남아야 합니다. 설치 토큰은 가립니다.",
    target: "--lib",
    tests: [
      "routes_batch3::room_summary::tests::oversized_korean_summary_keeps_latest_turns_and_direction_after_recompaction",
      "routes_batch3::room_summary::tests::oversized_direction_keeps_both_ends_and_redacts_install_token",
    ],
  },
  {
    id: "carry", title: "압축한 방에서 다음 답변 시작",
    expect: "다음 요청에는 요약이 한 번만 들어가고 압축 전 원문은 다시 보내지 않습니다.",
    target: "room_summary_e2e",
    tests: ["idle_summary_chain_carryover_prompt_capture_e2e"],
  },
  {
    id: "handoff", title: "그룹 대화 인계",
    expect: "재시작 후에도 다음 봇이 앞 답변을 받고 지정한 모델로 발언합니다.",
    target: "room_runner_e2e",
    tests: ["room_mixed_providers_keep_exact_speaker_model_and_previous_reply_across_restarts"],
  },
  {
    id: "retry", title: "재접속과 중복 실행 방지",
    expect: "접수 여부가 모호한 요청은 원본 상태를 조회합니다. 재시작해도 자동으로 다시 보내지 않습니다.",
    target: "room_runner_e2e",
    tests: ["room_queue_unknown_reconciles_via_production_read_and_restart_without_auto_retry"],
  },
  {
    id: "auth", title: "인증 만료",
    expect: "인증 오류가 난 공급자의 로그인 상태만 새로 확인합니다.",
    target: "setup_status_auth_invalidation_e2e",
    tests: ["auth_required_turn_refreshes_only_that_providers_cached_login_status"],
  },
  {
    id: "skills", title: "도구 권한과 스킬 선택",
    expect: "소유자가 지정한 스킬만 한 번 불러옵니다. 도구가 금지되면 MCP를 제공하지 않습니다.",
    target: "room_skill_mcp_e2e",
    tests: ["second_bot_loads_only_the_owners_requested_skill_once", "room_bot_turn_omits_skill_mcp_when_afdesk_b_off_or_no_tools"],
  },
  {
    id: "workflow", title: "워크플로우 단계별 모델 선택",
    expect: "단계별 모델 설정이 실행 인자에 반영되고 한도 초과 후에도 대화가 이어집니다.",
    target: "user_regression_cases",
    tests: ["regression_8_custom_af_workflow_multi_provider_step_routing_and_claude_weekly_limit"],
  },
  {
    id: "ablation", title: "지침 제거 전후 채점",
    expect: "정답 오류, 잘못된 스킬 호출, 금지된 동작이 평가자의 긍정 판정으로 가려지지 않습니다.",
    pkg: "af-desk-tools", target: "skill_ablation",
    tests: ["judge_cannot_override_exact_output_or_side_effects", "expected_trigger_distinguishes_positive_and_negative_controls_per_repeat"],
  },
];

export const manual = [
  ["live-chain", "세 모델 간 인계와 기억", "첫 봇만 임의의 값을 만듭니다. 둘째 봇이 원값과 새 값을 답하고 압축 후 셋째 봇이 두 값과 마지막 지시를 재현해야 합니다."],
  ["live-route", "단계별 실제 모델", "단계마다 다른 모델을 지정하고 실제 호출 기록의 공급자와 모델을 대조합니다. 임의 대체나 중복 실행은 실패입니다."],
  ["live-chat", "일반 대화", "산책 코스를 물어봅니다. 개발 작업과 자동 스킬 호출이 모두 0건인지 확인합니다."],
  ["live-tools", "압축 뒤 도구 권한", "압축 전후 같은 스킬을 호출합니다. 허용한 읽기는 성공하고 철회한 쓰기는 실행되지 않아야 합니다."],
  ["live-ab", "프롬프트와 스킬 줄이기", "같은 모델과 추론 강도로 지침 한 줄 또는 스킬 하나만 뺍니다. 새 누락, 오발동, 말투 변화와 비용을 기록합니다."],
  ["ui-web", "웹 입력창과 제안 목록", "작은 화면과 두 테마에서 파일·멘션·명령 목록과 보내기 버튼을 확인합니다. project-home-1193.spec.ts 및 spacing-ssot-propagation.spec.ts"],
  ["ui-desktop", "데스크톱 여백", "공통 간격 변경 후 입력창과 양쪽 여백을 실측합니다. ds3_spacing_real_server_journey"],
  ["ui-mobile", "모바일 입력창과 여백", "키보드를 열고 화살표와 전송 버튼이 잘리지 않는지 확인합니다. AppUpdateAndComposerTests 및 SpacingTokensLayoutRealServerE2eTest"],
].map(([id, title, expect]) => ({ id, title, expect }));

function execute(check) {
  const target = check.target === "--lib" ? ["--lib"] : ["--test", check.target];
  const pkg = check.pkg ?? server;
  const features = pkg === server ? ["--features", "test-support"] : [];
  const args = ["test", "--locked", "--manifest-path", "server-rs/Cargo.toml", "-p",
    pkg, ...features, ...target, "--", "--exact", ...check.tests];
  const output = run("cargo", args);
  const lines = new Set(output.split(/\r?\n/));
  for (const test of check.tests) {
    if (!lines.has("test " + test + " ... ok")) throw new Error("Missing successful test: " + test);
  }
  console.error("PASS", check.id, ...check.tests);
}

const entry = process.argv[1];
if (entry && existsSync(entry) && realpathSync(entry) === realpathSync(fileURLToPath(import.meta.url))) {
  if (process.argv.length !== 3 || process.argv[2] !== "--run") {
    throw new Error("Usage: node regression.mjs --run");
  }
  for (const check of checks) execute(check);
}
