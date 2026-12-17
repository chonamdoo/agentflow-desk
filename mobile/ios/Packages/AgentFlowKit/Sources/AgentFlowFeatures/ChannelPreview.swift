import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ChannelPreviewScope: Hashable {
    let directory: DirectoryScope
    let channel: String
}

struct ChannelPreview {
    enum Stage { case manage, confirmDisconnect, finished }
    enum Result { case message, unverified }

    struct Input: Equatable {
        var sender = ""
        var channel = ""
        var message = ""

        var ready: Bool {
            [sender, channel, message].allSatisfy { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        }
    }

    private(set) var stage = Stage.manage
    var project = ""
    var bot = ""
    var ticketVisible = false
    var input = Input() {
        didSet { if input != oldValue { result = nil } }
    }
    private(set) var result: Result?

    mutating func requestDisconnect() {
        if stage == .manage { stage = .confirmDisconnect }
    }

    mutating func cancelDisconnect() {
        if stage == .confirmDisconnect { stage = .manage }
    }

    mutating func finishDisconnect() {
        if stage == .confirmDisconnect { stage = .finished }
    }

    mutating func preview(_ choice: Result) {
        result = input.ready ? choice : nil
    }
}

private extension View {
    func channelPrimaryAction(_ palette: AgentFlowPalette) -> some View {
        buttonStyle(.borderedProminent)
            .buttonBorderShape(.roundedRectangle(radius: AgentFlowRadius.sm))
            .controlSize(.large)
            .tint(palette.accent)
            .foregroundStyle(palette.actionInk)
    }
}

private struct PreviewNotice: View {
    let text: String
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        Text(verbatim: text)
            .font(.footnote)
            .foregroundStyle(palette.fg2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(AgentFlowSpace.u3)
            .background(palette.accentTint, in: RoundedRectangle(cornerRadius: AgentFlowRadius.sm))
    }
}

private struct PreviewField<Content: View>: View {
    let title: String
    @ViewBuilder let content: () -> Content
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xs)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Text(title).font(.footnote.weight(.semibold))
            content()
                .font(.subheadline)
                .textFieldStyle(.plain)
                .urlInputTraits()
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                .background(palette.bg, in: shape)
                .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline).allowsHitTesting(false))
        }
    }
}

private struct PreviewPicker: View {
    let title: String
    @Binding var selection: String
    let options: [(id: String, title: String)]

    var body: some View {
        PreviewField(title: title) {
            Menu {
                Picker(title, selection: $selection) {
                    ForEach(options, id: \.id) { option in
                        Text(verbatim: option.title).tag(option.id)
                    }
                }
            } label: {
                HStack {
                    Text(verbatim: options.first(where: { $0.id == selection })?.title ?? "선택")
                    Spacer()
                    Image(systemName: "chevron.down").font(.footnote)
                }
                .frame(minHeight: AgentFlowComponentSize.composerButton)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(title)
            .accessibilityValue(options.first(where: { $0.id == selection })?.title ?? "선택")
        }
    }
}

struct ChannelManagementPreview: View {
    let account: ConnectorHealthSummary
    let projects: [ProjectSummary]
    let bots: [BotSummary]
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dismiss) private var dismiss
    @State private var preview = ChannelPreview()
    @State private var testing = false
    private var confirming: Bool { preview.stage == .confirmDisconnect }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        ZStack {
            Rectangle().fill(.ultraThinMaterial).ignoresSafeArea()
            ViewThatFits(in: .vertical) {
                panel.fixedSize(horizontal: false, vertical: true)
                ScrollView { panel }
            }
            .frame(maxWidth: AgentFlowComponentSize.composerMaxWidth)
            .padding(AgentFlowSpace.u3)
            .foregroundStyle(palette.fg)
        }
        .font(.subheadline)
        .tint(palette.accent)
    }

    private var panel: some View {
        VStack(spacing: 0) {
            HStack {
                Text(confirming ? "연결을 해제할까요?" : "연결 관리")
                    .font(.headline).accessibilityAddTraits(.isHeader)
                Spacer()
                Button { dismiss() } label: {
                    Image(systemName: "xmark").frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                }.accessibilityLabel("미리보기 닫기")
            }
            .padding(.horizontal, AgentFlowLayout.connectionCardInset)
            .padding(.vertical, AgentFlowSpace.u1_5)
            Divider()
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
                HStack {
                    Image(systemName: "link")
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .agentFlowCard(elevated: false, cornerRadius: AgentFlowRadius.sm)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text(verbatim: account.kindDisplayKo).font(.headline)
                        Text(verbatim: account.accountLabel ?? account.label).font(.footnote).foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg2)
                    }
                    Spacer()
                    Text("예시 연결").font(.footnote.weight(.semibold))
                }
                if confirming {
                    PreviewNotice(text: ChannelIndex.Entry.channel(account).status == .active
                        ? "해제하면 이 연결을 사용하는 봇은 해당 도구를 쓸 수 없습니다. 이 예시는 실제 계정에 영향을 주지 않습니다."
                        : "현재 활성 연결이 아닙니다. 연결된 계정을 해제하면 봇이 해당 도구를 쓸 수 없습니다. 여기서는 예시만 닫습니다.")
                    Button { preview.cancelDisconnect() } label: {
                        Label("관리로 돌아가기", systemImage: "arrow.left").frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton)
                    }
                } else {
                    management
                }
                Divider()
                HStack {
                    Spacer()
                    Button {
                        if confirming { preview.cancelDisconnect() } else { dismiss() }
                    } label: {
                        Text("취소")
                            .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.composerButton)
                            .contentShape(Rectangle())
                    }
                    if confirming {
                        Button("예시 연결 해제") {
                            preview.finishDisconnect()
                            dismiss()
                        }.channelPrimaryAction(AgentFlowPalette.resolved(for: scheme))
                    } else {
                        Button("미리보기 완료") { dismiss() }.channelPrimaryAction(AgentFlowPalette.resolved(for: scheme))
                    }
                }
            }
            .padding(.horizontal, AgentFlowLayout.connectionCardInset)
            .padding(.vertical, AgentFlowSpace.u3_5)
        }.agentFlowCard(cornerRadius: AgentFlowRadius.lg)
    }

    private var management: some View {
        Group {
            Text("실제 계정 · \(account.stateLabelKo)").font(.footnote).foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg2)
            PreviewPicker(title: "사용할 프로젝트", selection: $preview.project, options: [("", "홈")] + projects.map { ($0.id, $0.name) })
            PreviewPicker(title: "사용할 봇", selection: $preview.bot, options: [("", "연결 안 함")] + bots.map { ($0.id, $0.displayName) })
            PreviewNotice(text: "외부 메시지는 따로 읽고 발송 전 소유자 승인이 필요합니다.")
            DisclosureGroup("연결 방식") {
                Text(verbatim: account.transportLabelKo)
            }
            HStack {
                Button("연결 테스트 안내") { testing.toggle() }.buttonStyle(.bordered).controlSize(.large)
                Spacer()
                Button { preview.requestDisconnect() } label: {
                    Text("연결 해제")
                        .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.composerButton)
                        .contentShape(Rectangle())
                }
            }
            if testing { Text("실제 연결 테스트는 데스크톱에서 진행하세요.").font(.footnote) }
            Text("예시 연결입니다. 실제 계정에는 영향이 없습니다.").font(.footnote).foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg2)
        }
    }
}

struct TicketPreview: View {
    @Environment(\.colorScheme) private var scheme
    @State private var preview = ChannelPreview()

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text("채널 ActionTicket").font(.subheadline.weight(.semibold))
                    Text("지정한 발신자가 한 번 사용할 수 있습니다.").font(.caption).foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg2)
                }
                Spacer()
                Button(preview.ticketVisible ? "예시 티켓 폐기" : "발급 미리보기") { preview.ticketVisible.toggle() }
                    .buttonStyle(.bordered).controlSize(.large).font(.footnote.weight(.semibold))
            }
            .padding(AgentFlowSpace.u3_5).agentFlowCard(elevated: false, cornerRadius: AgentFlowRadius.md)
            if preview.ticketVisible {
                PreviewNotice(text: "예시 티켓 · 사용 전 · 실제 코드는 발급하지 않았습니다.")
            }
        }
    }
}

struct InboundPreview: View {
    @Environment(\.colorScheme) private var scheme
    let scope: DirectoryScope
    let channels: [ChannelIndex.Entry]
    let find: (ChannelIndex.Entry?) -> Void
    @State private var selected = ""

    var body: some View {
        let current = channels.first(where: { $0.id == selected }) ?? channels.first
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("웹훅 및 테스트").font(.headline)
            HStack {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text("웹훅 주소와 서명").font(.footnote.weight(.semibold))
                    Text("주소와 서명은 데스크톱에서 확인하세요.").font(.caption).foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg2)
                }
                Spacer()
                Button("연결 찾기") { find(current) }.buttonStyle(.bordered).controlSize(.large)
            }
            Divider()
            if let current {
                PreviewPicker(title: "채널", selection: Binding(get: { current.id }, set: { selected = $0 }), options: channels.map {
                    let label = $0.detail.hasPrefix($0.name + " · ") ? $0.detail : "\($0.name) · \($0.detail)"
                    return ($0.id, $0.source == .desk ? label : "\($0.name) · 예시")
                })
                MessagePreview().id(ChannelPreviewScope(directory: scope, channel: current.id))
            } else {
                Text("연결 탐색에서 계정을 확인하세요.")
            }
        }
        .font(.subheadline)
        .padding(AgentFlowSpace.u3_5).agentFlowCard(elevated: false, cornerRadius: AgentFlowRadius.md)
    }
}

private struct MessagePreview: View {
    @Environment(\.colorScheme) private var scheme
    @State private var preview = ChannelPreview()
    private enum Field: Hashable { case sender, channel, message }
    @FocusState private var focused: Field?

    var body: some View {
        Group {
            PreviewField(title: "발신자 ID") {
                TextField("발신자 ID", text: $preview.input.sender).focused($focused, equals: .sender)
                    .accessibilityIdentifier("channel-sender")
                    .submitLabel(.next)
                    .onSubmit { focused = .channel }
            }
            PreviewField(title: "채널 ID") {
                TextField("채널 ID", text: $preview.input.channel).focused($focused, equals: .channel)
                    .accessibilityIdentifier("channel-id")
                    .submitLabel(.next)
                    .onSubmit { focused = .message }
            }
            PreviewField(title: "수신 메시지") {
                TextField("수신 메시지", text: $preview.input.message, axis: .vertical)
                    .lineLimit(3...6).focused($focused, equals: .message)
                    .accessibilityIdentifier("channel-message")
                    #if os(iOS)
                    .toolbar {
                        ToolbarItemGroup(placement: .keyboard) {
                            Spacer()
                            Button("입력 완료") { focused = nil }
                        }
                    }
                    #endif
            }
            HStack {
                Button("메시지 미리보기") {
                    focused = nil
                    preview.preview(.message)
                }.buttonStyle(.bordered)
                Spacer()
                Button("허용 여부 확인") {
                    focused = nil
                    preview.preview(.unverified)
                }.channelPrimaryAction(AgentFlowPalette.resolved(for: scheme))
            }
            .controlSize(.large).font(.footnote.weight(.semibold)).disabled(!preview.input.ready)
            switch preview.result {
            case .message:
                PreviewNotice(text: "\(preview.input.sender) → \(preview.input.channel)\n\(preview.input.message)\n이 기기의 미리보기입니다. 전송하지 않습니다.")
            case .unverified:
                PreviewNotice(text: "확인 불가 · 신뢰하는 발신자 정보는 데스크톱에서 확인하세요.")
            case nil:
                Text("이 기기의 미리보기입니다. 전송하지 않습니다.").font(.caption).foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg2)
            }
        }
    }
}
