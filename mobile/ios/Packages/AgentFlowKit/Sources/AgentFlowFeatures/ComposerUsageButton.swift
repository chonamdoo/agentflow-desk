import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ComposerUsageSource: Sendable {
    let profile: RemoteHostProfile
    let repository: any ComposerUsageRepository

    static func sessionID(for target: ComposerModelTarget?, roomID: String?) -> String? {
        if let roomID { return roomID.isEmpty ? nil : "room:\(roomID)" }
        switch target {
        case .session(let id): return id.isEmpty ? nil : id
        case .bot(let id): return id.isEmpty ? nil : "bot:\(id)"
        case nil: return nil
        }
    }

    func identity(for sessionID: String) -> [String] {
        [profile.id, profile.baseURL.absoluteString, profile.environmentId ?? "", sessionID]
    }
}

private struct ComposerUsageKey: EnvironmentKey {
    static let defaultValue: ComposerUsageSource? = nil
}

extension EnvironmentValues {
    var composerUsageSource: ComposerUsageSource? {
        get { self[ComposerUsageKey.self] }
        set { self[ComposerUsageKey.self] = newValue }
    }
}

struct ComposerUsageReading: Sendable {
    var usage: ComposerUsage?
    var stale = false

    func refreshed(using repository: any ComposerUsageRepository, sessionID: String) async -> Self {
        guard let next = try? await repository.fetchContextUsage(sessionID: sessionID) else {
            return Self(usage: usage, stale: usage != nil)
        }
        return Self(usage: next)
    }
}

struct ComposerUsageButton: View {
    let source: ComposerUsageSource
    let id: String
    let busy: Bool
    let wide: Bool
    @Environment(\.colorScheme) private var colorScheme
    @State private var reading = ComposerUsageReading()
    @State private var expanded = false
    @State private var refresh = 0

    private struct Request: Equatable {
        let busy: Bool
        let refresh: Int
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ZStack {
            if let usage = reading.usage {
                let label = usage.percent.map { $0.formatted(.number.precision(.fractionLength(0))) + "%" } ?? "미확인"
                Button {
                    expanded = true
                    refresh += 1
                } label: {
                    HStack(spacing: AgentFlowSpace.u1) {
                        ZStack {
                            Circle().stroke(palette.line2, lineWidth: AgentFlowBorder.thick)
                            if let percent = usage.percent {
                                Circle()
                                    .trim(from: 0, to: min(1, percent / 100))
                                    .stroke(palette.ring, lineWidth: AgentFlowBorder.thick)
                                    .rotationEffect(.degrees(-90))
                            }
                        }
                        .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                        if wide && usage.percent != nil {
                            Text(label).font(AgentFlowFont.xxs).lineLimit(1)
                        }
                    }
                    .frame(minWidth: ComposerLayoutMetrics.buttonTouchTarget, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("컨텍스트")
                .accessibilityValue(label)
                .accessibilityIdentifier("composer-usage")
                .popover(isPresented: $expanded) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        Text("컨텍스트 · \(label)").font(.headline)
                        if reading.stale {
                            Text("새로고침하지 못해 이전 사용량을 표시합니다.").font(.footnote)
                        }
                        LabeledContent("사용한 토큰", value: usage.usageStatus == "observed" ? usage.usedTokens?.formatted() ?? "—" : "—")
                        LabeledContent("남은 토큰", value: usage.usageStatus == "observed" ? usage.remainingTokens?.formatted() ?? "—" : "—")
                        LabeledContent("전체 토큰", value: usage.contextWindowTokens?.formatted() ?? "—")
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(idealWidth: AgentFlowComponentSize.composerPanel)
                    .presentationDetents([.medium])
                }
            }
        }
        .task(id: Request(busy: busy, refresh: refresh)) {
            guard !busy || expanded else { return }
            let next = await reading.refreshed(using: source.repository, sessionID: id)
            guard !Task.isCancelled else { return }
            reading = next
        }
    }
}
