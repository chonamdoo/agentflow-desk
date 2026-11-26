import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

/// 증거 tab root: every `af` run on the board, newest evidence one tap away.
public struct EvidenceListView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let board: BoardStore
    private let connection: ConnectionStore
    private let onOpen: (BoardCard) -> Void
    private let onPair: () -> Void

    public init(board: BoardStore, connection: ConnectionStore, onOpen: @escaping (BoardCard) -> Void, onPair: @escaping () -> Void) {
        self.board = board
        self.connection = connection
        self.onOpen = onOpen
        self.onPair = onPair
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let runs = board.state.cards.filter { if case .afRun = $0.origin { return true } else { return false } }
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if connection.state.activeProfile == nil {
                    EmptyStateCard(title: "연결된 Desk가 없습니다", detail: "기기를 연결하면 run별 Diff와 증거를 볼 수 있습니다.", actionTitle: "기기 연결", action: onPair)
                } else if runs.isEmpty {
                    EmptyStateCard(title: "증거가 있는 run이 없습니다", detail: "af run이 진행되면 Diff와 시각 증거가 여기에 올라옵니다.")
                }
                ForEach(runs) { card in
                    Button {
                        onOpen(card)
                    } label: {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(card.title).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                            if let run = card.runId {
                                Text(run).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                            }
                            CardStateBadge(state: card.cardState)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                        .agentFlowCard()
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
        }
        .refreshable { board.send(.load) }
        .screenBackground(palette)
        .navigationTitle("증거")
    }
}

/// Diff and evidence for one run. Verified status comes from the ledger's card_state only.
public struct EvidenceDetailView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let evidence: EvidenceStore
    private let card: BoardCard
    private let authenticate: () async -> Bool
    private let loadImage: (VisualEvidenceItem) async throws -> Data
    @State private var unlocked = false
    @State private var lockMessage: String?

    public init(
        evidence: EvidenceStore,
        card: BoardCard,
        authenticate: @escaping () async -> Bool,
        loadImage: @escaping (VisualEvidenceItem) async throws -> Data
    ) {
        self.evidence = evidence
        self.card = card
        self.authenticate = authenticate
        self.loadImage = loadImage
    }

    /// Evidence is fetched only after Face ID succeeds for this run.
    private func unlock() async {
        guard !unlocked else { return }
        if await authenticate() {
            unlocked = true
            lockMessage = nil
            evidence.send(.open(card))
        } else {
            lockMessage = "Face ID 확인이 끝나지 않았습니다. 다시 시도해 주세요."
        }
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = evidence.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if state.isLoading && state.evidence == nil {
                    ProgressView().frame(maxWidth: .infinity)
                }
                if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "증거를 불러오지 못했습니다", detail: error)
                }
                if !unlocked {
                    InlineNotice(tone: .needs, icon: "faceid", title: "Face ID로 열 수 있습니다", detail: lockMessage ?? "Diff와 증거는 Face ID로 확인한 뒤에만 보여 줍니다.")
                    Button { Task { await unlock() } } label: {
                        Label("Face ID로 열기", systemImage: "faceid")
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                }
                if unlocked, let item = state.evidence {
                    header(item, palette: palette)
                    diffSection(item, state: state, palette: palette)
                    visualSection(item, palette: palette)
                    factsSection(item, palette: palette)
                    actionsSection(item, state: state, palette: palette)
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .screenBackground(palette)
        .navigationTitle(card.title)
        .task { await unlock() }
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }

    private func header(_ item: RunEvidence, palette: AgentFlowPalette) -> some View {
        HStack {
            CardStateBadge(state: item.cardState)
            Text("+\(item.totalAdditions) −\(item.totalDeletions)")
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(palette.fg3)
            Spacer(minLength: 0)
        }
    }

    @ViewBuilder
    private func diffSection(_ item: RunEvidence, state: EvidenceState, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            ForEach(DiffLayout.allCases, id: \.self) { layout in
                FilterChip(title: layout.rawValue, isSelected: state.layout == layout) {
                    evidence.send(.setLayout(layout))
                }
            }
        }
        if item.diffFiles.isEmpty {
            EmptyStateCard(title: "Diff가 없습니다", detail: "이 run에 연결된 세션이 없거나 변경된 파일이 없습니다.")
        }
        ForEach(item.diffFiles) { file in
            let diffShape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text(file.path).font(AgentFlowFont.monoSmall.weight(.semibold)).foregroundStyle(palette.fg)
                    Spacer(minLength: 0)
                    diffStatChip("+\(file.additions)", color: palette.diffAdd)
                    diffStatChip("−\(file.deletions)", color: palette.diffDel)
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.vertical, 9)
                .background(palette.s1)
                Rectangle().fill(palette.line).frame(height: 1)
                ScrollView(.horizontal, showsIndicators: false) {
                    if state.layout == .unified {
                        unified(file.lines, palette: palette)
                    } else {
                        split(file.lines, palette: palette)
                    }
                }
            }
            .background(diffShape.fill(palette.sunk))
            .clipShape(diffShape)
            .overlay(diffShape.strokeBorder(palette.line, lineWidth: 1))
        }
    }

    private func diffStatChip(_ text: String, color: Color) -> some View {
        Text(text)
            .font(AgentFlowFont.monoXxs)
            .foregroundStyle(color)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(Capsule(style: .continuous).fill(color.opacity(0.13)))
            .overlay(Capsule(style: .continuous).strokeBorder(color.opacity(0.26), lineWidth: 1))
    }

    private func unified(_ lines: [DiffHunkLine], palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(lines) { line in
                HStack(spacing: 6) {
                    Text(line.newLine.map(String.init) ?? line.oldLine.map(String.init) ?? "")
                        .frame(width: 32, alignment: .trailing)
                        .foregroundStyle(palette.fg4)
                    Text(marker(line.kind) + line.text)
                        .foregroundStyle(lineForeground(line.kind, palette: palette))
                }
                .font(AgentFlowFont.monoSmall)
                .padding(.horizontal, 8)
                .padding(.vertical, 2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(background(line.kind, palette: palette))
            }
        }
    }

    private func split(_ lines: [DiffHunkLine], palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top, spacing: 0) {
            column(lines, side: .old, palette: palette)
            Divider().overlay(palette.line)
            column(lines, side: .new, palette: palette)
        }
    }

    private enum Side { case old, new }

    private func column(_ lines: [DiffHunkLine], side: Side, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(lines) { line in
                let shown = line.kind == .context || (side == .old ? line.kind == .deletion : line.kind == .addition)
                HStack(spacing: 6) {
                    Text(shown ? (side == .old ? line.oldLine : line.newLine).map(String.init) ?? "" : "")
                        .frame(width: 32, alignment: .trailing)
                        .foregroundStyle(palette.fg4)
                    Text(shown ? line.text : " ")
                        .foregroundStyle(shown ? lineForeground(line.kind, palette: palette) : palette.fg)
                }
                .font(AgentFlowFont.monoSmall)
                .padding(.horizontal, 8)
                .padding(.vertical, 2)
                .frame(minWidth: 180, alignment: .leading)
                .background(shown ? background(line.kind, palette: palette) : Color.clear)
            }
        }
    }

    private func marker(_ kind: DiffHunkLine.Kind) -> String {
        switch kind {
        case .addition: return "+ "
        case .deletion: return "− "
        case .context: return "  "
        }
    }

    private func lineForeground(_ kind: DiffHunkLine.Kind, palette: AgentFlowPalette) -> Color {
        switch kind {
        case .addition: return palette.diffAdd
        case .deletion: return palette.diffDel
        case .context: return palette.fg
        }
    }

    private func background(_ kind: DiffHunkLine.Kind, palette: AgentFlowPalette) -> Color {
        switch kind {
        case .addition: return palette.diffAdd.opacity(0.14)
        case .deletion: return palette.diffDel.opacity(0.14)
        case .context: return Color.clear
        }
    }

    @ViewBuilder
    private func visualSection(_ item: RunEvidence, palette: AgentFlowPalette) -> some View {
        SectionHeading(text: "시각 증거")
        if item.visualItems.isEmpty {
            EmptyStateCard(title: "시각 증거가 없습니다", detail: "서버에 기록된 이미지 증거가 없습니다.")
        } else {
            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible())], spacing: AgentFlowSpace.u2) {
                ForEach(item.visualItems) { visual in
                    VStack(alignment: .leading, spacing: 4) {
                        EvidenceImageView(item: visual, load: loadImage)
                        Text(visual.kind).font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg)
                        Text("sha256 \(visual.shaPrefix)").font(AgentFlowFont.monoSmall).foregroundStyle(palette.sealed)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, minHeight: 72, alignment: .leading)
                    .agentFlowCard()
                }
            }
        }
    }

    private func factsRows(_ item: RunEvidence) -> [(String, String)] {
        var rows: [(String, String)] = [("afRunId", item.runId)]
        if let pr = item.pullRequest { rows.append(("headCommitSha", String(pr.sha.prefix(12)))) }
        rows.append(("상태", item.isRunDoneVerified ? "VERIFIED" : "검증 전"))
        return rows
    }

    private func factsSection(_ item: RunEvidence, palette: AgentFlowPalette) -> some View {
        let facts = factsRows(item).map { AuthorityFact(label: $0.0, value: $0.1) }
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            AuthoritySummaryCard(
                summary: AuthoritySummary(
                    title: item.isRunDoneVerified ? "run.done VERIFIED" : "run.done",
                    runId: item.runId,
                    cardState: item.cardState,
                    sha256: "",
                    facts: facts
                )
            )
            if !item.isRunDoneVerified {
                Text("서버가 run.done을 확인하기 전에는 완료로 표시하지 않습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
    }

    @ViewBuilder
    private func actionsSection(_ item: RunEvidence, state: EvidenceState, palette: AgentFlowPalette) -> some View {
        if let result = state.lastResult {
            HStack(spacing: 8) {
                if let code = result.afExit { ExitCodeBadge(exitCode: code) } else { Text("exit \(result.exitCode)").font(AgentFlowFont.monoSmall) }
            }
            if !result.stderr.isEmpty {
                Text(result.stderr).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
            }
        }
        ForEach(item.actions) { action in
            ResultButton(
                title: "af act · \(action.label)",
                phase: state.pendingActionIndex == action.index ? .working("요청 중") : .idle
            ) {
                evidence.send(.perform(action))
            }
        }
        if !item.actions.isEmpty {
            Text("서버가 actions[].argv를 그대로 실행합니다. 결과는 종료 코드로만 표시합니다.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        }
    }
}

/// One visual evidence image, loaded on demand through the authenticated route. The loader has
/// already checked the bytes against the recorded SHA-256; a failure is shown, not hidden.
private struct EvidenceImageView: View {
    @Environment(\.colorScheme) private var colorScheme
    let item: VisualEvidenceItem
    let load: (VisualEvidenceItem) async throws -> Data
    @State private var phase: Phase = .loading

    private enum Phase {
        case loading
        case loaded(Image)
        case failed(String)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Group {
            switch phase {
            case .loading:
                ProgressView().frame(maxWidth: .infinity, minHeight: 96)
            case .loaded(let image):
                image
                    .resizable()
                    .scaledToFit()
                    .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous))
                    .accessibilityLabel("\(item.kind) 시각 증거")
            case .failed(let message):
                VStack(alignment: .leading, spacing: 4) {
                    Image(systemName: "photo.badge.exclamationmark").foregroundStyle(palette.failed)
                    Text(message).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                }
                .frame(maxWidth: .infinity, minHeight: 72, alignment: .leading)
            }
        }
        .task(id: item.id) {
            do {
                let data = try await load(item)
                if let image = Self.image(from: data) {
                    phase = .loaded(image)
                } else {
                    phase = .failed("이미지를 해석하지 못했습니다.")
                }
            } catch {
                phase = .failed(error.localizedDescription)
            }
        }
    }

    private static func image(from data: Data) -> Image? {
        #if canImport(UIKit)
        return UIImage(data: data).map { Image(uiImage: $0) }
        #elseif canImport(AppKit)
        return NSImage(data: data).map { Image(nsImage: $0) }
        #else
        return nil
        #endif
    }
}
