import SwiftUI

/// One drawing command after SVG path data has been normalised to absolute coordinates.
public enum SvgSegment: Sendable, Equatable {
    case move(CGPoint)
    case line(CGPoint)
    case cubic(CGPoint, CGPoint, CGPoint)
    case close
}

/// Parses SVG path data (`d` attribute) into absolute move/line/cubic/close segments, so the
/// design's 24-grid glyphs can be drawn from the mockup's own path strings.
public enum SvgPathParser {
    public static func parse(_ data: String) -> [SvgSegment] {
        var scanner = Scanner(chars: Array(data.unicodeScalars))
        var segments: [SvgSegment] = []
        var current = CGPoint.zero
        var subpathStart = CGPoint.zero
        var lastCubicControl: CGPoint?
        var lastQuadControl: CGPoint?
        var command: Character = " "

        while true {
            scanner.skipSeparators()
            if scanner.isAtEnd { break }
            if let next = scanner.peekCommand() {
                command = next
                scanner.advance()
            } else if command == " " {
                break
            } else if command == "M" {
                command = "L"
            } else if command == "m" {
                command = "l"
            }

            let relative = command.isLowercase
            let upper = Character(command.uppercased())
            func absolute(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
                relative ? CGPoint(x: current.x + x, y: current.y + y) : CGPoint(x: x, y: y)
            }

            switch upper {
            case "M":
                guard let x = scanner.number(), let y = scanner.number() else { return segments }
                current = absolute(x, y)
                subpathStart = current
                segments.append(.move(current))
                lastCubicControl = nil
                lastQuadControl = nil
            case "L":
                guard let x = scanner.number(), let y = scanner.number() else { return segments }
                current = absolute(x, y)
                segments.append(.line(current))
                lastCubicControl = nil
                lastQuadControl = nil
            case "H":
                guard let x = scanner.number() else { return segments }
                current = CGPoint(x: relative ? current.x + x : x, y: current.y)
                segments.append(.line(current))
                lastCubicControl = nil
                lastQuadControl = nil
            case "V":
                guard let y = scanner.number() else { return segments }
                current = CGPoint(x: current.x, y: relative ? current.y + y : y)
                segments.append(.line(current))
                lastCubicControl = nil
                lastQuadControl = nil
            case "C":
                guard let x1 = scanner.number(), let y1 = scanner.number(),
                      let x2 = scanner.number(), let y2 = scanner.number(),
                      let x = scanner.number(), let y = scanner.number() else { return segments }
                let c1 = absolute(x1, y1)
                let c2 = absolute(x2, y2)
                let end = absolute(x, y)
                segments.append(.cubic(c1, c2, end))
                current = end
                lastCubicControl = c2
                lastQuadControl = nil
            case "S":
                guard let x2 = scanner.number(), let y2 = scanner.number(),
                      let x = scanner.number(), let y = scanner.number() else { return segments }
                let c1 = lastCubicControl.map {
                    CGPoint(x: 2 * current.x - $0.x, y: 2 * current.y - $0.y)
                } ?? current
                let c2 = absolute(x2, y2)
                let end = absolute(x, y)
                segments.append(.cubic(c1, c2, end))
                current = end
                lastCubicControl = c2
                lastQuadControl = nil
            case "Q":
                guard let x1 = scanner.number(), let y1 = scanner.number(),
                      let x = scanner.number(), let y = scanner.number() else { return segments }
                let control = absolute(x1, y1)
                let end = absolute(x, y)
                segments.append(quadratic(from: current, control: control, to: end))
                current = end
                lastQuadControl = control
                lastCubicControl = nil
            case "T":
                guard let x = scanner.number(), let y = scanner.number() else { return segments }
                let control = lastQuadControl.map {
                    CGPoint(x: 2 * current.x - $0.x, y: 2 * current.y - $0.y)
                } ?? current
                let end = absolute(x, y)
                segments.append(quadratic(from: current, control: control, to: end))
                current = end
                lastQuadControl = control
                lastCubicControl = nil
            case "A":
                guard let rx = scanner.number(), let ry = scanner.number(),
                      let rotation = scanner.number(),
                      let largeArc = scanner.flag(), let sweep = scanner.flag(),
                      let x = scanner.number(), let y = scanner.number() else { return segments }
                let end = absolute(x, y)
                segments.append(
                    contentsOf: arcSegments(
                        from: current,
                        to: end,
                        rx: rx,
                        ry: ry,
                        rotationDegrees: rotation,
                        largeArc: largeArc,
                        sweep: sweep
                    )
                )
                current = end
                lastCubicControl = nil
                lastQuadControl = nil
            case "Z":
                segments.append(.close)
                current = subpathStart
                lastCubicControl = nil
                lastQuadControl = nil
            default:
                return segments
            }
        }
        return segments
    }

    private static func quadratic(from start: CGPoint, control: CGPoint, to end: CGPoint) -> SvgSegment {
        let c1 = CGPoint(x: start.x + 2.0 / 3.0 * (control.x - start.x), y: start.y + 2.0 / 3.0 * (control.y - start.y))
        let c2 = CGPoint(x: end.x + 2.0 / 3.0 * (control.x - end.x), y: end.y + 2.0 / 3.0 * (control.y - end.y))
        return .cubic(c1, c2, end)
    }

    /// SVG 1.1 implementation notes F.6.5/F.6.6: endpoint arc to centre arc, split into cubics.
    private static func arcSegments(
        from start: CGPoint,
        to end: CGPoint,
        rx rawRx: CGFloat,
        ry rawRy: CGFloat,
        rotationDegrees: CGFloat,
        largeArc: Bool,
        sweep: Bool
    ) -> [SvgSegment] {
        if start == end { return [] }
        var rx = abs(rawRx)
        var ry = abs(rawRy)
        if rx == 0 || ry == 0 { return [.line(end)] }

        let phi = rotationDegrees * .pi / 180
        let cosPhi = cos(phi)
        let sinPhi = sin(phi)
        let dx2 = (start.x - end.x) / 2
        let dy2 = (start.y - end.y) / 2
        let x1p = cosPhi * dx2 + sinPhi * dy2
        let y1p = -sinPhi * dx2 + cosPhi * dy2

        let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
        if lambda > 1 {
            let scale = lambda.squareRoot()
            rx *= scale
            ry *= scale
        }

        let numerator = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
        let denominator = rx * rx * y1p * y1p + ry * ry * x1p * x1p
        var factor = denominator == 0 ? 0 : (max(0, numerator / denominator)).squareRoot()
        if largeArc == sweep { factor = -factor }
        let cxp = factor * rx * y1p / ry
        let cyp = -factor * ry * x1p / rx
        let cx = cosPhi * cxp - sinPhi * cyp + (start.x + end.x) / 2
        let cy = sinPhi * cxp + cosPhi * cyp + (start.y + end.y) / 2

        func angle(_ ux: CGFloat, _ uy: CGFloat, _ vx: CGFloat, _ vy: CGFloat) -> CGFloat {
            let dot = ux * vx + uy * vy
            let length = (ux * ux + uy * uy).squareRoot() * (vx * vx + vy * vy).squareRoot()
            var value = acos(min(1, max(-1, dot / length)))
            if ux * vy - uy * vx < 0 { value = -value }
            return value
        }

        let theta1 = angle(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
        var delta = angle((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
        if !sweep && delta > 0 { delta -= 2 * .pi }
        if sweep && delta < 0 { delta += 2 * .pi }

        let pieces = max(1, Int(ceil(abs(delta) / (.pi / 2) - 1e-9)))
        let step = delta / CGFloat(pieces)
        let alpha = 4.0 / 3.0 * tan(step / 4)
        var result: [SvgSegment] = []
        var angleStart = theta1

        func point(_ theta: CGFloat) -> CGPoint {
            let x = rx * cos(theta)
            let y = ry * sin(theta)
            return CGPoint(x: cosPhi * x - sinPhi * y + cx, y: sinPhi * x + cosPhi * y + cy)
        }
        func derivative(_ theta: CGFloat) -> CGPoint {
            let x = -rx * sin(theta)
            let y = ry * cos(theta)
            return CGPoint(x: cosPhi * x - sinPhi * y, y: sinPhi * x + cosPhi * y)
        }

        for index in 0..<pieces {
            let angleEnd = angleStart + step
            let p0 = point(angleStart)
            let p3 = index == pieces - 1 ? end : point(angleEnd)
            let d0 = derivative(angleStart)
            let d3 = derivative(angleEnd)
            let c1 = CGPoint(x: p0.x + alpha * d0.x, y: p0.y + alpha * d0.y)
            let c2 = CGPoint(x: p3.x - alpha * d3.x, y: p3.y - alpha * d3.y)
            result.append(.cubic(c1, c2, p3))
            angleStart = angleEnd
        }
        return result
    }

    private struct Scanner {
        let chars: [Unicode.Scalar]
        var index = 0

        init(chars: [Unicode.Scalar]) {
            self.chars = chars
        }

        var isAtEnd: Bool { index >= chars.count }

        mutating func advance() { index += 1 }

        mutating func skipSeparators() {
            while index < chars.count, chars[index] == " " || chars[index] == "," || chars[index] == "\n" || chars[index] == "\t" || chars[index] == "\r" {
                index += 1
            }
        }

        func peekCommand() -> Character? {
            guard index < chars.count else { return nil }
            let scalar = chars[index]
            if "MmLlHhVvCcSsQqTtAaZz".unicodeScalars.contains(scalar) {
                return Character(scalar)
            }
            return nil
        }

        /// Arc flags are single `0`/`1` characters and may be packed without separators.
        mutating func flag() -> Bool? {
            skipSeparators()
            guard index < chars.count else { return nil }
            let scalar = chars[index]
            guard scalar == "0" || scalar == "1" else { return nil }
            index += 1
            return scalar == "1"
        }

        mutating func number() -> CGFloat? {
            skipSeparators()
            guard index < chars.count else { return nil }
            let begin = index
            var cursor = index
            if chars[cursor] == "+" || chars[cursor] == "-" { cursor += 1 }
            var sawDigit = false
            while cursor < chars.count, chars[cursor].properties.numericType != nil, chars[cursor].isASCII {
                cursor += 1
                sawDigit = true
            }
            if cursor < chars.count, chars[cursor] == "." {
                cursor += 1
                while cursor < chars.count, chars[cursor].isASCII, chars[cursor].properties.numericType != nil {
                    cursor += 1
                    sawDigit = true
                }
            }
            guard sawDigit else { return nil }
            if cursor < chars.count, chars[cursor] == "e" || chars[cursor] == "E" {
                var exponentCursor = cursor + 1
                if exponentCursor < chars.count, chars[exponentCursor] == "+" || chars[exponentCursor] == "-" {
                    exponentCursor += 1
                }
                var exponentDigits = false
                while exponentCursor < chars.count, chars[exponentCursor].isASCII, chars[exponentCursor].properties.numericType != nil {
                    exponentCursor += 1
                    exponentDigits = true
                }
                if exponentDigits { cursor = exponentCursor }
            }
            index = cursor
            let text = String(String.UnicodeScalarView(chars[begin..<cursor]))
            return Double(text).map { CGFloat($0) }
        }
    }
}

/// Draws parsed SVG path data scaled from a square `viewBox` into the destination rect.
public struct SvgPathShape: Shape {
    private let segments: [SvgSegment]
    private let viewBox: CGFloat

    public init(_ data: String, viewBox: CGFloat = 24) {
        self.segments = SvgPathParser.parse(data)
        self.viewBox = viewBox
    }

    public func path(in rect: CGRect) -> Path {
        let scale = min(rect.width, rect.height) / viewBox
        let originX = rect.minX + (rect.width - viewBox * scale) / 2
        let originY = rect.minY + (rect.height - viewBox * scale) / 2
        func map(_ point: CGPoint) -> CGPoint {
            CGPoint(x: originX + point.x * scale, y: originY + point.y * scale)
        }
        var path = Path()
        for segment in segments {
            switch segment {
            case .move(let point): path.move(to: map(point))
            case .line(let point): path.addLine(to: map(point))
            case .cubic(let c1, let c2, let end): path.addCurve(to: map(end), control1: map(c1), control2: map(c2))
            case .close: path.closeSubpath()
            }
        }
        return path
    }
}
