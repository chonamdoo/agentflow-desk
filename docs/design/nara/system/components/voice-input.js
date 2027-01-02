const NaraVoiceInput = (() => {
  const cases = {
    first: { label: "첫 사용" },
    permission: { label: "마이크 권한" },
    denied: { label: "권한 거부" },
    recording: { label: "녹음 중" },
    ready: { label: "받아쓴 내용" },
  };
  const messages = {
    android: "처리 위치: Android 기기 또는 연결된 음성 서비스 (기기 밖 전송 여부 보장 안 됨)",
    ios: "처리 위치: iOS 음성 인식 (기기 내 전용 미설정 · 기기 밖 전송 가능)",
  };
  const locationText = () => messages[urlParams.get("phone")];
  let accepted = false;
  let allowed = false;

  function initial() {
    if (urlParams.get("recording") === "1") return "recording";
    if (!locationText()) return "intro";
    const sample = urlParams.get("voiceCase");
    if (sample === "permission") return "intro";
    if (["recording", "ready", "denied"].includes(sample)) return sample;
    return allowed ? "recording" : accepted ? "intro" : "first";
  }

  function FirstUse({ close, start, blocked }) {
    if (blocked) return e.jsx(Button, { onClick: close, children: "취소" });
    return e.jsx(NaraDeviceSettings.Confirm, {
      title: "음성 입력",
      label: "시작",
      close,
      act: () => {
        accepted = true;
        start();
      },
      children: e.jsx("p", { children: locationText() }),
    });
  }

  function allow() {
    if (locationText()) allowed = true;
    return "recording";
  }

  return { cases, locationText, initial, FirstUse, allow };
})();
