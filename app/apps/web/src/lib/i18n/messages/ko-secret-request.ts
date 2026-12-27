import type { enSecretRequest } from "./en-secret-request";

export const koSecretRequest: Record<keyof typeof enSecretRequest, string> = {
  "secretRequest.aria": "비밀 값 요청",
  "secretRequest.genericTitle": "AI가 비밀 값을 요청했어요",
  "secretRequest.openSetup": "설정 페이지 열기",
  "secretRequest.openTitle": "설정 페이지를 열까요?",
  "secretRequest.openBody": "브라우저에서 {url} 주소를 열어요.",
  "secretRequest.open": "열기",
  "secretRequest.cancel": "취소",
  "secretRequest.optional": "(선택)",
  "secretRequest.show": "{label} 보기",
  "secretRequest.expiry": "24시간 후 자동 만료 · 암호화 저장",
  "secretRequest.save": "보안 저장",
  "secretRequest.decline": "거절",
  "secretRequest.status.saved": "보안 저장됨 · 원문 비공개",
  "secretRequest.status.declined": "거절됨",
  "secretRequest.status.cancelled": "요청 종료됨",
  "secretRequest.status.timed_out": "시간 초과",
  "secretRequest.lock.owner":
    "이 비밀 값은 소유자만 넣을 수 있어요. 소유자의 기기에서 넣어 주세요.",
  "secretRequest.lock.readonly":
    "이 기기는 보기만 할 수 있어요. 비밀 값은 허용한 기기에서 넣어 주세요.",
  "secretRequest.lock.replayed":
    "지난 기록에서 다시 보여 준 요청이에요. 필요하면 AI에게 다시 요청해 달라고 해 주세요.",
  "secretRequest.error.notFound": "이 요청이 더는 없어요.",
  "secretRequest.error.alreadyAnswered": "이미 답한 요청이에요.",
  "secretRequest.error.agentStopped":
    "AI가 멈춰서 요청이 끝났어요. 필요하면 AI에게 다시 요청해 달라고 해 주세요.",
  "secretRequest.error.expired":
    "시간이 지나 요청이 끝났어요. 필요하면 AI에게 다시 요청해 달라고 해 주세요.",
  "secretRequest.error.invalid": "값을 확인하고 다시 넣어 주세요. 적은 값은 지웠어요.",
  "secretRequest.error.storeFailed": "저장하지 못했어요. 적은 값은 지웠으니 다시 넣어 주세요.",
  "secretRequest.error.network":
    "연결이 끊겨 답이 전해졌는지 확인하지 못했어요. 적은 값은 지웠어요.",
  "secretRequest.error.load": "비밀 값 요청을 불러오지 못했어요",
  "secretRequest.error.loadHint": "AI가 답을 기다리고 있을 수 있어요.",
  "secretRequest.setting.label": "모바일에서 비밀 값 넣기 허용",
  "secretRequest.setting.help":
    "대화에서 AI가 비밀 값을 요청하면 연결한 휴대폰에서도 넣을 수 있어요. 읽기 전용으로 연결한 휴대폰에서는 안 돼요.",
};
