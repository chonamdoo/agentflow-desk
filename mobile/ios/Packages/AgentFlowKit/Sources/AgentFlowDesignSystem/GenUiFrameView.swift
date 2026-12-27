import AgentFlowDomain
import SwiftUI

/// Renders a bot-drawn UI block inside the banded frame. Blocks that fail the gate (approval
/// buttons, state badges, cost figures, gate results, authority chrome) become plain prose.
public struct GenUiFrameView: View {
    public static func isChoiceConfirmDisabled(isSubmitted: Bool, isSending: Bool, hasSelection: Bool) -> Bool {
        isSubmitted || isSending || !hasSelection
    }

    /// Forms with more fields than this open in a sheet instead of inline.
    public static let inlineFieldLimit = 3
    nonisolated public static let minimumTouchTargetHeight: CGFloat = 44

    @Environment(\.colorScheme) private var colorScheme
    private let block: GenUiBlock
    private let sessionInput: Bool
    private var inlineSessionForm: Bool { sessionInput && block.rawKind == GenUiAllowedKind.form.rawValue }
    private let isSubmitted: Bool
    private let isSending: Bool
    private let isHeld: Bool
    private let submittedValues: [String: String]?
    private let onSubmitForReview: ([String: String]) -> Void
    private let onSelectChoice: ((String) -> Void)?
    private let onCardReply: ((String) -> Void)?
    private let checklistCheckedOverrides: [String: Bool]?
    private let checklistBusy: Bool
    private let checklistSupported: Bool
    private let checklistReadonly: Bool
    private let checklistError: String?
    private let onToggleChecklistItem: ((String, Bool) -> Void)?

    @State private var fieldValues: [String: String]
    @State private var selectedOptionIds: Set<String>
    @State private var isSheetPresented = false
    @FocusState private var focusedField: String?

    public init(
        block: GenUiBlock,
        isSubmitted: Bool = false,
        isSending: Bool = false,
        isHeld: Bool = false,
        submittedValues: [String: String]? = nil,
        checklistCheckedOverrides: [String: Bool]? = nil,
        checklistBusy: Bool = false,
        checklistSupported: Bool = false,
        checklistReadonly: Bool = false,
        checklistError: String? = nil,
        onToggleChecklistItem: ((String, Bool) -> Void)? = nil,
        onSubmitForReview: @escaping ([String: String]) -> Void = { _ in },
        onSelectChoice: ((String) -> Void)? = nil,
        onCardReply: ((String) -> Void)? = nil,
        sessionInput: Bool = false
    ) {
        self.onCardReply = onCardReply
        self.sessionInput = sessionInput
        self.onSelectChoice = onSelectChoice
        self.checklistCheckedOverrides = checklistCheckedOverrides
        self.checklistBusy = checklistBusy
        self.checklistSupported = checklistSupported
        self.checklistReadonly = checklistReadonly
        self.checklistError = checklistError
        self.onToggleChecklistItem = onToggleChecklistItem
        self.block = block
        self.isSubmitted = isSubmitted
        self.isSending = isSending
        self.isHeld = isHeld
        self.submittedValues = isSubmitted ? submittedValues : nil
        self.onSubmitForReview = onSubmitForReview
        self._fieldValues = State(initialValue: Dictionary(uniqueKeysWithValues: block.fields.map { ($0.id, $0.value) }))
        self._selectedOptionIds = State(initialValue: Set(block.options.filter(\.selected).map(\.id)))
    }

    static func values(_ current: [String: String], from old: [GenUiField], to new: [GenUiField]) -> [String: String] {
        let defaults = Dictionary(old.map { ($0.id, $0.value) }, uniquingKeysWith: { first, _ in first })
        return Dictionary(new.map { field in
            guard let before = defaults[field.id], let draft = current[field.id], draft != before else {
                return (field.id, field.value)
            }
            return (field.id, draft)
        }, uniquingKeysWith: { first, _ in first })
    }

    static func selection(_ current: Set<String>, from old: [GenUiOption], to new: [GenUiOption]) -> Set<String> {
        let kept = Set(new.filter { current.contains($0.id) && old.contains($0) }.map(\.id))
        return kept.isEmpty ? Set(new.filter(\.selected).map(\.id)) : kept
    }

    public var body: some View {
        Group {
            if let card = block.card {
                framed {
                    A2UiCardView(
                        surface: card, isSubmitted: isSubmitted, isSending: isSending || isHeld, onReply: onCardReply
                    )
                }
            } else if block.rawKind == GenUiBlock.textKind {
                Text(block.plainTextFallback)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg2)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier("a2ui-text")
            } else {
                switch GenUiGateEvaluator.evaluate(block) {
                case .fallbackToPlainText(_, let plainText):
                    BotProseCard(
                        agentName: block.agentName,
                        text: plainText,
                        fallbackNotice: "허용되지 않는 구성이라 일반 텍스트로 표시합니다."
                    )
                case .allowed(let kind):
                    allowedFrame(kind: kind)
                }
            }
        }
        .onChange(of: block.fields) { old, new in
            fieldValues = Self.values(fieldValues, from: old, to: new)
        }
        .onChange(of: block.options) { old, new in
            selectedOptionIds = Self.selection(selectedOptionIds, from: old, to: new)
        }
        .onChange(of: isSubmitted || isSending, initial: true) { _, locked in
            if SafeTextInput.shouldClearFocus(isLocked: locked) {
                focusedField = nil
            }
        }
    }

    private var filledCount: Int {
        block.fields.filter { !(fieldValues[$0.id] ?? "").trimmingCharacters(in: .whitespaces).isEmpty }.count
    }

    private var isLongForm: Bool {
        block.fields.count > Self.inlineFieldLimit
    }

    private func framed<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let band = palette.agentColor(index: BotVisualIdentity.derived(from: block.agentName).hueIndex)
        return HStack(spacing: 0) {
            Rectangle().fill(band).frame(width: 3)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Image(systemName: "square.3.layers.3d")
                        .font(.system(size: AgentFlowLegacyTypeSize.v11, weight: .medium))
                        .foregroundStyle(palette.fg4)
                    Text("\(UserFacingCopy.botSubjectKo(block.agentName))이 그린 화면")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg4)
                }
                content()
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous).fill(palette.s1))
        .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous))
        .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.xl, color: palette.hl))
        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }

    @ViewBuilder
    private func allowedFrame(kind: GenUiAllowedKind) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        framed {
            if sessionInput {
                Text(block.title).font(AgentFlowFont.ui.weight(.semibold))
            }
            if kind == .form && isLongForm {
                formDecisionBody(palette: palette, isCollapsed: true)
            } else {
                content(for: kind, palette: palette)
            }
        }
        .sheet(isPresented: $isSheetPresented) {
            formSheet(palette: palette)
        }
        .toolbar {
            if kind == .form && !isLongForm && focusedField != nil {
                ToolbarItem(placement: .keyboard) {
                    Text(inlineSessionForm ? "대화에 메시지로 보냅니다" : "보내면 확인 요청으로 올라갑니다")
                        .font(AgentFlowFont.xxs)
                        .lineLimit(1)
                        .fixedSize()
                }
                ToolbarItem(placement: .keyboard) {
                    Spacer()
                }
                ToolbarItem(placement: .keyboard) {
                    Button(block.submitLabel ?? "보내기") {
                        focusedField = nil
                        onSubmitForReview(fieldValues)
                    }
                    .font(AgentFlowFont.ui.weight(.bold))
                    .disabled(isSubmitted || isSending || isHeld)
                }
            }
        }
    }

    private var bandColor: Color {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return palette.agentColor(index: BotVisualIdentity.derived(from: block.agentName).hueIndex)
    }

    private func longFormRow(palette: AgentFlowPalette) -> some View {
        Button {
            isSheetPresented = true
        } label: {
            HStack {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                    Text(block.title)
                        .font(AgentFlowFont.title)
                        .foregroundStyle(palette.fg)
                    Text("\(block.fields.count)개 항목 · \(filledCount)개 채움")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg3)
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.up")
                    .foregroundStyle(palette.fg3)
            }
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func formSheet(palette: AgentFlowPalette) -> some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Image(systemName: "square.3.layers.3d")
                            .font(.system(size: AgentFlowLegacyTypeSize.v11, weight: .medium))
                            .foregroundStyle(palette.fg3)
                        Text("\(UserFacingCopy.botSubjectKo(block.agentName))이 그린 화면")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                    formDecisionBody(palette: palette)
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .scrollBounceBehavior(.basedOnSize)
            .background(palette.bg.ignoresSafeArea())
            .navigationTitle(block.title)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: AgentFlowSpace.u2) {
                    submitButton
                        .accessibilityIdentifier("form-submit")
                    Text(inlineSessionForm ? "대화에 메시지로 보냅니다" : "보내면 확인 요청으로 올라갑니다")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowSpace.u4)
                .frame(maxWidth: .infinity)
                .background(palette.s2, ignoresSafeAreaEdges: .bottom)
                .overlay(alignment: .top) {
                    Rectangle().fill(palette.line2).frame(height: 0.5)
                }
            }
        }
        .presentationDetents([.fraction(0.75), .large])
        .presentationContentInteraction(.scrolls)
        .presentationDragIndicator(.visible)
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }

    private var submitButton: some View {
        ResultButton(
            title: block.submitLabel ?? "보내기",
            phase: isSubmitted ? .accepted : (isSending ? .working("보내는 중") : .idle)
        ) {
            focusedField = nil
            isSheetPresented = false
            onSubmitForReview(fieldValues)
        }
        .disabled(isHeld)
    }

    private func fieldList(palette: AgentFlowPalette) -> some View {
        let isInputLocked = isSubmitted || isSending
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            ForEach(block.fields) { field in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(field.label)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                    TextField(
                        field.label,
                        text: SafeTextInput.binding(
                            get: {
                                submittedValues?.first { $0.key.utf8.elementsEqual(field.id.utf8) }?.value
                                    ?? fieldValues[field.id] ?? field.value
                            },
                            set: { fieldValues[field.id] = $0 },
                            isLocked: isInputLocked
                        ),
                        prompt: Text(field.placeholder).foregroundStyle(palette.fg4)
                    )
                    .foregroundStyle(palette.fg)
                    .focused($focusedField, equals: field.id)
                    .textFieldStyle(.plain)
                    .safeTextInputLocked(isInputLocked, isFocused: focusedField == field.id) {
                        if focusedField == field.id {
                            focusedField = nil
                        }
                    }
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                    .overlay(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .strokeBorder(
                                focusedField == field.id ? bandColor.opacity(0.64) : palette.line,
                                lineWidth: focusedField == field.id ? AgentFlowBorder.thick : AgentFlowBorder.hairline
                            )
                    )
                    #if os(iOS)
                    .background {
                        if !sessionInput && !isLongForm && focusedField == field.id {
                            FocusedBotField()
                        }
                    }
                    #endif
                    .foregroundStyle(palette.fg)
                }
            }
        }
    }

    @ViewBuilder
    private func formDecisionBody(palette: AgentFlowPalette, isCollapsed: Bool = false) -> some View {
        let decisionPresentation = DecisionCardPresentation(block: block)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if !decisionPresentation.isEmpty {
                DecisionCardHeaderSectionsView(presentation: decisionPresentation)
                if let blockClaims = decisionPresentation.blockClaims {
                    DecisionOptionClaimsView(claims: blockClaims)
                }
            }
            if isCollapsed {
                longFormRow(palette: palette)
            } else {
                fieldList(palette: palette)
            }
            if !decisionPresentation.isEmpty {
                DecisionUnverifiedSectionView(
                    items: decisionPresentation.unverifiedItems,
                    overflowText: decisionPresentation.unverifiedOverflowText,
                    skippedText: decisionPresentation.groundingSkippedText
                )
            }
        }
    }

    @ViewBuilder
    private func content(for kind: GenUiAllowedKind, palette: AgentFlowPalette) -> some View {
        let decisionPresentation = DecisionCardPresentation(block: block)
        switch kind {
        case .form:
            formDecisionBody(palette: palette)
            if inlineSessionForm && !isSubmitted {
                submitButton
                    .disabled(filledCount == 0 || block.fields.contains { $0.isRequired && fieldValues[$0.id, default: ""].trimmingCharacters(in: .whitespacesAndNewlines).isEmpty })
                    .accessibilityIdentifier("session-form-submit")
            }

        case .choiceList:
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if !decisionPresentation.isEmpty {
                    DecisionCardHeaderSectionsView(presentation: decisionPresentation)
                }
                ForEach(block.options) { option in
                    let isSelected = selectedOptionIds.contains(option.id)
                    let isRecommended = decisionPresentation.recommendation?.optionId == option.id
                    let isSplitChoice = decisionPresentation.triangulation?.splitHighlightedOptionIds.contains(option.id) == true
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Button {
                            selectedOptionIds = [option.id]
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                                        Text(option.title).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                                        if isRecommended {
                                            DecisionRecommendationBadge()
                                        }
                                        if isSplitChoice {
                                            DecisionSplitBadge()
                                        }
                                    }
                                    if !option.subtitle.isEmpty {
                                        Text(option.subtitle).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                                    }
                                }
                                Spacer(minLength: 0)
                                Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                                    .foregroundStyle(isSelected ? palette.fg : palette.fg4)
                            }
                            .padding(AgentFlowSpace.u2)
                            .frame(minHeight: Self.minimumTouchTargetHeight)
                            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(isSelected ? palette.s3 : palette.s2))
                            .overlay(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                    .strokeBorder(isSplitChoice ? palette.line2 : Color.clear, lineWidth: AgentFlowBorder.hairline)
                            )
                        }
                        .buttonStyle(.plain)
                        .disabled(onSelectChoice == nil || isSubmitted || isSending)

                        if let optionClaims = decisionPresentation.optionClaimsById[option.id] {
                            DecisionOptionClaimsView(claims: optionClaims)
                        }
                    }
                }
                if !decisionPresentation.isEmpty {
                    DecisionUnverifiedSectionView(
                        items: decisionPresentation.unverifiedItems,
                        overflowText: decisionPresentation.unverifiedOverflowText,
                        skippedText: decisionPresentation.groundingSkippedText
                    )
                }
                if let onSelectChoice {
                    ResultButton(title: block.submitLabel ?? "선택", phase: isSubmitted ? .accepted : (isSending ? .working("보내는 중") : .idle)) {
                        if let chosen = block.options.first(where: { selectedOptionIds.contains($0.id) }) {
                            onSelectChoice(chosen.id)
                        }
                    }
                    .disabled(isHeld || Self.isChoiceConfirmDisabled(isSubmitted: isSubmitted, isSending: isSending, hasSelection: !selectedOptionIds.isEmpty))
                    .accessibilityIdentifier("choice-submit")
                }
            }

        case .progressGroup:
            // No avatars: on a narrow screen the name and bar alone carry the progress.
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                ForEach(block.progressItems) { item in
                    let done = item.fraction >= 1
                    VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v5) {
                        HStack {
                            Text(item.label).font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg)
                            Spacer(minLength: 0)
                            Text(done ? "완료" : "\(Int(item.fraction * 100))%")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(done ? palette.done : palette.fg3)
                        }
                        GeometryReader { proxy in
                            ZStack(alignment: .leading) {
                                Capsule().fill(palette.s3)
                                Capsule()
                                    .fill(done ? palette.done : bandColor)
                                    .frame(width: proxy.size.width * item.fraction)
                            }
                        }
                        .frame(height: 4)
                    }
                }
            }

        case .table:
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                HStack {
                    ForEach(block.columns, id: \.self) { column in
                        Text(column)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                Divider().overlay(palette.line2)
                ForEach(Array(block.rows.enumerated()), id: \.offset) { _, row in
                    HStack {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                            Text(cell)
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
            }

        case .previewCard:
            Text(block.plainTextFallback)
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg2)
                .padding(AgentFlowSpace.u2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))

        case .toggleGroup:
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if !block.title.isEmpty {
                    Text(block.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                }
                if let onToggleChecklistItem {
                    if !checklistSupported {
                        Text("이 서버에서는 체크 상태 저장을 지원하지 않아 읽기 전용으로 표시합니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    } else if checklistReadonly {
                        Text("보기 전용 연결에서는 체크리스트 상태를 바꿀 수 없어요.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    ForEach(block.options) { option in
                        let isChecked = checklistCheckedOverrides?[option.id] ?? option.selected
                        Toggle(
                            isOn: Binding(
                                get: { isChecked },
                                set: { nextChecked in
                                    guard checklistSupported, !checklistReadonly, !checklistBusy else { return }
                                    onToggleChecklistItem(option.id, nextChecked)
                                }
                            )
                        ) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                Text(option.title)
                                    .font(AgentFlowFont.ui)
                                    .foregroundStyle(palette.fg)
                                if !option.subtitle.isEmpty {
                                    Text(option.subtitle)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                }
                            }
                        }
                        .tint(palette.done)
                        .disabled(!checklistSupported || checklistReadonly || checklistBusy)
                        .frame(minHeight: 44)
                        .accessibilityIdentifier("bot-checklist-item-\(block.id)-\(option.id)")
                    }
                    if let checklistError, !checklistError.isEmpty {
                        Text(checklistError)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.failed)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("bot-checklist-error-\(block.id)")
                    }
                    Text("실행 완료나 승인 요청이 아닌 대화 체크리스트예요.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg4)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    ForEach(block.options) { option in
                        Toggle(
                            isOn: Binding(
                                get: { selectedOptionIds.contains(option.id) },
                                set: { on in
                                    if on { selectedOptionIds.insert(option.id) } else { selectedOptionIds.remove(option.id) }
                                }
                            )
                        ) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                Text(option.title).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                                Text(option.subtitle).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                            }
                        }
                        .tint(palette.fg)
                    }
                }
            }
        }
    }
}

#if os(iOS)
private struct FocusedBotField: UIViewRepresentable {
    func makeUIView(context: Context) -> Marker {
        let marker = Marker()
        marker.isUserInteractionEnabled = false
        return marker
    }

    func updateUIView(_ uiView: Marker, context: Context) {}

    final class Marker: UIView {
        override func didMoveToWindow() {
            super.didMoveToWindow()
            NotificationCenter.default.removeObserver(self, name: UIResponder.keyboardDidShowNotification, object: nil)
            guard window != nil else { return }
            NotificationCenter.default.addObserver(
                self, selector: #selector(reveal(_:)), name: UIResponder.keyboardDidShowNotification, object: nil
            )
            DispatchQueue.main.async { [weak self] in self?.reveal(nil) }
        }

        @objc private func reveal(_ notification: Notification?) {
            guard window?.isKeyWindow == true, !bounds.isEmpty else { return }
            var parent = superview
            while let view = parent, !(view is UIScrollView) {
                parent = view.superview
            }
            guard let scroll = parent as? UIScrollView,
                  !scroll.isTracking, !scroll.isDragging, !scroll.isDecelerating else { return }
            scroll.scrollRectToVisible(convert(bounds, to: scroll), animated: false)
        }
    }
}
#endif
