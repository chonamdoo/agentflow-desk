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
    static let bg = Color(red: 7.0 / 255.0, green: 9.0 / 255.0, blue: 15.0 / 255.0)
    static let sunk = Color(red: 5.0 / 255.0, green: 6.0 / 255.0, blue: 10.0 / 255.0)
    static let s1 = Color(red: 14.0 / 255.0, green: 17.0 / 255.0, blue: 23.0 / 255.0)
    static let s2 = Color(red: 23.0 / 255.0, green: 27.0 / 255.0, blue: 34.0 / 255.0)
    static let s3 = Color(red: 35.0 / 255.0, green: 39.0 / 255.0, blue: 46.0 / 255.0)
    static let fg = Color(red: 242.0 / 255.0, green: 244.0 / 255.0, blue: 250.0 / 255.0)
    static let fg2 = Color(red: 214.0 / 255.0, green: 219.0 / 255.0, blue: 228.0 / 255.0)
    static let fg3 = Color(red: 176.0 / 255.0, green: 184.0 / 255.0, blue: 197.0 / 255.0)
    static let fg4 = Color(red: 149.0 / 255.0, green: 159.0 / 255.0, blue: 172.0 / 255.0)
    static let hl = Color.white.opacity(0.05)
    static let hl2 = Color.white.opacity(0.09)
    static let line = Color(red: 43.0 / 255.0, green: 48.0 / 255.0, blue: 58.0 / 255.0)
    static let line2 = Color(red: 85.0 / 255.0, green: 91.0 / 255.0, blue: 101.0 / 255.0)
    static let ember = Color(red: 226.0 / 255.0, green: 229.0 / 255.0, blue: 234.0 / 255.0)
    static let emberInk = Color(red: 18.0 / 255.0, green: 21.0 / 255.0, blue: 26.0 / 255.0)
    static let action = Color(red: 236.0 / 255.0, green: 238.0 / 255.0, blue: 242.0 / 255.0)
    static let actionInk = Color(red: 18.0 / 255.0, green: 21.0 / 255.0, blue: 26.0 / 255.0)
    static let ring = Color(red: 149.0 / 255.0, green: 188.0 / 255.0, blue: 255.0 / 255.0)
    static let tileBg = Color(red: 22.0 / 255.0, green: 27.0 / 255.0, blue: 34.0 / 255.0)
    static let tileFg = Color(red: 164.0 / 255.0, green: 200.0 / 255.0, blue: 255.0 / 255.0)
    static let running = Color(red: 112.0 / 255.0, green: 207.0 / 255.0, blue: 232.0 / 255.0)
    static let needs = Color(red: 239.0 / 255.0, green: 188.0 / 255.0, blue: 134.0 / 255.0)
    static let done = Color(red: 109.0 / 255.0, green: 212.0 / 255.0, blue: 160.0 / 255.0)
    static let failed = Color(red: 255.0 / 255.0, green: 139.0 / 255.0, blue: 144.0 / 255.0)
    static let idle = Color(red: 154.0 / 255.0, green: 162.0 / 255.0, blue: 174.0 / 255.0)
    static let refusal = Color(red: 166.0 / 255.0, green: 202.0 / 255.0, blue: 253.0 / 255.0)
    static let sealed = Color(red: 157.0 / 255.0, green: 186.0 / 255.0, blue: 255.0 / 255.0)
    static let human = Color(red: 101.0 / 255.0, green: 204.0 / 255.0, blue: 223.0 / 255.0)
    static let merged = Color(red: 115.0 / 255.0, green: 226.0 / 255.0, blue: 200.0 / 255.0)
    static let taint = Color(red: 242.0 / 255.0, green: 144.0 / 255.0, blue: 166.0 / 255.0)
    static let diffAdd = Color(red: 109.0 / 255.0, green: 212.0 / 255.0, blue: 160.0 / 255.0)
    static let diffDel = Color(red: 255.0 / 255.0, green: 139.0 / 255.0, blue: 144.0 / 255.0)
    static let agent1 = Color(red: 154.0 / 255.0, green: 183.0 / 255.0, blue: 245.0 / 255.0)
    static let agent2 = Color(red: 101.0 / 255.0, green: 204.0 / 255.0, blue: 223.0 / 255.0)
    static let agent3 = Color(red: 255.0 / 255.0, green: 145.0 / 255.0, blue: 190.0 / 255.0)
    static let agent4 = Color(red: 206.0 / 255.0, green: 213.0 / 255.0, blue: 222.0 / 255.0)
    static let agent5 = Color(red: 255.0 / 255.0, green: 170.0 / 255.0, blue: 130.0 / 255.0)
    static let agent6 = Color(red: 177.0 / 255.0, green: 217.0 / 255.0, blue: 128.0 / 255.0)
    static let agent7 = Color(red: 248.0 / 255.0, green: 214.0 / 255.0, blue: 103.0 / 255.0)
    static let termBlack = Color(red: 35.0 / 255.0, green: 39.0 / 255.0, blue: 46.0 / 255.0)
    static let termRed = Color(red: 255.0 / 255.0, green: 144.0 / 255.0, blue: 157.0 / 255.0)
    static let termGreen = Color(red: 92.0 / 255.0, green: 217.0 / 255.0, blue: 163.0 / 255.0)
    static let termYellow = Color(red: 246.0 / 255.0, green: 191.0 / 255.0, blue: 122.0 / 255.0)
    static let termBlue = Color(red: 157.0 / 255.0, green: 186.0 / 255.0, blue: 255.0 / 255.0)
    static let termMagenta = Color(red: 242.0 / 255.0, green: 144.0 / 255.0, blue: 166.0 / 255.0)
    static let termCyan = Color(red: 112.0 / 255.0, green: 207.0 / 255.0, blue: 232.0 / 255.0)
    static let termWhite = Color(red: 176.0 / 255.0, green: 184.0 / 255.0, blue: 197.0 / 255.0)
    static let termBrightBlack = Color(red: 112.0 / 255.0, green: 120.0 / 255.0, blue: 134.0 / 255.0)
    static let termBrightRed = Color(red: 255.0 / 255.0, green: 180.0 / 255.0, blue: 189.0 / 255.0)
    static let termBrightGreen = Color(red: 126.0 / 255.0, green: 230.0 / 255.0, blue: 183.0 / 255.0)
    static let termBrightYellow = Color(red: 250.0 / 255.0, green: 210.0 / 255.0, blue: 158.0 / 255.0)
    static let termBrightBlue = Color(red: 191.0 / 255.0, green: 210.0 / 255.0, blue: 255.0 / 255.0)
    static let termBrightMagenta = Color(red: 247.0 / 255.0, green: 174.0 / 255.0, blue: 191.0 / 255.0)
    static let termBrightCyan = Color(red: 152.0 / 255.0, green: 227.0 / 255.0, blue: 244.0 / 255.0)
    static let termBrightWhite = Color(red: 242.0 / 255.0, green: 244.0 / 255.0, blue: 250.0 / 255.0)
}

enum GeneratedAgentFlowLightColors {
    static let bg = Color(red: 246.0 / 255.0, green: 247.0 / 255.0, blue: 250.0 / 255.0)
    static let sunk = Color(red: 237.0 / 255.0, green: 239.0 / 255.0, blue: 243.0 / 255.0)
    static let s1 = Color.white
    static let s2 = Color(red: 233.0 / 255.0, green: 235.0 / 255.0, blue: 239.0 / 255.0)
    static let s3 = Color(red: 243.0 / 255.0, green: 244.0 / 255.0, blue: 247.0 / 255.0)
    static let fg = Color(red: 24.0 / 255.0, green: 28.0 / 255.0, blue: 35.0 / 255.0)
    static let fg2 = Color(red: 52.0 / 255.0, green: 58.0 / 255.0, blue: 69.0 / 255.0)
    static let fg3 = Color(red: 80.0 / 255.0, green: 88.0 / 255.0, blue: 102.0 / 255.0)
    static let fg4 = Color(red: 96.0 / 255.0, green: 104.0 / 255.0, blue: 118.0 / 255.0)
    static let hl = Color.white.opacity(0.90)
    static let hl2 = Color.white
    static let line = Color(red: 215.0 / 255.0, green: 220.0 / 255.0, blue: 228.0 / 255.0)
    static let line2 = Color(red: 163.0 / 255.0, green: 168.0 / 255.0, blue: 177.0 / 255.0)
    static let ember = Color(red: 41.0 / 255.0, green: 46.0 / 255.0, blue: 54.0 / 255.0)
    static let emberInk = Color.white
    static let action = Color(red: 33.0 / 255.0, green: 37.0 / 255.0, blue: 43.0 / 255.0)
    static let actionInk = Color.white
    static let ring = Color(red: 42.0 / 255.0, green: 88.0 / 255.0, blue: 174.0 / 255.0)
    static let tileBg = Color(red: 237.0 / 255.0, green: 240.0 / 255.0, blue: 245.0 / 255.0)
    static let tileFg = Color(red: 34.0 / 255.0, green: 75.0 / 255.0, blue: 155.0 / 255.0)
    static let running = Color(red: 0.0 / 255.0, green: 98.0 / 255.0, blue: 168.0 / 255.0)
    static let needs = Color(red: 129.0 / 255.0, green: 71.0 / 255.0, blue: 18.0 / 255.0)
    static let done = Color(red: 13.0 / 255.0, green: 110.0 / 255.0, blue: 59.0 / 255.0)
    static let failed = Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 34.0 / 255.0)
    static let idle = Color(red: 93.0 / 255.0, green: 101.0 / 255.0, blue: 115.0 / 255.0)
    static let refusal = Color(red: 61.0 / 255.0, green: 82.0 / 255.0, blue: 107.0 / 255.0)
    static let sealed = Color(red: 44.0 / 255.0, green: 79.0 / 255.0, blue: 156.0 / 255.0)
    static let human = Color(red: 0.0 / 255.0, green: 104.0 / 255.0, blue: 133.0 / 255.0)
    static let merged = Color(red: 0.0 / 255.0, green: 107.0 / 255.0, blue: 104.0 / 255.0)
    static let taint = Color(red: 163.0 / 255.0, green: 33.0 / 255.0, blue: 75.0 / 255.0)
    static let diffAdd = Color(red: 13.0 / 255.0, green: 110.0 / 255.0, blue: 59.0 / 255.0)
    static let diffDel = Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 34.0 / 255.0)
    static let agent1 = Color(red: 79.0 / 255.0, green: 110.0 / 255.0, blue: 183.0 / 255.0)
    static let agent2 = Color(red: 0.0 / 255.0, green: 122.0 / 255.0, blue: 148.0 / 255.0)
    static let agent3 = Color(red: 162.0 / 255.0, green: 56.0 / 255.0, blue: 96.0 / 255.0)
    static let agent4 = Color(red: 82.0 / 255.0, green: 92.0 / 255.0, blue: 112.0 / 255.0)
    static let agent5 = Color(red: 171.0 / 255.0, green: 65.0 / 255.0, blue: 17.0 / 255.0)
    static let agent6 = Color(red: 75.0 / 255.0, green: 113.0 / 255.0, blue: 24.0 / 255.0)
    static let agent7 = Color(red: 128.0 / 255.0, green: 99.0 / 255.0, blue: 0.0 / 255.0)
    static let termBlack = Color(red: 0.0 / 255.0, green: 0.0 / 255.0, blue: 0.0 / 255.0)
    static let termRed = Color(red: 173.0 / 255.0, green: 52.0 / 255.0, blue: 78.0 / 255.0)
    static let termGreen = Color(red: 20.0 / 255.0, green: 124.0 / 255.0, blue: 87.0 / 255.0)
    static let termYellow = Color(red: 150.0 / 255.0, green: 84.0 / 255.0, blue: 10.0 / 255.0)
    static let termBlue = Color(red: 47.0 / 255.0, green: 85.0 / 255.0, blue: 168.0 / 255.0)
    static let termMagenta = Color(red: 168.0 / 255.0, green: 69.0 / 255.0, blue: 94.0 / 255.0)
    static let termCyan = Color(red: 13.0 / 255.0, green: 104.0 / 255.0, blue: 115.0 / 255.0)
    static let termWhite = Color(red: 111.0 / 255.0, green: 118.0 / 255.0, blue: 130.0 / 255.0)
    static let termBrightBlack = Color(red: 124.0 / 255.0, green: 132.0 / 255.0, blue: 146.0 / 255.0)
    static let termBrightRed = Color(red: 190.0 / 255.0, green: 53.0 / 255.0, blue: 58.0 / 255.0)
    static let termBrightGreen = Color(red: 25.0 / 255.0, green: 135.0 / 255.0, blue: 94.0 / 255.0)
    static let termBrightYellow = Color(red: 168.0 / 255.0, green: 98.0 / 255.0, blue: 20.0 / 255.0)
    static let termBrightBlue = Color(red: 61.0 / 255.0, green: 104.0 / 255.0, blue: 192.0 / 255.0)
    static let termBrightMagenta = Color(red: 184.0 / 255.0, green: 84.0 / 255.0, blue: 112.0 / 255.0)
    static let termBrightCyan = Color(red: 38.0 / 255.0, green: 137.0 / 255.0, blue: 171.0 / 255.0)
    static let termBrightWhite = Color(red: 24.0 / 255.0, green: 28.0 / 255.0, blue: 35.0 / 255.0)
}
