import Foundation

public enum HomeDraftTargetKey: Sendable, Equatable, Hashable {
    case home
    case project(String)
    case bot(String)
    case room(String)

    public static func forHomeSelection(projectId: String?) -> HomeDraftTargetKey {
        guard let trimmed = projectId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return .home
        }
        return .project(trimmed)
    }
}

public struct ComposerDraftSnapshot: Sendable, Equatable {
    public var text: String
    public var attachments: [ChatAttachmentDraft]
    public var attachedMaterial: AttachedMaterialDraft?

    public var hasContent: Bool {
        !text.isEmpty || !attachments.isEmpty
    }

    public var hasDraftState: Bool {
        hasContent || attachedMaterial != nil
    }

    public init(
        text: String = "",
        attachments: [ChatAttachmentDraft] = [],
        attachedMaterial: AttachedMaterialDraft? = nil
    ) {
        self.text = text
        self.attachments = attachments
        self.attachedMaterial = attachedMaterial
    }

    public static let empty = ComposerDraftSnapshot()
}

public struct PendingComposerSubmission: Sendable, Equatable {
    public let sendToken: Int?
    public let text: String
    public let attachmentIds: Set<String>
    public let materialRef: MaterialRef?
    public let sentDefaultReset: Bool
    public let sentModel: ComposerModel?

    public init(
        sendToken: Int? = nil,
        text: String,
        attachmentIds: Set<String>,
        materialRef: MaterialRef? = nil,
        sentDefaultReset: Bool = false,
        sentModel: ComposerModel? = nil
    ) {
        self.sendToken = sendToken
        self.text = text
        self.attachmentIds = attachmentIds
        self.materialRef = materialRef
        self.sentDefaultReset = sentDefaultReset
        self.sentModel = sentModel
    }

    public func reconciling(_ draft: ComposerDraftSnapshot) -> ComposerDraftSnapshot {
        let matchesText = draft.text == text || draft.text.trimmingCharacters(in: .whitespacesAndNewlines) == text
        let remainingText = matchesText ? "" : draft.text
        let remainingAttachments = draft.attachments.filter { !attachmentIds.contains($0.id) }
        let remainingMaterial: AttachedMaterialDraft?
        if let sentRef = materialRef, draft.attachedMaterial?.ref == sentRef {
            remainingMaterial = nil
        } else {
            remainingMaterial = draft.attachedMaterial
        }
        return ComposerDraftSnapshot(
            text: remainingText,
            attachments: remainingAttachments,
            attachedMaterial: remainingMaterial
        )
    }
}

public struct TargetDraftStore: Sendable, Equatable {
    private var storage: [HomeDraftTargetKey: ComposerDraftSnapshot]

    public init(storage: [HomeDraftTargetKey: ComposerDraftSnapshot] = [:]) {
        self.storage = storage
    }

    public func draft(for target: HomeDraftTargetKey) -> ComposerDraftSnapshot {
        storage[target] ?? .empty
    }

    public mutating func setDraft(_ snapshot: ComposerDraftSnapshot, for target: HomeDraftTargetKey) {
        if snapshot.hasDraftState {
            storage[target] = snapshot
        } else {
            storage.removeValue(forKey: target)
        }
    }

    public mutating func updateText(_ text: String, for target: HomeDraftTargetKey) {
        var current = draft(for: target)
        current.text = text
        setDraft(current, for: target)
    }

    public mutating func updateAttachments(_ attachments: [ChatAttachmentDraft], for target: HomeDraftTargetKey) {
        var current = draft(for: target)
        current.attachments = attachments
        setDraft(current, for: target)
    }

    public mutating func clear(for target: HomeDraftTargetKey) {
        storage.removeValue(forKey: target)
    }

    public var nonEmptyTargets: Set<HomeDraftTargetKey> {
        Set(storage.keys)
    }
}

public struct StarterDraftUndoSnapshot: Sendable, Equatable {
    public let target: HomeDraftTargetKey
    public let previousText: String
    public let appliedText: String
    public let appliedAttachmentIds: [String]

    public init(
        target: HomeDraftTargetKey,
        previousText: String,
        appliedText: String,
        appliedAttachmentIds: [String]
    ) {
        self.target = target
        self.previousText = previousText
        self.appliedText = appliedText
        self.appliedAttachmentIds = appliedAttachmentIds
    }

    public func canUndo(currentTarget: HomeDraftTargetKey, currentDraft: ComposerDraftSnapshot) -> Bool {
        currentTarget == target
            && currentDraft.text == appliedText
            && currentDraft.attachments.map(\.id) == appliedAttachmentIds
    }
}

public enum StarterApplyMode: Sendable, Equatable {
    case fill
    case append
    case replace
}

public struct StarterDraftApplication: Sendable, Equatable {
    public let nextDraft: ComposerDraftSnapshot
    public let cursorOffset: Int
    public let undo: StarterDraftUndoSnapshot?
    public let triggersSend: Bool

    public init(
        nextDraft: ComposerDraftSnapshot,
        cursorOffset: Int,
        undo: StarterDraftUndoSnapshot?,
        triggersSend: Bool = false
    ) {
        self.nextDraft = nextDraft
        self.cursorOffset = cursorOffset
        self.undo = undo
        self.triggersSend = triggersSend
    }
}

public struct StarterDraftConfirmation: Sendable, Equatable {
    public let pendingPrompt: String
    public let previewText: String
    public let hasText: Bool
    public let attachmentCount: Int

    public init(
        pendingPrompt: String,
        previewText: String,
        hasText: Bool,
        attachmentCount: Int
    ) {
        self.pendingPrompt = pendingPrompt
        self.previewText = previewText
        self.hasText = hasText
        self.attachmentCount = attachmentCount
    }
}

public enum StarterDraftResolution: Sendable, Equatable {
    case applied(StarterDraftApplication)
    case needsConfirmation(StarterDraftConfirmation)
}

public enum HomeStarterDraftEngine {
    public static let previewMaxCharacters = 140

    public static func previewText(for existingText: String) -> String {
        guard existingText.count > previewMaxCharacters else {
            return existingText
        }
        return "\(existingText.prefix(previewMaxCharacters))…"
    }

    public static func applyText(
        existingText: String,
        prompt: String,
        mode: StarterApplyMode
    ) -> (text: String, cursorOffset: Int) {
        let updated: String
        switch mode {
        case .append:
            updated = existingText.isEmpty ? prompt : "\(existingText)\n\(prompt)"
        case .fill, .replace:
            updated = prompt
        }
        return (text: updated, cursorOffset: updated.count)
    }

    public static func evaluateTap(
        prompt: String,
        target: HomeDraftTargetKey,
        currentDraft: ComposerDraftSnapshot,
        legacyAutoSendPreference: Bool = false
    ) -> StarterDraftResolution {
        _ = legacyAutoSendPreference
        if currentDraft.hasContent {
            return .needsConfirmation(
                StarterDraftConfirmation(
                    pendingPrompt: prompt,
                    previewText: previewText(for: currentDraft.text),
                    hasText: !currentDraft.text.isEmpty,
                    attachmentCount: currentDraft.attachments.count
                )
            )
        }
        let applied = applyText(existingText: "", prompt: prompt, mode: .fill)
        return .applied(
            StarterDraftApplication(
                nextDraft: ComposerDraftSnapshot(text: applied.text, attachments: currentDraft.attachments),
                cursorOffset: applied.cursorOffset,
                undo: nil,
                triggersSend: false
            )
        )
    }

    public static func confirm(
        mode: StarterApplyMode,
        prompt: String,
        target: HomeDraftTargetKey,
        currentDraft: ComposerDraftSnapshot
    ) -> StarterDraftApplication {
        let applied = applyText(existingText: currentDraft.text, prompt: prompt, mode: mode)
        let nextDraft = ComposerDraftSnapshot(text: applied.text, attachments: currentDraft.attachments)
        let undo = StarterDraftUndoSnapshot(
            target: target,
            previousText: currentDraft.text,
            appliedText: applied.text,
            appliedAttachmentIds: currentDraft.attachments.map(\.id)
        )
        return StarterDraftApplication(
            nextDraft: nextDraft,
            cursorOffset: applied.cursorOffset,
            undo: undo,
            triggersSend: false
        )
    }

    public static func undo(
        snapshot: StarterDraftUndoSnapshot,
        target: HomeDraftTargetKey,
        currentDraft: ComposerDraftSnapshot
    ) -> (restoredDraft: ComposerDraftSnapshot, cursorOffset: Int)? {
        guard snapshot.canUndo(currentTarget: target, currentDraft: currentDraft) else {
            return nil
        }
        let restored = ComposerDraftSnapshot(
            text: snapshot.previousText,
            attachments: currentDraft.attachments
        )
        return (restoredDraft: restored, cursorOffset: restored.text.count)
    }
}
