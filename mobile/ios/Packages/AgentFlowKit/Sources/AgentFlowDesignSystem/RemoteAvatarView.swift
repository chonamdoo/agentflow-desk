import AgentFlowDomain
import NukeUI
import SwiftUI

public struct RemoteAvatarView: View {
    private let url: URL?
    private let seed: String
    private let preset: BotProfilePreset?
    private let state: BotCharacterState
    private let size: CGFloat
    private let groundColor: Color?

    public init(url: URL?, seed: String, preset: BotProfilePreset? = nil, state: BotCharacterState, size: CGFloat = 34, groundColor: Color? = nil) {
        self.url = url
        self.seed = seed
        self.preset = preset
        self.state = state
        self.size = size
        self.groundColor = groundColor
    }

    public var body: some View {
        if let url {
            LazyImage(url: url) { imageState in
                if let image = imageState.image {
                    image
                        .resizable()
                        .scaledToFill()
                        .frame(width: size, height: size)
                        .clipShape(Circle())
                } else {
                    BotCharacterView(seed: seed, preset: preset, state: state, size: size, groundColor: groundColor)
                }
            }
            .frame(width: size, height: size)
        } else {
            BotCharacterView(seed: seed, preset: preset, state: state, size: size, groundColor: groundColor)
        }
    }
}
