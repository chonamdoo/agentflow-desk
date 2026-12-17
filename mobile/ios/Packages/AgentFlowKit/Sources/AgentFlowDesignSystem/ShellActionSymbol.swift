import SwiftUI

public struct ShellActionSymbol: View {
    private let name: String
    private let weight: Font.Weight
    @ScaledMetric private var scaledSize: CGFloat

    public init(_ name: String, size: CGFloat = AgentFlowComponentSize.iconLg, weight: Font.Weight = .medium) {
        self.name = name
        self.weight = weight
        _scaledSize = ScaledMetric(wrappedValue: size, relativeTo: .body)
    }

    public var body: some View {
        let side = min(scaledSize, AgentFlowComponentSize.composerButton - AgentFlowSpace.u2_5 * 2)
        Image(systemName: name)
            .resizable()
            .scaledToFit()
            .fontWeight(weight)
            .frame(width: side, height: side)
    }
}
