import CoreGraphics
import Foundation
import SwiftUI

enum GeneratedAgentFlowRadius {
    static let xs: CGFloat = 4
    static let sm: CGFloat = 6
    static let md: CGFloat = 10
    static let lg: CGFloat = 16
    static let xl: CGFloat = 20
    static let xl2: CGFloat = 24
    static let pill: CGFloat = 999
}

enum GeneratedAgentFlowBorder {
    static let hairline: CGFloat = 1
    static let focus: CGFloat = 1.5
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
    static let controlMd: CGFloat = 44
    static let controlLg: CGFloat = 48
    static let avatarSm: CGFloat = 24
    static let avatarMd: CGFloat = 34
    static let composerMaxWidth: CGFloat = 680
    static let composerMinHeight: CGFloat = 108
    static let composerRadius: CGFloat = 20
    static let composerButton: CGFloat = 44
    static let composerCompactButton: CGFloat = 44
    static let composerPanel: CGFloat = 342
}

enum GeneratedAgentFlowTypeSize {
    static let hero: CGFloat = 24
    static let display: CGFloat = 24
    static let h2: CGFloat = 18
    static let title: CGFloat = 16
    static let body: CGFloat = 16
    static let ui: CGFloat = 15
    static let xxs: CGFloat = 13
    static let xxxs: CGFloat = 12
}

enum GeneratedAgentFlowDarkColors {
    static let bg = Color(red: 13.0 / 255.0, green: 13.0 / 255.0, blue: 14.0 / 255.0)
    static let sunk = Color(red: 7.0 / 255.0, green: 7.0 / 255.0, blue: 8.0 / 255.0)
    static let s1 = Color(red: 24.0 / 255.0, green: 24.0 / 255.0, blue: 26.0 / 255.0)
    static let lift = Color(red: 24.0 / 255.0, green: 24.0 / 255.0, blue: 26.0 / 255.0)
    static let ambs = Color(red: 42.0 / 255.0, green: 32.0 / 255.0, blue: 18.0 / 255.0)
    static let s2 = Color(red: 34.0 / 255.0, green: 34.0 / 255.0, blue: 37.0 / 255.0)
    static let s3 = Color(red: 46.0 / 255.0, green: 46.0 / 255.0, blue: 50.0 / 255.0)
    static let fg = Color(red: 244.0 / 255.0, green: 244.0 / 255.0, blue: 245.0 / 255.0)
    static let fg2 = Color(red: 205.0 / 255.0, green: 205.0 / 255.0, blue: 209.0 / 255.0)
    static let fg3 = Color(red: 162.0 / 255.0, green: 162.0 / 255.0, blue: 168.0 / 255.0)
    static let fg4 = Color(red: 148.0 / 255.0, green: 148.0 / 255.0, blue: 155.0 / 255.0)
    static let hl = Color.white.opacity(0.05)
    static let hl2 = Color.white.opacity(0.09)
    static let line = Color(red: 43.0 / 255.0, green: 43.0 / 255.0, blue: 46.0 / 255.0)
    static let line2 = Color(red: 102.0 / 255.0, green: 102.0 / 255.0, blue: 109.0 / 255.0)
    static let hov = Color.white.opacity(0.06)
    static let sel = Color.white.opacity(0.1)
    static let tint = Color.white.opacity(0.1)
    static let edge = Color.white.opacity(0.2)
    static let mkl = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0).opacity(0)
    static let scrim = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0).opacity(0.6)
    static let ember = Color(red: 244.0 / 255.0, green: 244.0 / 255.0, blue: 245.0 / 255.0)
    static let emberInk = Color(red: 13.0 / 255.0, green: 13.0 / 255.0, blue: 14.0 / 255.0)
    static let action = Color(red: 244.0 / 255.0, green: 244.0 / 255.0, blue: 245.0 / 255.0)
    static let actionInk = Color(red: 13.0 / 255.0, green: 13.0 / 255.0, blue: 14.0 / 255.0)
    static let ring = Color(red: 162.0 / 255.0, green: 162.0 / 255.0, blue: 168.0 / 255.0)
    static let tileBg = Color(red: 34.0 / 255.0, green: 34.0 / 255.0, blue: 37.0 / 255.0)
    static let tileFg = Color(red: 244.0 / 255.0, green: 244.0 / 255.0, blue: 245.0 / 255.0)
    static let running = Color(red: 205.0 / 255.0, green: 205.0 / 255.0, blue: 209.0 / 255.0)
    static let needs = Color(red: 125.0 / 255.0, green: 180.0 / 255.0, blue: 255.0 / 255.0)
    static let done = Color(red: 162.0 / 255.0, green: 162.0 / 255.0, blue: 168.0 / 255.0)
    static let failed = Color(red: 255.0 / 255.0, green: 122.0 / 255.0, blue: 112.0 / 255.0)
    static let idle = Color(red: 148.0 / 255.0, green: 148.0 / 255.0, blue: 155.0 / 255.0)
    static let refusal = Color(red: 255.0 / 255.0, green: 122.0 / 255.0, blue: 112.0 / 255.0)
    static let sealed = Color(red: 205.0 / 255.0, green: 205.0 / 255.0, blue: 209.0 / 255.0)
    static let human = Color(red: 125.0 / 255.0, green: 180.0 / 255.0, blue: 255.0 / 255.0)
    static let merged = Color(red: 162.0 / 255.0, green: 162.0 / 255.0, blue: 168.0 / 255.0)
    static let taint = Color(red: 255.0 / 255.0, green: 122.0 / 255.0, blue: 112.0 / 255.0)
    static let amb = Color(red: 236.0 / 255.0, green: 192.0 / 255.0, blue: 113.0 / 255.0)
    static let diffAdd = Color(red: 95.0 / 255.0, green: 201.0 / 255.0, blue: 139.0 / 255.0)
    static let diffDel = Color(red: 255.0 / 255.0, green: 122.0 / 255.0, blue: 112.0 / 255.0)
    static let agent1 = Color(red: 154.0 / 255.0, green: 183.0 / 255.0, blue: 245.0 / 255.0)
    static let agent2 = Color(red: 101.0 / 255.0, green: 204.0 / 255.0, blue: 223.0 / 255.0)
    static let agent3 = Color(red: 255.0 / 255.0, green: 145.0 / 255.0, blue: 190.0 / 255.0)
    static let agent4 = Color(red: 206.0 / 255.0, green: 213.0 / 255.0, blue: 222.0 / 255.0)
    static let agent5 = Color(red: 255.0 / 255.0, green: 170.0 / 255.0, blue: 130.0 / 255.0)
    static let agent6 = Color(red: 177.0 / 255.0, green: 217.0 / 255.0, blue: 128.0 / 255.0)
    static let agent7 = Color(red: 248.0 / 255.0, green: 214.0 / 255.0, blue: 103.0 / 255.0)
}

enum GeneratedAgentFlowLightColors {
    static let bg = Color.white
    static let sunk = Color(red: 241.0 / 255.0, green: 241.0 / 255.0, blue: 243.0 / 255.0)
    static let s1 = Color(red: 246.0 / 255.0, green: 246.0 / 255.0, blue: 247.0 / 255.0)
    static let lift = Color(red: 243.0 / 255.0, green: 243.0 / 255.0, blue: 245.0 / 255.0)
    static let ambs = Color(red: 253.0 / 255.0, green: 241.0 / 255.0, blue: 216.0 / 255.0)
    static let s2 = Color(red: 236.0 / 255.0, green: 236.0 / 255.0, blue: 239.0 / 255.0)
    static let s3 = Color(red: 224.0 / 255.0, green: 224.0 / 255.0, blue: 228.0 / 255.0)
    static let fg = Color(red: 21.0 / 255.0, green: 21.0 / 255.0, blue: 23.0 / 255.0)
    static let fg2 = Color(red: 56.0 / 255.0, green: 56.0 / 255.0, blue: 61.0 / 255.0)
    static let fg3 = Color(red: 85.0 / 255.0, green: 85.0 / 255.0, blue: 91.0 / 255.0)
    static let fg4 = Color(red: 98.0 / 255.0, green: 98.0 / 255.0, blue: 105.0 / 255.0)
    static let hl = Color.white.opacity(0.90)
    static let hl2 = Color.white
    static let line = Color(red: 228.0 / 255.0, green: 228.0 / 255.0, blue: 231.0 / 255.0)
    static let line2 = Color(red: 169.0 / 255.0, green: 169.0 / 255.0, blue: 176.0 / 255.0)
    static let hov = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0).opacity(0.045)
    static let sel = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0).opacity(0.08)
    static let tint = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0).opacity(0.08)
    static let edge = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0).opacity(0.18)
    static let mkl = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0).opacity(0.18)
    static let scrim = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0).opacity(0.32)
    static let ember = Color(red: 24.0 / 255.0, green: 24.0 / 255.0, blue: 26.0 / 255.0)
    static let emberInk = Color.white
    static let action = Color(red: 24.0 / 255.0, green: 24.0 / 255.0, blue: 26.0 / 255.0)
    static let actionInk = Color.white
    static let ring = Color(red: 85.0 / 255.0, green: 85.0 / 255.0, blue: 91.0 / 255.0)
    static let tileBg = Color(red: 236.0 / 255.0, green: 236.0 / 255.0, blue: 239.0 / 255.0)
    static let tileFg = Color(red: 21.0 / 255.0, green: 21.0 / 255.0, blue: 23.0 / 255.0)
    static let running = Color(red: 56.0 / 255.0, green: 56.0 / 255.0, blue: 61.0 / 255.0)
    static let needs = Color(red: 11.0 / 255.0, green: 87.0 / 255.0, blue: 201.0 / 255.0)
    static let done = Color(red: 85.0 / 255.0, green: 85.0 / 255.0, blue: 91.0 / 255.0)
    static let failed = Color(red: 168.0 / 255.0, green: 34.0 / 255.0, blue: 26.0 / 255.0)
    static let idle = Color(red: 98.0 / 255.0, green: 98.0 / 255.0, blue: 105.0 / 255.0)
    static let refusal = Color(red: 168.0 / 255.0, green: 34.0 / 255.0, blue: 26.0 / 255.0)
    static let sealed = Color(red: 56.0 / 255.0, green: 56.0 / 255.0, blue: 61.0 / 255.0)
    static let human = Color(red: 11.0 / 255.0, green: 87.0 / 255.0, blue: 201.0 / 255.0)
    static let merged = Color(red: 85.0 / 255.0, green: 85.0 / 255.0, blue: 91.0 / 255.0)
    static let taint = Color(red: 168.0 / 255.0, green: 34.0 / 255.0, blue: 26.0 / 255.0)
    static let amb = Color(red: 113.0 / 255.0, green: 74.0 / 255.0, blue: 0.0 / 255.0)
    static let diffAdd = Color(red: 23.0 / 255.0, green: 105.0 / 255.0, blue: 61.0 / 255.0)
    static let diffDel = Color(red: 168.0 / 255.0, green: 34.0 / 255.0, blue: 26.0 / 255.0)
    static let agent1 = Color(red: 79.0 / 255.0, green: 110.0 / 255.0, blue: 183.0 / 255.0)
    static let agent2 = Color(red: 0.0 / 255.0, green: 122.0 / 255.0, blue: 148.0 / 255.0)
    static let agent3 = Color(red: 162.0 / 255.0, green: 56.0 / 255.0, blue: 96.0 / 255.0)
    static let agent4 = Color(red: 82.0 / 255.0, green: 92.0 / 255.0, blue: 112.0 / 255.0)
    static let agent5 = Color(red: 171.0 / 255.0, green: 65.0 / 255.0, blue: 17.0 / 255.0)
    static let agent6 = Color(red: 75.0 / 255.0, green: 113.0 / 255.0, blue: 24.0 / 255.0)
    static let agent7 = Color(red: 128.0 / 255.0, green: 99.0 / 255.0, blue: 0.0 / 255.0)
}
