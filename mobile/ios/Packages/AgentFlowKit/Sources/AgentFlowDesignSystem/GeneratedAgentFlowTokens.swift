import CoreGraphics
import Foundation
import SwiftUI

enum GeneratedAgentFlowRadius {
    static let xs: CGFloat = 8
    static let sm: CGFloat = 10
    static let md: CGFloat = 15
    static let lg: CGFloat = 18
    static let xl: CGFloat = 20
    static let xl2: CGFloat = 28
    static let pill: CGFloat = 999
}

enum GeneratedAgentFlowBorder {
    static let hairline: CGFloat = 1
    static let thick: CGFloat = 2
}

enum GeneratedAgentFlowDuration {
    static let d1: TimeInterval = 0.12
    static let d2: TimeInterval = 0.18
    static let d3: TimeInterval = 0.26
    static let d4: TimeInterval = 0.42
}

enum GeneratedAgentFlowMotion {
    static let pressScale: CGFloat = 0.985
}

enum GeneratedAgentFlowOpacity {
    static let tintBg: Double = 0.15
    static let tintBorder: Double = 0.3
    static let disabled: Double = 0.36
    static let muted: Double = 0.45
    static let scrim: Double = 0.68
}

enum GeneratedAgentFlowComponentSize {
    static let iconSm: CGFloat = 13
    static let iconMd: CGFloat = 16
    static let iconLg: CGFloat = 20
    static let controlSm: CGFloat = 32
    static let controlMd: CGFloat = 48
    static let controlLg: CGFloat = 48
    static let avatarSm: CGFloat = 24
    static let avatarMd: CGFloat = 34
}

enum GeneratedAgentFlowTypeSize {
    static let hero: CGFloat = 34
    static let display: CGFloat = 28
    static let h2: CGFloat = 20
    static let title: CGFloat = 16
    static let body: CGFloat = 16
    static let ui: CGFloat = 15
    static let xxs: CGFloat = 13
    static let xxxs: CGFloat = 12
}

enum GeneratedAgentFlowDarkColors {
    static let bg = Color(red: 27.0 / 255.0, green: 26.0 / 255.0, blue: 33.0 / 255.0)
    static let sunk = Color(red: 20.0 / 255.0, green: 19.0 / 255.0, blue: 26.0 / 255.0)
    static let s1 = Color(red: 39.0 / 255.0, green: 38.0 / 255.0, blue: 47.0 / 255.0)
    static let s2 = Color(red: 43.0 / 255.0, green: 42.0 / 255.0, blue: 53.0 / 255.0)
    static let s3 = Color(red: 52.0 / 255.0, green: 50.0 / 255.0, blue: 63.0 / 255.0)
    static let fg = Color(red: 246.0 / 255.0, green: 245.0 / 255.0, blue: 250.0 / 255.0)
    static let fg2 = Color(red: 199.0 / 255.0, green: 195.0 / 255.0, blue: 211.0 / 255.0)
    static let fg3 = Color(red: 177.0 / 255.0, green: 173.0 / 255.0, blue: 191.0 / 255.0)
    static let fg4 = Color(red: 151.0 / 255.0, green: 147.0 / 255.0, blue: 166.0 / 255.0)
    static let hl = Color.white.opacity(0.05)
    static let hl2 = Color.white.opacity(0.09)
    static let line = Color(red: 57.0 / 255.0, green: 55.0 / 255.0, blue: 65.0 / 255.0)
    static let line2 = Color(red: 69.0 / 255.0, green: 65.0 / 255.0, blue: 80.0 / 255.0)
    static let ember = Color(red: 239.0 / 255.0, green: 188.0 / 255.0, blue: 134.0 / 255.0)
    static let emberInk = Color(red: 36.0 / 255.0, green: 25.0 / 255.0, blue: 50.0 / 255.0)
    static let action = Color(red: 187.0 / 255.0, green: 154.0 / 255.0, blue: 249.0 / 255.0)
    static let actionInk = Color(red: 36.0 / 255.0, green: 25.0 / 255.0, blue: 50.0 / 255.0)
    static let ring = Color(red: 170.0 / 255.0, green: 136.0 / 255.0, blue: 242.0 / 255.0)
    static let tileBg = Color(red: 65.0 / 255.0, green: 54.0 / 255.0, blue: 86.0 / 255.0)
    static let tileFg = Color(red: 201.0 / 255.0, green: 175.0 / 255.0, blue: 255.0 / 255.0)
    static let running = Color(red: 112.0 / 255.0, green: 207.0 / 255.0, blue: 232.0 / 255.0)
    static let needs = Color(red: 239.0 / 255.0, green: 188.0 / 255.0, blue: 134.0 / 255.0)
    static let done = Color(red: 109.0 / 255.0, green: 212.0 / 255.0, blue: 160.0 / 255.0)
    static let failed = Color(red: 255.0 / 255.0, green: 139.0 / 255.0, blue: 144.0 / 255.0)
    static let idle = Color(red: 151.0 / 255.0, green: 147.0 / 255.0, blue: 166.0 / 255.0)
    static let refusal = Color(red: 166.0 / 255.0, green: 202.0 / 255.0, blue: 253.0 / 255.0)
    static let sealed = Color(red: 201.0 / 255.0, green: 175.0 / 255.0, blue: 255.0 / 255.0)
    static let human = Color(red: 101.0 / 255.0, green: 204.0 / 255.0, blue: 223.0 / 255.0)
    static let merged = Color(red: 212.0 / 255.0, green: 186.0 / 255.0, blue: 250.0 / 255.0)
    static let taint = Color(red: 242.0 / 255.0, green: 155.0 / 255.0, blue: 224.0 / 255.0)
    static let diffAdd = Color(red: 109.0 / 255.0, green: 212.0 / 255.0, blue: 160.0 / 255.0)
    static let diffDel = Color(red: 255.0 / 255.0, green: 139.0 / 255.0, blue: 144.0 / 255.0)
    static let agent1 = Color(red: 101.0 / 255.0, green: 204.0 / 255.0, blue: 223.0 / 255.0)
    static let agent2 = Color(red: 197.0 / 255.0, green: 162.0 / 255.0, blue: 255.0 / 255.0)
    static let agent3 = Color(red: 245.0 / 255.0, green: 184.0 / 255.0, blue: 117.0 / 255.0)
    static let agent4 = Color(red: 255.0 / 255.0, green: 159.0 / 255.0, blue: 186.0 / 255.0)
    static let agent5 = Color(red: 148.0 / 255.0, green: 173.0 / 255.0, blue: 255.0 / 255.0)
    static let agent6 = Color(red: 109.0 / 255.0, green: 212.0 / 255.0, blue: 160.0 / 255.0)
    static let agent7 = Color(red: 212.0 / 255.0, green: 186.0 / 255.0, blue: 250.0 / 255.0)
}

enum GeneratedAgentFlowLightColors {
    static let bg = Color(red: 245.0 / 255.0, green: 244.0 / 255.0, blue: 250.0 / 255.0)
    static let sunk = Color(red: 237.0 / 255.0, green: 234.0 / 255.0, blue: 246.0 / 255.0)
    static let s1 = Color.white
    static let s2 = Color(red: 247.0 / 255.0, green: 246.0 / 255.0, blue: 252.0 / 255.0)
    static let s3 = Color(red: 237.0 / 255.0, green: 234.0 / 255.0, blue: 246.0 / 255.0)
    static let fg = Color(red: 35.0 / 255.0, green: 30.0 / 255.0, blue: 48.0 / 255.0)
    static let fg2 = Color(red: 53.0 / 255.0, green: 48.0 / 255.0, blue: 68.0 / 255.0)
    static let fg3 = Color(red: 95.0 / 255.0, green: 90.0 / 255.0, blue: 112.0 / 255.0)
    static let fg4 = Color(red: 112.0 / 255.0, green: 108.0 / 255.0, blue: 128.0 / 255.0)
    static let hl = Color.white.opacity(0.90)
    static let hl2 = Color.white
    static let line = Color(red: 222.0 / 255.0, green: 219.0 / 255.0, blue: 233.0 / 255.0)
    static let line2 = Color(red: 207.0 / 255.0, green: 203.0 / 255.0, blue: 222.0 / 255.0)
    static let ember = Color(red: 154.0 / 255.0, green: 83.0 / 255.0, blue: 17.0 / 255.0)
    static let emberInk = Color.white
    static let action = Color(red: 103.0 / 255.0, green: 69.0 / 255.0, blue: 191.0 / 255.0)
    static let actionInk = Color.white
    static let ring = Color(red: 105.0 / 255.0, green: 69.0 / 255.0, blue: 170.0 / 255.0)
    static let tileBg = Color(red: 237.0 / 255.0, green: 234.0 / 255.0, blue: 246.0 / 255.0)
    static let tileFg = Color(red: 83.0 / 255.0, green: 61.0 / 255.0, blue: 133.0 / 255.0)
    static let running = Color(red: 0.0 / 255.0, green: 98.0 / 255.0, blue: 168.0 / 255.0)
    static let needs = Color(red: 129.0 / 255.0, green: 71.0 / 255.0, blue: 18.0 / 255.0)
    static let done = Color(red: 13.0 / 255.0, green: 110.0 / 255.0, blue: 59.0 / 255.0)
    static let failed = Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 34.0 / 255.0)
    static let idle = Color(red: 95.0 / 255.0, green: 90.0 / 255.0, blue: 112.0 / 255.0)
    static let refusal = Color(red: 61.0 / 255.0, green: 82.0 / 255.0, blue: 107.0 / 255.0)
    static let sealed = Color(red: 83.0 / 255.0, green: 61.0 / 255.0, blue: 133.0 / 255.0)
    static let human = Color(red: 0.0 / 255.0, green: 104.0 / 255.0, blue: 133.0 / 255.0)
    static let merged = Color(red: 93.0 / 255.0, green: 56.0 / 255.0, blue: 158.0 / 255.0)
    static let taint = Color(red: 155.0 / 255.0, green: 31.0 / 255.0, blue: 108.0 / 255.0)
    static let diffAdd = Color(red: 13.0 / 255.0, green: 110.0 / 255.0, blue: 59.0 / 255.0)
    static let diffDel = Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 34.0 / 255.0)
    static let agent1 = Color(red: 0.0 / 255.0, green: 118.0 / 255.0, blue: 143.0 / 255.0)
    static let agent2 = Color(red: 111.0 / 255.0, green: 73.0 / 255.0, blue: 181.0 / 255.0)
    static let agent3 = Color(red: 154.0 / 255.0, green: 90.0 / 255.0, blue: 16.0 / 255.0)
    static let agent4 = Color(red: 173.0 / 255.0, green: 59.0 / 255.0, blue: 103.0 / 255.0)
    static let agent5 = Color(red: 55.0 / 255.0, green: 91.0 / 255.0, blue: 181.0 / 255.0)
    static let agent6 = Color(red: 13.0 / 255.0, green: 110.0 / 255.0, blue: 59.0 / 255.0)
    static let agent7 = Color(red: 105.0 / 255.0, green: 69.0 / 255.0, blue: 170.0 / 255.0)
}
