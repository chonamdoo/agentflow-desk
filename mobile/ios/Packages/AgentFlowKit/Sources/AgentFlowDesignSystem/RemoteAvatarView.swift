import AgentFlowDomain
import NukeUI
import SwiftUI

public struct RemoteAvatarView: View {
    private let url: URL?
    private let seed: String
    private let state: BotCharacterState
    private let size: CGFloat

    public init(url: URL?, seed: String, state: BotCharacterState, size: CGFloat = 34) {
        self.url = url
        self.seed = seed
        self.state = state
        self.size = size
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
                    BotCharacterView(seed: seed, state: state, size: size)
                }
            }
            .frame(width: size, height: size)
        } else {
            BotCharacterView(seed: seed, state: state, size: size)
        }
    }
}
