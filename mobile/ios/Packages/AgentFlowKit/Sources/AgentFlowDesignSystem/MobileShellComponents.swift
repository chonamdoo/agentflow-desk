import SwiftUI

private struct BorderlessIconButtonStyle: ButtonStyle {
    let highlight: Color
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(
                Circle()
                    .fill(configuration.isPressed ? highlight : Color.clear)
            )
            .scaleEffect(configuration.isPressed && !reduceMotion ? AgentFlowMotion.pillPressScale : 1.0)
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: configuration.isPressed)
    }
}

public struct AgentFlowCircleIconButton: View {
    @Environment(\.colorScheme) private var colorScheme
    private let systemName: String
    private let accessibilityLabelText: String
    private let accessibilityIdentifierText: String?
    public enum Placement {
        case standard
        case toolbar
    }

    private let placement: Placement
    private let action: () -> Void

    public init(
        systemName: String,
        accessibilityLabel: String,
        accessibilityIdentifier: String? = nil,
        placement: Placement = .standard,
        action: @escaping () -> Void
    ) {
        self.systemName = systemName
        self.accessibilityLabelText = accessibilityLabel
        self.accessibilityIdentifierText = accessibilityIdentifier
        self.placement = placement
        self.action = action
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let button = Button(action: action) {
            let icon = Image(systemName: systemName)
                .font(.system(size: AgentFlowLegacyTypeSize.v18, weight: .medium))
                .foregroundStyle(palette.fg)
                .frame(width: 44, height: 44)
            switch placement {
            case .standard:
                icon.contentShape(Circle())
            case .toolbar:
                icon.frame(
                    minWidth: AgentFlowComponentSize.controlMd,
                    minHeight: AgentFlowComponentSize.controlMd,
                    alignment: .trailing
                )
                .contentShape(Rectangle())
            }
        }
        .buttonStyle(BorderlessIconButtonStyle(highlight: palette.hov))
        .accessibilityLabel(accessibilityLabelText)
        if let accessibilityIdentifierText {
            button.accessibilityIdentifier(accessibilityIdentifierText)
        } else {
            button
        }
    }
}

public struct AgentFlowMobileHeader<Leading: View, Trailing: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let subtitle: String?
    private let subtitleIdentifier: String?
    private let leading: Leading
    private let trailing: Trailing

    public init(
        title: String,
        subtitle: String? = nil,
        subtitleIdentifier: String? = nil,
        @ViewBuilder leading: () -> Leading,
        @ViewBuilder trailing: () -> Trailing
    ) {
        self.title = title
        self.subtitle = subtitle
        self.subtitleIdentifier = subtitleIdentifier
        self.leading = leading()
        self.trailing = trailing()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u1_5) {
            leading
                .frame(minWidth: 44, alignment: .leading)
            Spacer(minLength: 0)
            VStack(spacing: AgentFlowSpace.u1) {
                Text(title)
                    .font(AgentFlowFont.title.weight(.bold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .accessibilityAddTraits(.isHeader)
                if let subtitle, !subtitle.isEmpty {
                    let subtitleText = Text(subtitle)
                        .font(AgentFlowFont.xxxs.weight(.regular))
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    if let subtitleIdentifier {
                        subtitleText.accessibilityIdentifier(subtitleIdentifier)
                    } else {
                        subtitleText
                    }
                }
            }
            .multilineTextAlignment(.center)
            Spacer(minLength: 0)
            trailing
                .frame(minWidth: 44, alignment: .trailing)
        }
        .padding(.horizontal, AgentFlowLayout.headerHorizontalPadding)
        .padding(.vertical, AgentFlowLayout.headerVerticalPadding)
        .frame(minHeight: AgentFlowLayout.headerMinHeight)
    }
}

public struct AgentFlowSegmentedTabs<Item: Hashable>: View {
    @Environment(\.colorScheme) private var scheme
    private let items: [Item]
    private let selection: Item
    private let separated: Bool
    private let label: (Item) -> String
    private let identifier: (Item) -> String
    private let select: (Item) -> Void

    public init(
        _ items: [Item],
        selected: Item,
        separated: Bool = false,
        label: @escaping (Item) -> String,
        identifier: @escaping (Item) -> String,
        select: @escaping (Item) -> Void
    ) {
        self.items = items
        selection = selected
        self.separated = separated
        self.label = label
        self.identifier = identifier
        self.select = select
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.sm)
        HStack(spacing: separated ? AgentFlowSpace.u2 : AgentFlowSpace.u1) {
            ForEach(items, id: \.self) { item in
                let active = selection == item
                let inactiveFill = separated ? palette.s1 : Color.clear
                Button { select(item) } label: {
                    Text(label(item))
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(active ? palette.accentTintInk : palette.fg2)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton)
                        .background(active ? palette.accentTint : inactiveFill, in: shape)
                        .overlay {
                            if separated {
                                shape.strokeBorder(active ? palette.line2 : palette.line, lineWidth: AgentFlowBorder.hairline)
                            }
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityIdentifier(identifier(item))
                .accessibilityAddTraits(active ? .isSelected : [])
            }
        }
        .padding(AgentFlowSpace.u1)
        .background(separated ? Color.clear : palette.s1, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
    }
}

public struct AgentFlowGroupedBox<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let content: Content

    public init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .clipShape(shape)
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }
}

public struct AgentFlowGroupedRowDivider: View {
    @Environment(\.colorScheme) private var colorScheme
    private let leadingInset: CGFloat

    public init(leadingInset: CGFloat = 58) {
        self.leadingInset = leadingInset
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Rectangle()
            .fill(palette.line)
            .frame(height: 1)
            .padding(.leading, leadingInset)
            .accessibilityHidden(true)
    }
}
