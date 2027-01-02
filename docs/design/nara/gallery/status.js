function usageAccounts(example) {
  if (urlParams.get("accountSetup") === "empty") return providerNames.map(() => []);
  if (UsageTime.active) return UsageTime.accounts();
  const accounts = m1();
  if (example) example.remaining.forEach((value, index) => { accounts[0][index][2] = value; });
  return accounts;
}
function useGalleryReleases() {
  const cases = {
    updateApp: "app", updateTools: "cli", updateQuiet: "current", updateUnknown: "failed",
    updateEntry: "both", updates: "both", updateConfirm: "both", action221: "both", action229: "both",
  };
  const preset = urlParams.get("updateState") ?? cases[currentScreen] ?? "unknown";
  return UpdateStatus.useCenter({
    example: UpdateStatus.samples[preset] || UpdateStatus.samples.unknown,
    edge: urlParams.get("state") === "edge",
    platform: currentScreen === "action221" || urlParams.has("web") ? "web" : urlParams.get("phone") || "mac",
    confirm: currentScreen === "updateConfirm",
  });
}
