export function afPendingMessage(op: string): string {
  if (op === "hold" || op === "hold-global") return "보류 변경이 접수되었습니다 (조정 대기 중)";
  if (op === "reconcile") return "정리할 작업이 남아 있습니다.";
  return "취소가 접수되었습니다 (정리 대기 중)";
}
