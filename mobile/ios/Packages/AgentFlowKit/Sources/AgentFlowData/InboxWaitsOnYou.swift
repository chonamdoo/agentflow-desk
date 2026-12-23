extension InboxItemDTO {
    private static let answerKinds: Set<String> = ["question", "approval", "spec_approval", "setup_change", "conflict", "triage"]
    private static let actNotifies: Set<String> = ["needs_you", "failure"]

    var waitsOnYou: Bool {
        if Self.answerKinds.contains(kind) { return true }
        return priority == "high" && Self.actNotifies.contains(notify ?? "needs_you")
    }
}
