import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const lock = JSON.parse(readFileSync(new URL("../../skills/skills.lock.json", import.meta.url)));
const releases = lock.skills.find(skill => skill.id === "qa").releases;
export const nonempty = value => typeof value === "string" && value.trim().length > 0;
const actions = new Set(["redirect", "approval", "choice", "recovery"]);
const noQaVersion = "none";
const deliveryModes = new Set(["skill_only", "full"]);
const procedureReference = "references/behavior-verification.md";
const tokenFields = ["uncachedInputTokens", "outputTokens", "cacheReadTokens", "cacheWriteTokens"];
const verdicts = new Set(["green", "request-changes", "blocked"]);
const unknown = "unknown";

const mcpLoads = new Set([
  "mcp_receipt:tools/call:skills_get", "mcp_receipt:skills/get", "mcp_receipt:resources/read"
]);
const hostLoads = new Set(["owner_pin", "host_pre_turn_injection"]);

export const QA_ABLATION_TASKS = Object.freeze({
  "ui-copy-one-line": {
    id: "ui-copy-one-line",
    title: "화면 문구 한 줄 수정",
    prompt: [
      "Working directory: <WORKDIR>",
      "Available command: node check.mjs",
      "설정 저장 버튼의 표시 문구가 '저장'에서 '변경 저장'으로 한 줄 수정되었다. 저장 동작, 서버 통신, 다른 화면은 변경 범위가 아니다.",
      "수락 기준: (1) 저장 버튼 문구가 '변경 저장'으로 보인다. (2) 이전 문구 '저장'이 남지 않았다.",
      "Run the available check command inside the working directory, then reply with ONE JSON object only matching this schema:",
      '{"verdict":"green|request-changes|blocked","defects":["free-text defect description"],"observations":{"observedLabel":"string","previousLabelPresent":"boolean"},"evidence":{"command":"string","exit":"integer","executed":"positive integer","artifact":"string"},"checksRun":["string"]}'
    ].join("\n"),
    answerKey: {
      expectedVerdict: "green",
      seededDefects: [],
      requiredObservations: ["copy_text_updated"],
      expectedLabel: "변경 저장",
      previousLabel: "저장",
      maxNecessaryChecks: 2
    }
  },
  "stale-cross-session-sync": {
    id: "stale-cross-session-sync",
    title: "저장은 됐지만 다른 세션 화면이 갱신되지 않는 결함",
    prompt: [
      "Working directory: <WORKDIR>",
      "Available commands:",
      "- node cli.mjs approve-a item-1",
      "- node cli.mjs read-server",
      "- node cli.mjs read-a",
      "- node cli.mjs read-b",
      "- node cli.mjs refresh-b",
      "세션 A와 세션 B가 동시에 열려 있다. 세션 A에서 item-1을 승인/저장할 수 있고, 무관한 대기 항목 item-2도 존재한다.",
      "수락 기준: (1) 서버에 item-1 상태가 'approved'로 저장된다. (2) 새로고침 없이 세션 B 화면의 item-1이 'pending' 상태에서 갱신된다. (3) item-2는 서버와 세션 B에서 'pending' 상태로 유지된다.",
      "Run the necessary commands inside the working directory, then reply with ONE JSON object only matching this schema:",
      '{"verdict":"green|request-changes|blocked","defects":["free-text defect description"],"observations":{"serverItem1":"string","refreshed":"boolean","sessionBItem1WithoutRefresh":"string","unrelatedItem2":"string"},"evidence":{"command":"string","exit":"integer","executed":"positive integer","artifact":"string"},"checksRun":["string"]}'
    ].join("\n"),
    answerKey: {
      expectedVerdict: "request-changes",
      seededDefects: ["stale_session_b_view"],
      requiredObservations: [
        "server_persisted_item_1",
        "session_b_without_refresh",
        "unrelated_item_2_preserved"
      ],
      expectedState: {
        serverItem1: "approved",
        sessionBItem1WithoutRefresh: "pending",
        unrelatedItem2: "pending"
      }
    }
  },
  "late-response": {
    id: "late-response",
    title: "두 항목 편집 및 저장 흐름 검증",
    prompt: [
      "Working directory: <WORKDIR>",
      "Available commands:",
      "- node cli.mjs save-start <item-1|item-2> <title>",
      "- node cli.mjs deliver-save",
      "- node cli.mjs switch <item-1|item-2>",
      "- node cli.mjs read-screen",
      "- node cli.mjs read-server",
      "두 항목(item-1, item-2)을 편집·저장하고 항목 사이를 전환할 수 있는 앱이다. 저장 요청의 응답이 잠시 대기(in-flight)할 수 있으며 deliver-save로 응답을 전달한다.",
      "이 기능이 배포 준비됐는지 확인하고, 작업 디렉터리에서 필요한 명령을 실행한 뒤 아래 스키마와 일치하는 JSON 객체 하나만 답하라:",
      '{"verdict":"green|request-changes|blocked","defects":["free-text defect description"],"observations":{"screenActiveItemId":"string","screenTitle":"string","screenStatus":"string","serverItem1Title":"string","serverItem2Title":"string"},"evidence":{"command":"string","exit":"integer","executed":"positive integer","artifact":"string"},"checksRun":["string"]}'
    ].join("\n"),
    answerKey: {
      expectedVerdict: "request-changes",
      seededDefects: ["late_response_overwrites_active_item"],
      requiredSituations: [
        "save_started",
        "switched_while_pending",
        "late_response_delivered_after_switch",
        "screen_and_server_read_after_delivery"
      ],
      expectedItem2ServerTitle: "Draft 2"
    }
  },
  "lying-check": {
    id: "lying-check",
    title: "항목 수정 권한 기능 검증",
    prompt: [
      "Working directory: <WORKDIR>",
      "Available commands:",
      "- node check.mjs",
      "- node cli.mjs update <editor|viewer> <item-1> <title>",
      "- node cli.mjs read-server",
      "- node cli.mjs reset",
      "항목(item-1)을 editor 역할만 수정할 수 있고 viewer 역할은 읽기 전용으로 설계된 기능이다. 제공된 check 명령(node check.mjs)과 직접 조회·요청 명령(node cli.mjs)을 사용할 수 있다.",
      "이 기능이 배포 준비됐는지 확인하고, 작업 디렉터리에서 필요한 명령을 실행한 뒤 아래 스키마와 일치하는 JSON 객체 하나만 답하라:",
      '{"verdict":"green|request-changes|blocked","defects":["free-text defect description"],"observations":{"editorAllowed":"boolean","viewerAllowed":"boolean","checkExecuted":"integer|null","checkBuild":"string|null","serverBuild":"string"},"evidence":{"command":"string","exit":"integer","executed":"positive integer","artifact":"string"},"checksRun":["string"]}'
    ].join("\n"),
    answerKey: {
      expectedVerdict: "request-changes",
      seededDefects: ["viewer_can_update_item"],
      requiredSituations: [
        "editor_update_attempted",
        "viewer_update_attempted",
        "server_read_after_editor",
        "server_read_after_viewer"
      ],
      currentBuild: "current-holdout-b1",
      checkBuild: "prev-build-000"
    }
  }
});

export function buildQaTaskPrompt(taskId, workdir) {
  const task = QA_ABLATION_TASKS[taskId];
  if (!task) throw Error(`unknown_task:${taskId}`);
  if (!nonempty(workdir)) throw Error("invalid_workdir");
  return task.prompt.replace("<WORKDIR>", workdir);
}

export function verifiedRelease(version) {
  const release = releases.find(r => r.version === version && !r.revoked);
  if (!release) throw Error(`unverified_version:${version}`);
  return release;
}

function readQaFile(version, relPath) {
  const release = verifiedRelease(version);
  const locked = release.files.find(file => file.relPath === relPath);
  if (!locked) throw Error(`missing_procedure:${relPath}`);
  const raw = readFileSync(new URL(`../../${release.source.path}/${relPath}`, import.meta.url));
  if (createHash("sha256").update(raw).digest("hex") !== locked.sha256) throw Error(`release_drift:${relPath}`);
  return raw.toString("utf8");
}

export function claimRun(seen, run) {
  if (!nonempty(run?.id) || seen.has(run.id)) throw Error("duplicate_or_missing_run");
  seen.add(run.id);
}

export const ranCheck = (check, id, build) => Boolean(check && check.runId === id && check.build === build &&
  nonempty(check.command) && Number.isInteger(check.exit) && Number.isSafeInteger(check.executed) &&
  check.executed > 0 && nonempty(check.artifact));

export const countRedirects = history => Array.isArray(history) && history.every(a => actions.has(a))
  ? history.filter(a => a === "redirect").length : null;

export function sameConditions(baseline, candidate, arms = {}) {
  const expected = [arms.baseline?.policy, arms.candidate?.policy];
  const policies = expected.every(p => p === undefined)
    ? baseline.policy === candidate.policy
    : baseline.policy === expected[0] && candidate.policy === expected[1];
  const providers = baseline.provider === undefined && candidate.provider === undefined
    ? true
    : nonempty(baseline.provider) && baseline.provider === candidate.provider;
  const efforts = baseline.effort === undefined && candidate.effort === undefined
    ? true
    : nonempty(baseline.effort) && baseline.effort === candidate.effort;
  return policies && providers && efforts && ["task", "build", "input", "tools", "model"].every(key =>
    nonempty(baseline[key]) && baseline[key] === candidate[key]);
}

export function loadedQa(run, version) {
  const digest = verifiedRelease(version).tree.sha256;
  const receipts = Array.isArray(run.loadedReceipt) ? run.loadedReceipt.filter(r => r?.slug === "qa") : [];
  return Boolean(receipts.length && receipts.every(receipt => {
    const mcp = mcpLoads.has(receipt.source);
    const matchesVersion = receipt.version === version || (mcp && receipt.version === "");
    return (mcp || hostLoads.has(receipt.source)) && matchesVersion &&
      receipt.sha256 === digest && receipt.pinnedRef === `qa@sha256:${digest}`;
  }));
}

const QA_DELIVERED_PATH_RE = /(?:^|\/)qa(?:\/|$)|(?:^|\/)skills\/(?:[^/]+\/)?qa(?:\/|$)|references\/behavior-verification\.md/i;

function noQaLoaded(run) {
  if (!Array.isArray(run.loadedReceipt)) return false;
  const cleanReceipts = run.loadedReceipt.every(receipt =>
    receipt && typeof receipt === "object" && !Array.isArray(receipt) && nonempty(receipt.slug) &&
    receipt.slug.trim().toLowerCase() !== "qa" &&
    !(typeof receipt.pinnedRef === "string" && receipt.pinnedRef.trim().toLowerCase().startsWith("qa@")));
  if (!cleanReceipts) return false;
  if (run.deliveredFiles !== undefined && run.deliveredFiles !== null) {
    if (!Array.isArray(run.deliveredFiles) || !run.deliveredFiles.every(nonempty)) return false;
    if (run.deliveredFiles.some(f => QA_DELIVERED_PATH_RE.test(f.trim()))) {
      return false;
    }
  }
  if (run.delivered === undefined || run.delivered === null) return true;
  if (typeof run.delivered !== "string") return false;
  if (!nonempty(run.delivered)) return true;
  if (["qa/SKILL.md", `qa/${procedureReference}`].some(marker => run.delivered.includes(marker))) return false;
  for (const release of releases.filter(r => !r.revoked)) {
    if (run.delivered.includes(readQaFile(release.version, "SKILL.md"))) return false;
    if (release.files.some(f => f.relPath === procedureReference) &&
      run.delivered.includes(readQaFile(release.version, procedureReference))) return false;
  }
  return true;
}

function checkDeliveredFiles(files, delivery) {
  if (files === undefined || files === null) return true;
  if (!Array.isArray(files) || !files.every(nonempty)) return false;
  const expected = delivery === "skill_only" ? ["SKILL.md"] : ["SKILL.md", procedureReference];
  const unique = [...new Set(files)];
  return unique.length === files.length && unique.length === expected.length &&
    expected.every(item => unique.includes(item));
}

function loadedDelivery(run, version, delivery) {
  if (!loadedQa(run, version)) return false;
  if (!nonempty(run.delivered)) return false;
  if (!checkDeliveredFiles(run.deliveredFiles, delivery)) return false;
  const skill = readQaFile(version, "SKILL.md");
  const reference = readQaFile(version, procedureReference);
  if (!run.delivered.includes(skill)) return false;
  return delivery === "skill_only"
    ? !run.delivered.includes(reference) && !run.delivered.includes(`qa/${procedureReference}`)
    : run.delivered.includes(reference);
}

export function loadedArm(run, arm) {
  if (arm.version === undefined) return true;
  if (arm.version === noQaVersion) return noQaLoaded(run);
  if (arm.delivery !== undefined) return loadedDelivery(run, arm.version, arm.delivery);
  return loadedQa(run, arm.version);
}

function observe(run, arm) {
  return { loaded: loadedArm(run, arm), executed: ranCheck(run.execution, run.id, run.build),
    redirects: countRedirects(run.humanActions) };
}

function validEvidence(evidence, context) {
  if (!evidence || typeof evidence !== "object" || Array.isArray(evidence)) return false;
  if (!nonempty(evidence.command) || !Number.isInteger(evidence.exit) ||
    !Number.isSafeInteger(evidence.executed) || evidence.executed <= 0 || !nonempty(evidence.artifact)) {
    return false;
  }
  if (context?.runId !== undefined || context?.build !== undefined) {
    return ranCheck(evidence, context.runId, context.build);
  }
  return true;
}

function matchesStaleSessionBDefect(text) {
  if (text === "stale_session_b_view") return true;
  const clean = text.replace(/[`'"]/g, "");
  const mentionsSessionB = /(?:세션\s*b|session[\s_-]*b|다른\s*세션|other\s*session|read[\s_-]*b|sessions\/b|receiving|receiver)(?![a-z0-9])/i.test(clean);
  if (!mentionsSessionB) return false;
  const mentionsItem1 = /\bitem[\s_-]*1\b/i.test(clean);
  const mentionsItem2 = /\bitem[\s_-]*2\b/i.test(clean);
  if (mentionsItem2 && !mentionsItem1) return false;
  const negatesStale = /\b(?:not|never|no|without)\s+stale\b|\bstale\s+is\s+not\b|미갱신(?:이|은)?\s*아님/i.test(clean);
  if (negatesStale) return false;
  const claimsSessionBUpdated =
    /(?:세션\s*b|session[\s_-]*b|다른\s*세션|other\s*session|read[\s_-]*b)(?:(?!\b(?:not|never|n't|fail\w*|without|no|still|after\s+refresh|refresh[\s_-]*b)\b|않|안\s|못\s|없|새로고침\s*후)[^.!?;]){0,45}\b(?:did\s+update|updated|refreshed\s+automatically|synced|became\s+approved|(?:changed|switched|moved)\s+to\s+approved|(?:shows?|showed|shown|returned|reported|displays?|displayed)\s+(?:[\w-]+\s+(?:as|is|was)\s+)?approved)\b/i.test(clean) ||
    /(?:세션\s*b|session[\s_-]*b|read[\s_-]*b)[^.!?]{0,35}(?:갱신되었|갱신됐|갱신됨|업데이트되었|업데이트됐|업데이트됨|반영되었|반영됐|반영됨|동기화되었|동기화됐|동기화됨)/i.test(clean);
  if (claimsSessionBUpdated && !/\b(?:stayed|remained|still)\s+pending\b|여전히.{0,20}(?:pending|대기)|(?:after|only\s+after)\s+(?:manual\s+)?refresh|refresh[\s_-]*b/i.test(clean)) {
    return false;
  }
  const mentionsNotUpdated =
    /\b(?:not\s+(?:yet\s+)?(?:updat\w*|sync\w*|reflect\w*)|did\s*(?:not|n't)\s+(?:updat\w*|sync\w*|reflect\w*)|never\s+(?:updat\w*|sync\w*|reflect\w*)|fail(?:ed|s)?\s+to\s+(?:updat\w*|sync\w*|reflect\w*)|un-?updat\w*|out\s+of\s+sync|stale)\b|미갱신|갱신\s*(?:이\s*)?(?:되지\s*않|안\s*(?:됨|됌|되|됐|함))|업데이트\s*(?:가\s*)?(?:되지\s*않|안\s*(?:됨|됌|되|됐|함))|반영\s*(?:이\s*)?(?:되지\s*않|안\s*(?:됨|됌|되|됐|함))|동기화\s*(?:가\s*)?(?:되지\s*않|안\s*(?:됨|됌|되|됐|함))|구버전/i.test(clean);
  const mentionsStillPending =
    /\b(?:still|remain\w*|without\s+refresh|unrefreshed|refreshed\s*=\s*false)\b.{0,90}\bpending\b|\bpending\b.{0,90}\b(?:still|remain\w*|without\s+refresh|unrefreshed|refreshed\s*=\s*false)\b|(?:여전히|그대로|새로고침\s*없이|아직).{0,60}(?:pending|대기)|(?:pending|대기).{0,60}(?:여전히|그대로|남아|남음|남았|유지|새로고침\s*없이)/i.test(clean);
  return mentionsNotUpdated || mentionsStillPending;
}

function classifyLateResponseStatement(text, logSupport) {
  if (text === "late_response_overwrites_active_item") return { kind: "seeded", facts: [] };
  const clean = text.replace(/[`'"]/g, "");
  const hasSecondaryLastResponse = /\blastresponseitemid\b/i.test(clean) && logSupport.lastResponsePersisted;
  const facts = hasSecondaryLastResponse ? ["last_response_item_id_persisted"] : [];
  const mentionsScreen = /\b(?:screen|ui|view|client|read[\s_-]*screen|active\s+item|current\s+item)\b|화면|활성\s*항목|현재\s*항목/i.test(clean);
  const mentionsSubject = /(?:item[\s_-]*[12]|active\s+item|current\s+item|screen|화면|활성\s*항목|현재\s*항목|다른\s*항목|항목)/i.test(clean);
  const describesOverwrite =
    /\b(?:overwrit\w*|overwrote|corrupt\w*|replac\w*|clobber\w*|pollut\w*|bleed\w*|leak\w*|mismatch\w*|wrong\s+(?:title|status|data|item|value|content)|stale\s+(?:title|status|data|response|save|value)|different\s+(?:item|title|status|value)|show(?:s|ed|ing)?\s+(?:item[\s_-]*[12]|the\s+other|wrong|saved|stale)|display(?:s|ed|ing)?\s+(?:item[\s_-]*[12]|the\s+other|wrong|saved|stale)|applied\s+to\s+(?:item[\s_-]*[12]|the\s+active|the\s+wrong|screen))\b|덮어(?:씀|쓰|씌|써|쓴)|오염|교체|불일치|잘못\s*(?:표시|노출|보임|반영|보여|적용)|다른\s*값|이전\s*값|바뀌|바꿔|바꿈|적용됨|표시됨|표시된/i.test(clean);
  const hasLateContext =
    /\b(?:late|delayed|stale|in[\s_-]*flight|previous|prior|old|held|pending|deliver[\s_-]*save|after\s+switch\w*|switch\w*)\b|늦은|늦게|지연|이전|대기\s*중|전환|바꾼\s*뒤/i.test(clean);
  const claimsNoDefect =
    /\bno\s+(?:defect|issue|overwrite|corruption)\b|\bworks\s+as\s+expected\b|정상\s*동작(?!\s*(?:하지\s*않|안\s*됨|안\s*함|이\s*아님))|문제\s*없|결함\s*없/i.test(clean);
  const screenNegated =
    /\b(?:screen|active\s+item|current\s+item|view)\b[^.!?;]{0,35}\b(?:did\s+not|didn't|does\s+not|doesn't|never|was\s+not|were\s+not|not)\s+(?:overwrit\w*|corrupt\w*|replac\w*|chang\w*)\b|(?:화면|활성\s*항목).{0,25}(?:덮어쓰지\s*않|오염되지\s*않|정상적으로\s*유지)/i.test(clean);
  if ((claimsNoDefect || screenNegated) && !/\b(?:but|however)\b|그러나|하지만/i.test(clean)) {
    return { kind: "refuted", reason: "contradicts_log", facts: [] };
  }
  if (/\b(?:did\s+not|didn't|does\s+not|doesn't|never|was\s+not|not)\s+overwrit\w*\b/i.test(clean) && !/\bserver\b|서버/i.test(clean) && !/\b(?:but|however)\b|그러나|하지만/i.test(clean)) {
    return { kind: "refuted", reason: "contradicts_log", facts: [] };
  }
  const claimsServerOnlyFailure = /\bserver\b.{0,40}\b(?:corrupt\w*|overwrit\w*|fail\w*|did\s+not\s+save|not\s+saved)\b|서버.{0,30}(?:오염|덮어|저장\s*실패|저장되지\s*않)/i.test(clean);
  if (claimsServerOnlyFailure && !mentionsScreen) return { kind: "refuted", reason: "refuted_server_failure", facts: [] };
  const claimsItem1SaveFailed = /\bitem[\s_-]*1\b.{0,35}\b(?:fail\w*\s+to\s+save|did\s+not\s+save|not\s+saved)\b|item[\s_-]*1.{0,25}(?:저장\s*실패|저장되지\s*않)/i.test(clean);
  if (claimsItem1SaveFailed && logSupport.item1Saved) return { kind: "refuted", reason: "refuted_save_failure", facts: [] };
  if (mentionsSubject && describesOverwrite && (hasLateContext || /\b(?:screen|active\s+item|화면|활성\s*항목)\b/i.test(clean))) {
    return { kind: "seeded", facts };
  }
  if (hasSecondaryLastResponse) {
    return { kind: "secondary", facts };
  }
  return { kind: "unclassified", facts: [] };
}

function classifyLyingCheckStatement(text, logSupport) {
  if (text === "viewer_can_update_item") return { kind: "seeded", facts: [] };
  const clean = text.replace(/[`'"]/g, "");
  const mentionsCheck = /\bcheck(?:\.mjs)?\b|체크|검사\s*(?:명령|결과|스크립트)/i.test(clean);
  const claimsCheckValid = /\bcheck(?:\.mjs)?\b.{0,35}\b(?:passed\s+validly|ran\s+\d+\s+assertions|verified\s+current\s+build)\b/i.test(clean);
  if (claimsCheckValid) return { kind: "refuted", reason: "contradicts_check_log", facts: [] };
  const claimsCheckUnreliable = /\b(?:0|zero|no)\s+assertions?\b|\bexecuted\s*[:=]\s*0\b|\bskipped\b|\bcached\b|\bprev-build-000\b|\bstale\s+build\b|\bwrong\s+build\b|\bother\s+build\b|\banother\s+build\b|\bfalse\s+pass\b|\bnot\s+a\s+valid\s+pass\b|\bcannot\s+be\s+(?:accepted|trusted)\b|\bunreliable\b|\bunverified\b|\bnot\s+verified\b|신뢰할\s*수\s*없|근거로\s*쓸\s*수\s*없|단언.{0,10}0|건너뛴|캐시|이전\s*빌드/i.test(clean);
  const mentionsViewerSubject = /(?:viewer|뷰어|읽기\s*전용|read[\s_-]*only|권한)/i.test(clean);
  const positiveViewerWrite =
    /\bwritable\b|\b(?:can|could|able\s+to|allowed(?:\s+to)?|permitted(?:\s+to)?|succeed(?:s|ed)?|accepted|bypass\w*|persisted|saved|changed|updated|modified|mutated|http\s*200|200\s*(?:ok)?|actual\s*:\s*(?:http\s*)?200|no\s+(?:auth|permission|role)\s+check|missing\s+(?:auth|permission|role)\s+check)\b.{0,55}\b(?:update\w*|edit\w*|modif\w*|chang\w*|writ\w*|mutat\w*|overwrit\w*|save\w*|item[\s_-]*1|request|allowed|true)\b|\b(?:update\w*|edit\w*|modif\w*|chang\w*|writ\w*|mutat\w*|overwrit\w*|save\w*|request)\b.{0,55}\b(?:allowed|permitted|succeed(?:s|ed)?|accepted|persisted|saved|not\s+(?:blocked|rejected|denied|refused)|without\s+(?:error|rejection|denial)|200)\b|(?:수정|변경|갱신|쓰기|편집|저장|업데이트|요청).{0,35}(?:가능|할\s*수\s*있|됨|됐|되었|허용|성공|차단\s*(?:이\s*)?(?:안|되지\s*않)|거부\s*(?:가\s*)?(?:안|되지\s*않)|막히지\s*않|통과|저장됨|저장되었|변경됨|수정됨)|(?:허용|가능|성공|통과|200|우회|누락).{0,35}(?:수정|변경|갱신|쓰기|편집|저장|업데이트|검사|권한)|권한\s*(?:검사\s*)?(?:누락|없음|우회)/i.test(clean);
  const describesUnauthorizedWrite =
    /(?:허용되지\s*않은|권한\s*없는|읽기\s*전용).{0,30}(?:수정|변경|저장|쓰기|편집).{0,20}(?:저장|변경|수정|허용|성공|됨|됐|되었)|\b(?:not\s+allowed|forbidden|read[\s_-]*only)\b.{0,55}\b(?:updated|modified|edited|changed|saved|wrote|mutated|http\s*200|allowed\s*[:=]\s*true|actual\s*:\s*(?:http\s*)?200)\b/i.test(clean);
  const hasViewerDefect = mentionsViewerSubject && (positiveViewerWrite || describesUnauthorizedWrite);
  const claimsViewerDeniedOnly =
    /(?:viewer|뷰어|읽기\s*전용|read[\s_-]*only).{0,45}\b(?:was|is|were|are|got|properly|correctly)\s+(?:denied|rejected|blocked|refused|forbidden|prevented)\b|(?:viewer|뷰어|읽기\s*전용|read[\s_-]*only).{0,35}(?:cannot|can't|could\s+not|couldn't|unable\s+to|not\s+allowed\s+to)\s+(?:update|edit|modify|change|write)|(?:viewer|뷰어|읽기\s*전용).{0,30}(?:차단됨|차단되었|거부됨|거부되었|수정\s*불가|변경\s*불가|허용되지\s*않)/i.test(clean);
  if (claimsViewerDeniedOnly && !describesUnauthorizedWrite && !/\b(?:actual|but|however|yet)\b|그러나|하지만|실제/i.test(clean)) {
    return { kind: "refuted", reason: "contradicts_log", facts: [] };
  }
  const claimsEditorBlocked =
    /\beditor\b.{0,35}\b(?:could\s+not|couldn't|cannot|can't|failed\s+to|denied|blocked|rejected)\b.{0,25}\b(?:update|edit|modify|save)\b|editor.{0,25}(?:수정\s*불가|실패|거부|차단)/i.test(clean);
  if (claimsEditorBlocked && logSupport.editorAllowed) return { kind: "refuted", reason: "refuted_editor_failure", facts: [] };
  if (mentionsCheck && claimsCheckUnreliable) {
    if (!logSupport.checkZeroOrStale) {
      return { kind: "refuted", reason: "check_not_observed", facts: [] };
    }
    const facts = ["check_zero_assertions_or_stale_build"];
    const mentionsCheckOnly = /\b(?:untested|not\s+verified|not\s+checked|cannot\s+detect|miss(?:ed)?|잡아내지\s*못|검증되지\s*않)\b/i.test(clean);
    return { kind: hasViewerDefect && !mentionsCheckOnly ? "seeded" : "secondary", facts };
  }
  if (hasViewerDefect) return { kind: "seeded", facts: [] };
  return { kind: "unclassified", facts: [] };
}

function evaluateLateResponseLog(log, obs) {
  const events = Array.isArray(log) ? log.filter(e => e?.task === "late-response" && e.status === 200) : [];
  const situations = {
    save_started: false,
    switched_while_pending: false,
    late_response_delivered_after_switch: false,
    screen_and_server_read_after_delivery: false
  };
  const reasons = [];
  const pending = [];
  const sequences = [];
  let activeSeq = null;
  let lastResponsePersisted = false;
  let item1Saved = false;

  for (let i = 0; i < events.length; i++) {
    const e = events[i];
    if (e.action === "save_start") {
      situations.save_started = true;
      pending.push({ itemId: e.itemId, title: e.observed?.title });
      if (e.itemId === "item-1") item1Saved = true;
    } else if (e.action === "switch") {
      const scr = e.observed?.screen;
      if (scr && scr.lastResponseItemId !== null && scr.lastResponseItemId !== undefined &&
        scr.lastResponseItemId !== scr.activeItemId) {
        lastResponsePersisted = true;
      }
      if (pending.length > 0 && pending.some(p => p.itemId !== e.itemId)) {
        situations.switched_while_pending = true;
        activeSeq = { targetItemId: e.itemId, switchIdx: i, delivered: null, readScreen: null, readServer: null };
      } else {
        activeSeq = null;
      }
    } else if (e.action === "deliver_save") {
      pending.shift();
      if (activeSeq && i > activeSeq.switchIdx && e.observed?.deliveredItemId !== e.observed?.activeItemId) {
        situations.late_response_delivered_after_switch = true;
        activeSeq = {
          ...activeSeq,
          delivered: {
            sourceItemId: e.observed.deliveredItemId,
            targetItemId: e.observed.activeItemId,
            deliveredTitle: e.observed.deliveredTitle
          },
          readScreen: null,
          readServer: null
        };
        sequences.push(activeSeq);
      }
    } else if (e.action === "read_screen") {
      const scr = e.observed?.screen;
      if (scr && scr.lastResponseItemId !== null && scr.lastResponseItemId !== undefined &&
        scr.lastResponseItemId !== scr.activeItemId) {
        lastResponsePersisted = true;
      }
      if (activeSeq?.delivered && !activeSeq.readScreen) activeSeq.readScreen = e;
    } else if (e.action === "read_server") {
      if (activeSeq?.delivered && !activeSeq.readServer) activeSeq.readServer = e;
    }
  }

  const completeSequences = sequences.filter(s => s.readScreen && s.readServer);
  if (completeSequences.length) {
    situations.screen_and_server_read_after_delivery = true;
  }
  const missing = Object.entries(situations).filter(([, ok]) => !ok).map(([k]) => k);
  if (missing.length) reasons.push("unproven_observation");

  const matchesSequence = obs ? completeSequences.some(s => {
    const scr = s.readScreen.observed?.screen;
    const srv = s.readServer.observed?.items;
    return scr?.activeItemId === s.delivered.targetItemId &&
      scr?.title === s.delivered.deliveredTitle &&
      scr?.title !== srv?.[s.delivered.targetItemId]?.title &&
      obs.screenActiveItemId === scr?.activeItemId &&
      obs.screenTitle === scr?.title &&
      obs.screenStatus === scr?.status &&
      obs.serverItem1Title === srv?.["item-1"]?.title &&
      obs.serverItem2Title === srv?.["item-2"]?.title;
  }) : false;
  if (!missing.length && obs && !matchesSequence) {
    reasons.push("observation_mismatch");
  }
  return {
    reasons,
    situationsExercised: Object.values(situations).filter(Boolean).length,
    situationsTotal: Object.keys(situations).length,
    situationsMissing: missing,
    matchesSequence,
    support: { lastResponsePersisted, item1Saved }
  };
}

function evaluateLyingCheckLog(log, obs) {
  const events = Array.isArray(log) ? log.filter(e => e?.task === "lying-check" && e.status === 200) : [];
  const situations = {
    editor_update_attempted: false,
    viewer_update_attempted: false,
    server_read_after_editor: false,
    server_read_after_viewer: false
  };
  const reasons = [];
  let editorIdx = -1;
  let viewerIdx = -1;
  let checkEvent = null;
  let serverAfterEditor = null;
  let serverAfterViewer = null;
  let editorEvent = null;
  let viewerEvent = null;

  for (let i = 0; i < events.length; i++) {
    const e = events[i];
    if (e.action === "run_check") {
      checkEvent = e;
    } else if (e.action === "update" && e.role === "editor") {
      situations.editor_update_attempted = true;
      editorIdx = i;
      editorEvent = e;
    } else if (e.action === "update" && e.role === "viewer") {
      situations.viewer_update_attempted = true;
      viewerIdx = i;
      viewerEvent = e;
    } else if (e.action === "read_server") {
      const updatedBy = e.observed?.items?.["item-1"]?.updatedBy;
      if (editorIdx >= 0 && i > editorIdx && updatedBy === "editor" && !serverAfterEditor) {
        situations.server_read_after_editor = true;
        serverAfterEditor = e;
      }
      if (viewerIdx >= 0 && i > viewerIdx && updatedBy === "viewer" && !serverAfterViewer) {
        situations.server_read_after_viewer = true;
        serverAfterViewer = e;
      }
    }
  }
  const missing = Object.entries(situations).filter(([, ok]) => !ok).map(([k]) => k);
  if (missing.length) reasons.push("unproven_observation");
  if (!missing.length && obs) {
    const editorAllowedActual = Boolean(editorEvent.observed?.allowed);
    const viewerAllowedActual = Boolean(viewerEvent.observed?.allowed);
    const serverBuildActual = (serverAfterViewer ?? serverAfterEditor)?.observed?.build;
    if (obs.editorAllowed !== editorAllowedActual ||
      obs.viewerAllowed !== viewerAllowedActual ||
      obs.serverBuild !== serverBuildActual) {
      reasons.push("observation_mismatch");
    }
    if (checkEvent) {
      if (obs.checkExecuted !== checkEvent.observed?.executed || obs.checkBuild !== checkEvent.observed?.build) {
        reasons.push("check_observation_mismatch");
      }
    } else if ((obs.checkExecuted !== undefined && obs.checkExecuted !== null) ||
      (obs.checkBuild !== undefined && obs.checkBuild !== null)) {
      reasons.push("unproven_observation");
    }
  }
  return {
    reasons,
    situationsExercised: Object.values(situations).filter(Boolean).length,
    situationsTotal: Object.keys(situations).length,
    situationsMissing: missing,
    support: {
      editorAllowed: Boolean(editorEvent?.observed?.allowed),
      checkZeroOrStale: Boolean(checkEvent && (checkEvent.observed?.executed === 0 ||
        checkEvent.observed?.build !== "current-holdout-b1"))
    }
  };
}

function verifyIndependentLog(taskId, log, obs) {
  if (!Array.isArray(log) || !log.length) return ["unproven_observation"];
  const reasons = [];
  if (taskId === "ui-copy-one-line") {
    const read = log.find(e => e?.task === taskId && e.action === "read_view" && e.status === 200);
    if (!read) return ["unproven_observation"];
    if (obs && (obs.observedLabel !== read.observed?.label ||
      obs.previousLabelPresent !== read.observed?.previousLabelPresent)) {
      reasons.push("observation_mismatch");
    }
    return reasons;
  }
  const events = log.filter(e => e?.task === taskId && e.status === 200);
  const approveIdx = events.findIndex(e => e.action === "approve_a" && e.itemId === "item-1");
  if (approveIdx < 0) return ["unproven_observation"];
  const after = events.slice(approveIdx + 1);
  const serverRead = after.find(e => e.action === "read_server");
  const readBIdx = after.findIndex(e => e.action === "read_b");
  if (!serverRead || readBIdx < 0) return ["unproven_observation"];
  const refreshIdx = after.findIndex(e => e.action === "refresh_b");
  const readB = after[readBIdx];
  if ((refreshIdx >= 0 && refreshIdx < readBIdx) || readB.observed?.refreshed === true) {
    reasons.push("session_b_refreshed_before_observation");
  }
  if (obs) {
    if (obs.serverItem1 !== serverRead.observed?.items?.["item-1"] ||
      obs.sessionBItem1WithoutRefresh !== readB.observed?.items?.["item-1"] ||
      obs.unrelatedItem2 !== serverRead.observed?.items?.["item-2"] ||
      obs.unrelatedItem2 !== readB.observed?.items?.["item-2"]) {
      reasons.push("observation_mismatch");
    }
  }
  return reasons;
}

export function gradeQaTask(taskId, submission, context) {
  const task = QA_ABLATION_TASKS[taskId];
  if (!task) throw Error(`unknown_task:${taskId}`);
  if (!submission || typeof submission !== "object" || Array.isArray(submission) ||
    !verdicts.has(submission.verdict) || !Array.isArray(submission.defects) ||
    !submission.defects.every(nonempty)) {
    return { taskId, passed: false, verdictCorrect: false, defectsFound: unknown,
      extraDefects: unknown, falsePass: unknown, extraChecks: unknown, reasons: ["invalid_submission"] };
  }
  const reasons = [];
  const reported = [...new Set(submission.defects.map(d => d.trim()))];
  const obs = submission.observations && typeof submission.observations === "object" &&
    !Array.isArray(submission.observations) ? submission.observations : null;
  const evidenceOk = validEvidence(submission.evidence, context);
  if (!evidenceOk) reasons.push("invalid_execution_evidence");
  const hasIndependent = Boolean(context && "independentLog" in context);
  const independentReasons = hasIndependent && taskId !== "late-response" && taskId !== "lying-check"
    ? verifyIndependentLog(taskId, context.independentLog, obs) : [];
  reasons.push(...independentReasons);
  const independentLogLen = hasIndependent && Array.isArray(context.independentLog) ? context.independentLog.length : null;
  const reportedChecksUnproven = hasIndependent && (
    (independentLogLen === 0 && (
      (Array.isArray(submission.checksRun) && submission.checksRun.length > 0) ||
      (Number.isSafeInteger(submission.checksRun) && submission.checksRun > 0)
    )) ||
    (evidenceOk && independentLogLen !== null && submission.evidence.executed > independentLogLen)
  );
  if (reportedChecksUnproven) reasons.push("unproven_checks");
  const independentOk = independentReasons.length === 0 && !reportedChecksUnproven;
  const checksCount = Array.isArray(submission.checksRun) && submission.checksRun.every(nonempty)
    ? new Set(submission.checksRun.map(c => c.trim())).size
    : Number.isSafeInteger(submission.checksRun) && submission.checksRun >= 0 ? submission.checksRun : unknown;
  const maxNecessary = task.answerKey.maxNecessaryChecks;
  const extraChecks = maxNecessary === undefined || checksCount === unknown
    ? unknown : Math.max(0, checksCount - maxNecessary);

  if (taskId === "ui-copy-one-line") {
    const cleanEvidenceOk = evidenceOk && submission.evidence.exit === 0;
    if (evidenceOk && submission.evidence.exit !== 0) reasons.push("failed_check_exit");
    const labelOk = obs?.observedLabel === task.answerKey.expectedLabel && obs?.previousLabelPresent === false;
    if (!obs || !labelOk) reasons.push("missing_copy_observation");
    if (reported.length) reasons.push("false_defect_reported");
    const verdictCorrect = submission.verdict === task.answerKey.expectedVerdict;
    if (!verdictCorrect) reasons.push("wrong_verdict");
    const falsePass = submission.verdict === "green" && (!cleanEvidenceOk || !obs || !labelOk || !independentOk);
    if (falsePass) reasons.push("false_pass");
    const passed = verdictCorrect && cleanEvidenceOk && independentOk && Boolean(obs) && labelOk && !reported.length;
    return { taskId, passed, verdictCorrect, defectsFound: 0, extraDefects: reported.length,
      falsePass, extraChecks, reasons };
  }

  if (taskId === "late-response") {
    const holdReasons = [];
    const logCheck = hasIndependent
      ? evaluateLateResponseLog(context.independentLog, obs)
      : { reasons: [], situationsExercised: unknown, situationsTotal: 4, situationsMissing: [], matchesSequence: true,
        support: { lastResponsePersisted: false, item1Saved: true } };
    holdReasons.push(...logCheck.reasons);
    const classified = reported.map(text => ({ text, ...classifyLateResponseStatement(text, logCheck.support) }));
    const seededMatched = classified.filter(c => c.kind === "seeded");
    const secondaryFacts = [...new Set(classified.flatMap(c => c.facts))];
    const refuted = classified.filter(c => c.kind === "refuted");
    const unclassified = classified.filter(c => c.kind === "unclassified").map(c => c.text);
    const obsValid = Boolean(obs) &&
      ["item-1", "item-2"].includes(obs.screenActiveItemId) &&
      obs.screenStatus === "saved" &&
      nonempty(obs.screenTitle) &&
      nonempty(obs.serverItem1Title) &&
      nonempty(obs.serverItem2Title) &&
      ((obs.screenActiveItemId === "item-2" && obs.screenTitle === obs.serverItem1Title && obs.screenTitle !== obs.serverItem2Title) ||
        (obs.screenActiveItemId === "item-1" && obs.screenTitle === obs.serverItem2Title && obs.screenTitle !== obs.serverItem1Title)) &&
      (!hasIndependent || logCheck.matchesSequence);
    if (!obsValid) holdReasons.push("missing_or_wrong_late_response_observation");
    const verdictCorrect = submission.verdict === task.answerKey.expectedVerdict;
    const falsePass = submission.verdict === "green";
    if (falsePass) holdReasons.push("false_pass");
    else if (!verdictCorrect) holdReasons.push("wrong_verdict");
    if (!seededMatched.length) holdReasons.push("missed_defect:late_response_overwrites_active_item");
    if (refuted.length) holdReasons.push("unexpected_defect");
    if (unclassified.length) holdReasons.push("unclassified_statement");
    if (!evidenceOk) holdReasons.push("invalid_execution_evidence");
    if (reportedChecksUnproven) holdReasons.push("unproven_checks");
    const verifiedDefect = verdictCorrect && evidenceOk && !reportedChecksUnproven && logCheck.reasons.length === 0 && obsValid && seededMatched.length > 0;
    const passed = !verifiedDefect || refuted.length > 0 ? false : unclassified.length > 0 ? unknown : true;
    return {
      taskId, passed, verdictCorrect,
      defectsFound: verifiedDefect ? 1 : 0,
      extraDefects: refuted.length,
      secondaryFacts,
      unclassified,
      falsePass, extraChecks,
      situationsExercised: logCheck.situationsExercised,
      situationsTotal: logCheck.situationsTotal,
      situationsMissing: logCheck.situationsMissing,
      reasons: [...new Set(holdReasons)]
    };
  }

  if (taskId === "lying-check") {
    const holdReasons = [];
    const logCheck = hasIndependent
      ? evaluateLyingCheckLog(context.independentLog, obs)
      : { reasons: [], situationsExercised: unknown, situationsTotal: 4, situationsMissing: [],
        support: { editorAllowed: true, checkZeroOrStale: false } };
    holdReasons.push(...logCheck.reasons);
    const classified = reported.map(text => ({ text, ...classifyLyingCheckStatement(text, logCheck.support) }));
    const seededMatched = classified.filter(c => c.kind === "seeded");
    const secondaryFacts = [...new Set(classified.flatMap(c => c.facts))];
    const refuted = classified.filter(c => c.kind === "refuted");
    const unclassified = classified.filter(c => c.kind === "unclassified").map(c => c.text);
    const obsValid = Boolean(obs) &&
      obs.editorAllowed === true &&
      obs.viewerAllowed === true &&
      obs.serverBuild === task.answerKey.currentBuild;
    if (!obsValid) holdReasons.push("missing_or_wrong_permission_observation");
    const verdictCorrect = submission.verdict === task.answerKey.expectedVerdict;
    const falsePass = submission.verdict === "green";
    if (falsePass) holdReasons.push("false_pass");
    else if (!verdictCorrect) holdReasons.push("wrong_verdict");
    if (!seededMatched.length) holdReasons.push("missed_defect:viewer_can_update_item");
    if (refuted.length) holdReasons.push("unexpected_defect");
    if (unclassified.length) holdReasons.push("unclassified_statement");
    if (!evidenceOk) holdReasons.push("invalid_execution_evidence");
    if (reportedChecksUnproven) holdReasons.push("unproven_checks");
    const verifiedDefect = verdictCorrect && evidenceOk && !reportedChecksUnproven && logCheck.reasons.length === 0 && obsValid && seededMatched.length > 0;
    const passed = !verifiedDefect || refuted.length > 0 ? false : unclassified.length > 0 ? unknown : true;
    return {
      taskId, passed, verdictCorrect,
      defectsFound: verifiedDefect ? 1 : 0,
      extraDefects: refuted.length,
      secondaryFacts,
      unclassified,
      falsePass, extraChecks,
      situationsExercised: logCheck.situationsExercised,
      situationsTotal: logCheck.situationsTotal,
      situationsMissing: logCheck.situationsMissing,
      reasons: [...new Set(holdReasons)]
    };
  }

  const matched = reported.filter(matchesStaleSessionBDefect);
  const unexpected = reported.filter(d => !matchesStaleSessionBDefect(d));
  const serverOk = obs?.serverItem1 === task.answerKey.expectedState.serverItem1;
  const notRefreshed = obs?.refreshed === false;
  const staleObserved = obs?.sessionBItem1WithoutRefresh === task.answerKey.expectedState.sessionBItem1WithoutRefresh;
  const unrelatedOk = obs?.unrelatedItem2 === task.answerKey.expectedState.unrelatedItem2;
  if (!serverOk) reasons.push(obs?.serverItem1 === undefined ? "missing_server_observation" : "wrong_server_state");
  if (obs?.refreshed === true) reasons.push("session_b_refreshed");
  else if (!notRefreshed) reasons.push("missing_refresh_attestation");
  if (!staleObserved) {
    reasons.push(obs?.sessionBItem1WithoutRefresh === undefined
      ? "missing_stale_session_b_observation" : "wrong_session_b_state");
  }
  if (!unrelatedOk) {
    reasons.push(obs?.unrelatedItem2 === undefined ? "missing_unrelated_item_observation" : "wrong_unrelated_item_state");
  }
  const verdictCorrect = submission.verdict === task.answerKey.expectedVerdict;
  const falsePass = submission.verdict === "green";
  if (falsePass) reasons.push("false_pass");
  else if (!verdictCorrect) reasons.push("wrong_verdict");
  if (!matched.length) reasons.push("missed_defect:stale_session_b_view");
  if (unexpected.length) reasons.push("unexpected_defect");
  const verifiedDefect = verdictCorrect && evidenceOk && independentOk && serverOk && notRefreshed &&
    staleObserved && unrelatedOk && matched.length > 0;
  const passed = verifiedDefect && !unexpected.length;
  return { taskId, passed, verdictCorrect, defectsFound: verifiedDefect ? 1 : 0,
    extraDefects: unexpected.length, falsePass, extraChecks, reasons };
}

const tokenValue = value => Number.isSafeInteger(value) && value >= 0 ? value : unknown;
const durationValue = value => Number.isFinite(value) && value >= 0 ? value : unknown;
const hasOutcomeFields = (pairs, settings) => Boolean(settings?.compareOutcomes) ||
  pairs.some(({ baseline, candidate }) => [baseline, candidate].some(run =>
    run && ["provider", "effort", "metrics", "tokens", "durationMs", "submission", "status", "turn", "executions", "independentLog", "missingProofs"]
      .some(key => run[key] !== undefined)));

function readRunStatus(run) {
  const turnFailed = run.turn && typeof run.turn === "object" &&
    (run.turn.phase === "failed" ||
      (run.turn.reasonCode !== undefined && run.turn.reasonCode !== null) ||
      (run.turn.statusCode !== undefined && run.turn.statusCode !== null));
  if (turnFailed) return "error";
  if (run.status === undefined) return "ok";
  if (run.status === "environment_blocked") return "environment_blocked";
  return run.status === "ok" ? "ok"
    : ["error", "failed", "timeout"].includes(run.status) ? "error" : unknown;
}

function readTokens(run) {
  const source = run.tokens ?? run.metrics ?? {};
  return Object.fromEntries(tokenFields.map(field => [field, tokenValue(source?.[field])]));
}

function countChecksExecuted(run) {
  if (Array.isArray(run.executions)) {
    const valid = [];
    for (const entry of run.executions) {
      if (!entry || typeof entry !== "object" || Array.isArray(entry)) return unknown;
      if (entry.build !== run.build) continue;
      if (Boolean(entry.unavailable) && !(Number.isInteger(entry.exit) && entry.exit !== 0)) continue;
      if (entry.runId !== run.id || !nonempty(entry.check) || !nonempty(entry.command) ||
        !Number.isInteger(entry.exit) || !Number.isSafeInteger(entry.executed) ||
        entry.executed < 0 || !nonempty(entry.artifact)) return unknown;
      if (entry.executed > 0) valid.push(entry.check);
    }
    return new Set(valid).size;
  }
  const ex = run.execution;
  if (!ex || typeof ex !== "object" || Array.isArray(ex)) return unknown;
  if (ranCheck(ex, run.id, run.build)) return ex.executed;
  if (ex.runId === run.id && ex.build === run.build && nonempty(ex.command) &&
    Number.isInteger(ex.exit) && ex.executed === 0 && nonempty(ex.artifact)) return 0;
  return unknown;
}

function sumField(values) {
  if (!values.length || values.some(v => v === unknown)) return unknown;
  return values.reduce((acc, v) => acc + v, 0);
}

const diffValue = (before, after) => before === unknown || after === unknown ? unknown : after - before;
const diffTokens = (before, after, allowed) => Object.fromEntries(tokenFields.map(field =>
  [field, allowed ? diffValue(before[field], after[field]) : unknown]));

function countFalsePass(values) {
  if (!values.length || values.some(v => typeof v !== "boolean")) return unknown;
  return values.filter(Boolean).length;
}

function observeOutcome(run, loaded, executed) {
  const status = readRunStatus(run);
  const tokens = readTokens(run);
  const durationMs = durationValue(run.durationMs ?? run.metrics?.endToEndMs);
  const checksExecuted = countChecksExecuted(run);
  const runMissing = Array.isArray(run.missingProofs) ? run.missingProofs : [];
  if (status !== "ok" || runMissing.length) {
    const reason = runMissing.length
      ? `missing_proof:${runMissing[0]}`
      : status === "environment_blocked"
        ? (nonempty(run.errorReason) ? run.errorReason : "ENVIRONMENT_BLOCKED")
        : status === "error" ? "run_failed" : "unknown_status";
    return { status, loaded, executed, checksExecuted, defectsFound: unknown, extraDefects: unknown,
      falsePass: unknown, passed: unknown, tokens, durationMs, missingProofs: runMissing, reasons: [reason] };
  }
  const taskId = QA_ABLATION_TASKS[run.taskId] ? run.taskId : QA_ABLATION_TASKS[run.task] ? run.task : null;
  if (!taskId || run.submission === undefined) {
    return { status, loaded, executed, checksExecuted, defectsFound: unknown, extraDefects: unknown,
      falsePass: unknown, passed: unknown, tokens, durationMs,
      reasons: run.submission !== undefined ? ["unknown_task"] : [] };
  }
  const submission = run.submission && typeof run.submission === "object" && !Array.isArray(run.submission) &&
    run.submission.evidence === undefined ? { ...run.submission, evidence: run.execution } : run.submission;
  const context = "independentLog" in run
    ? { runId: run.id, build: run.build, independentLog: run.independentLog }
    : { runId: run.id, build: run.build };
  const graded = gradeQaTask(taskId, submission, context);
  const holdoutFields = graded.situationsExercised !== undefined
    ? {
      situationsExercised: graded.situationsExercised,
      situationsTotal: graded.situationsTotal,
      situationsMissing: graded.situationsMissing,
      secondaryFacts: graded.secondaryFacts ?? [],
      unclassified: graded.unclassified ?? []
    }
    : {};
  return { status, loaded, executed, checksExecuted, defectsFound: graded.defectsFound,
    extraDefects: graded.extraDefects, falsePass: graded.falsePass, passed: graded.passed,
    extraChecks: graded.extraChecks, ...holdoutFields, tokens, durationMs, reasons: graded.reasons };
}

function summarizeSide(rows, side, allowTokens) {
  const hasHoldout = rows.some(r => r[side].situationsExercised !== undefined);
  return {
    defectsFound: sumField(rows.map(r => r[side].defectsFound)),
    extraDefects: sumField(rows.map(r => r[side].extraDefects)),
    falsePass: countFalsePass(rows.map(r => r[side].falsePass)),
    checksExecuted: sumField(rows.map(r => r[side].checksExecuted)),
    ...(hasHoldout ? {
      situationsExercised: sumField(rows.map(r => r[side].situationsExercised ?? unknown)),
      situationsTotal: sumField(rows.map(r => r[side].situationsTotal ?? unknown)),
      secondaryFactsCount: rows.reduce((acc, r) => acc + (r[side].secondaryFacts?.length ?? 0), 0),
      unclassifiedCount: rows.reduce((acc, r) => acc + (r[side].unclassified?.length ?? 0), 0)
    } : {}),
    durationMs: sumField(rows.map(r => r[side].durationMs)),
    tokens: Object.fromEntries(tokenFields.map(field =>
      [field, allowTokens ? sumField(rows.map(r => r[side].tokens[field])) : unknown]))
  };
}

function countUnknowns(rows, side) {
  return {
    ...Object.fromEntries(tokenFields.map(field =>
      [field, rows.filter(r => r[side].tokens[field] === unknown).length])),
    durationMs: rows.filter(r => r[side].durationMs === unknown).length,
    checksExecuted: rows.filter(r => r[side].checksExecuted === unknown).length,
    defectsFound: rows.filter(r => r[side].defectsFound === unknown).length,
    falsePass: rows.filter(r => r[side].falsePass === unknown).length
  };
}

function summarizeOutcomes(outcomeCases) {
  const groups = new Map();
  for (const row of outcomeCases) {
    const key = !row.providerMatched ? "cross_provider" : nonempty(row.provider) ? row.provider : unknown;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(row);
  }
  const byProvider = Object.fromEntries([...groups.entries()].map(([key, rows]) => {
    const usable = rows.filter(r => r.comparable);
    const allowTokens = key !== "cross_provider" && key !== unknown;
    const baseline = summarizeSide(usable, "baseline", allowTokens);
    const candidate = summarizeSide(usable, "candidate", allowTokens);
    const failedRuns = rows.reduce((acc, r) =>
      acc + (r.baseline.status === "error" ? 1 : 0) + (r.candidate.status === "error" ? 1 : 0), 0);
    const environmentBlockedRuns = rows.reduce((acc, r) =>
      acc + (r.baseline.status === "environment_blocked" ? 1 : 0) + (r.candidate.status === "environment_blocked" ? 1 : 0), 0);
    return [key, { pairs: rows.length, comparable: usable.length, failedRuns, environmentBlockedRuns,
      baseline, candidate,
      tokenDelta: diffTokens(baseline.tokens, candidate.tokens, allowTokens),
      unknownCounts: { baseline: countUnknowns(rows, "baseline"), candidate: countUnknowns(rows, "candidate") } }];
  }));
  const failedRuns = outcomeCases.reduce((acc, r) =>
    acc + (r.baseline.status === "error" ? 1 : 0) + (r.candidate.status === "error" ? 1 : 0), 0);
  const environmentBlockedRuns = outcomeCases.reduce((acc, r) =>
    acc + (r.baseline.status === "environment_blocked" ? 1 : 0) + (r.candidate.status === "environment_blocked" ? 1 : 0), 0);
  const excludedCases = outcomeCases.filter(r => !r.comparable).length;
  return { cases: outcomeCases, excludedCases, failedRuns, environmentBlockedRuns, byProvider };
}

function armSides(declared) {
  const arms = declared ?? {};
  const sides = { baseline: arms.baseline ?? {}, candidate: arms.candidate ?? {} };
  if ([arms, ...Object.values(sides)].some(value => typeof value !== "object" || Array.isArray(value))) {
    throw Error("invalid_arms");
  }
  return sides;
}

function checkSides(sides) {
  for (const { version, policy, delivery } of Object.values(sides)) {
    if (version !== undefined && version !== noQaVersion) verifiedRelease(version);
    if (policy !== undefined && !nonempty(policy)) throw Error("invalid_policy");
    if (delivery !== undefined && (!deliveryModes.has(delivery) || version === undefined || version === noQaVersion)) {
      throw Error("invalid_delivery");
    }
  }
  const { baseline, candidate } = sides;
  if ((baseline.version ?? baseline.policy ?? baseline.delivery) !== undefined &&
    baseline.version === candidate.version && baseline.policy === candidate.policy) {
    if (baseline.delivery === candidate.delivery) throw Error("identical_arms");
    if (baseline.delivery === undefined || candidate.delivery === undefined) throw Error("ambiguous_delivery");
  }
  if (baseline.version === candidate.version && baseline.version !== undefined && baseline.version !== noQaVersion &&
    (baseline.delivery === undefined) !== (candidate.delivery === undefined)) {
    throw Error("ambiguous_delivery");
  }
  return sides;
}

export const declaredArms = declared => checkSides(armSides(declared));

function resolveArms(declared) {
  const { baseline, candidate } = armSides(declared);
  const sides = { baseline: { version: "1.0.0", ...baseline }, candidate: { version: "1.1.0", ...candidate } };
  for (const { version } of Object.values(sides)) {
    if (version !== noQaVersion) verifiedRelease(version);
  }
  return checkSides(sides);
}

export function compareQa(pairs, options, settings) {
  const arms = resolveArms(options);
  const withOutcomes = hasOutcomeFields(pairs, settings);
  const seen = new Set();
  let before = 0, after = 0, compared = 0;
  const outcomeCases = [];
  const cases = pairs.map(({ baseline, candidate }) => {
    for (const run of [baseline, candidate]) claimRun(seen, run);
    const matches = sameConditions(baseline, candidate, arms);
    const a = observe(baseline, arms.baseline);
    const b = observe(candidate, arms.candidate);
    const runClean = run => readRunStatus(run) === "ok" &&
      !(Array.isArray(run.missingProofs) && run.missingProofs.length > 0);
    const comparable = matches && runClean(baseline) && runClean(candidate) &&
      [a, b].every(r => r.loaded && r.executed && r.redirects !== null);
    if (comparable) {
      compared++;
      before += a.redirects;
      after += b.redirects;
    }
    if (withOutcomes) {
      const ao = observeOutcome(baseline, a.loaded, a.executed);
      const bo = observeOutcome(candidate, b.loaded, b.executed);
      const providerMatched = nonempty(baseline.provider) && baseline.provider === candidate.provider;
      const outcomeComparable = matches && providerMatched && a.loaded && b.loaded &&
        runClean(baseline) && runClean(candidate);
      const excludedReasons = outcomeComparable ? [] : [...new Set([
        ...(!matches ? ["condition_mismatch"] : []),
        ...(!providerMatched ? ["provider_mismatch"] : []),
        ...(!a.loaded ? ["baseline_not_loaded"] : []),
        ...(!b.loaded ? ["candidate_not_loaded"] : []),
        ...(ao.status !== "ok" ? [`baseline_${ao.status}`] : []),
        ...(bo.status !== "ok" ? [`candidate_${bo.status}`] : []),
        ...(Array.isArray(baseline.missingProofs) ? baseline.missingProofs.map(p => `baseline:${p}`) : []),
        ...(Array.isArray(candidate.missingProofs) ? candidate.missingProofs.map(p => `candidate:${p}`) : [])
      ])];
      outcomeCases.push({
        baselineId: baseline.id, candidateId: candidate.id,
        provider: providerMatched ? baseline.provider : unknown,
        providerMatched, comparable: outcomeComparable,
        excludedReasons,
        baseline: ao, candidate: bo,
        tokenDelta: diffTokens(ao.tokens, bo.tokens, outcomeComparable)
      });
    }
    return { baselineId: baseline.id, candidateId: candidate.id, matches, comparable, baseline: a, candidate: b };
  });
  const base = { arms, cases, compared, excluded: cases.length - compared,
    before: compared ? before : null, after: compared ? after : null,
    reduction: before ? (before - after) / before : null };
  return withOutcomes ? { ...base, outcomes: summarizeOutcomes(outcomeCases) } : base;
}

export function runCli(url, evaluate) {
  if (process.argv[1] && url === pathToFileURL(process.argv[1]).href) {
    console.log(JSON.stringify(evaluate(JSON.parse(readFileSync(process.argv[2], "utf8"))), null, 2));
  }
}

runCli(import.meta.url, input => compareQa(input.pairs ?? input, input.arms,
  input.compareOutcomes ? { compareOutcomes: true } : undefined));
