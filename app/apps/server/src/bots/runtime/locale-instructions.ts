import { createHash } from "node:crypto";

export const KO_UI_LOCALE_INSTRUCTIONS_BLOCK = [
  "## 응답 언어 및 작성 기준 (UI 언어: 한국어)",
  "- 결론부터 먼저 밝히고, 직역투가 없는 쉬운 한국어로 간결하게 작성합니다.",
  "- 확인한 사실(`verifiedScope`), 제약 사항, 확인하지 못한 범위(`unverifiedScope`)를 분명히 구분하고 추측을 사실처럼 쓰지 않습니다.",
  "- 어색한 한자어 번역(공급자·제어기·병합·유휴·금고 등)과 사용자를 가리키는 '당신' 호칭을 쓰지 않습니다.",
  "- 파일 경로, 실행 명령, 식별자(`af`, `run.done`, `PR`, `CI`, `Diff`, `sha`, `TTL`, `epoch`, `guard` 등)와 개발 용어(프로바이더, 컨트롤러, 머지, 시크릿)는 원문 그대로 유지합니다.",
].join("\n");

const KO_UI_LOCALE_BLOCK_SHA256 = createHash("sha256")
  .update(KO_UI_LOCALE_INSTRUCTIONS_BLOCK, "utf8")
  .digest("hex");

export interface AppliedUiLocaleInstructions {
  readonly instructionsMd: string | undefined;
  readonly localeBlockSha256: string | null;
}

export function applyUiLocaleInstructions(
  baseInstructionsMd: string | undefined,
  language: string | undefined,
): AppliedUiLocaleInstructions {
  if (language !== "ko") {
    return {
      instructionsMd: baseInstructionsMd,
      localeBlockSha256: null,
    };
  }
  if (!baseInstructionsMd || baseInstructionsMd.trim().length === 0) {
    return {
      instructionsMd: KO_UI_LOCALE_INSTRUCTIONS_BLOCK,
      localeBlockSha256: KO_UI_LOCALE_BLOCK_SHA256,
    };
  }
  if (baseInstructionsMd.includes(KO_UI_LOCALE_INSTRUCTIONS_BLOCK)) {
    return {
      instructionsMd: baseInstructionsMd,
      localeBlockSha256: KO_UI_LOCALE_BLOCK_SHA256,
    };
  }
  return {
    instructionsMd: `${baseInstructionsMd}\n\n${KO_UI_LOCALE_INSTRUCTIONS_BLOCK}`,
    localeBlockSha256: KO_UI_LOCALE_BLOCK_SHA256,
  };
}
