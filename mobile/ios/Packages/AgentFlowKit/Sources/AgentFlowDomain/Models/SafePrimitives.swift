import Foundation

/// UTF-8 and Unicode grapheme-safe truncation and transcript indentation fidelity helpers (`O8`).
public enum UnicodeSafeText {
    /// Truncates `text` to at most `maxCharacters` grapheme clusters without splitting scalars or clusters.
    public static func truncateCharacters(
        _ text: String,
        maxCharacters: Int,
        suffix: String = "…"
    ) -> String {
        guard maxCharacters > 0 else { return "" }
        guard text.count > maxCharacters else { return text }
        if suffix.isEmpty || maxCharacters <= suffix.count {
            return String(text.prefix(maxCharacters))
        }
        let bodyCount = maxCharacters - suffix.count
        return String(text.prefix(bodyCount)) + suffix
    }

    /// Truncates `text` so its UTF-8 byte count never exceeds `maxBytes`, stopping on `Character` boundaries.
    public static func truncateUTF8Bytes(
        _ text: String,
        maxBytes: Int,
        suffix: String = ""
    ) -> String {
        guard maxBytes > 0 else { return "" }
        if text.utf8.count <= maxBytes {
            return text
        }
        let suffixBytes = suffix.utf8.count
        let budget = suffixBytes < maxBytes ? (maxBytes - suffixBytes) : maxBytes
        var usedBytes = 0
        var endIndex = text.startIndex
        for index in text.indices {
            let nextIndex = text.index(after: index)
            let charBytes = text[index..<nextIndex].utf8.count
            if usedBytes + charBytes > budget {
                break
            }
            usedBytes += charBytes
            endIndex = nextIndex
        }
        let head = String(text[..<endIndex])
        if suffixBytes < maxBytes, !suffix.isEmpty, head.utf8.count + suffixBytes <= maxBytes {
            return head + suffix
        }
        return head
    }

    /// Decodes a UTF-8 preview from raw bytes without failing if `maxBytes` lands mid-codepoint.
    public static func decodeUTF8Preview(
        _ data: Data,
        maxBytes: Int = 240,
        maxCharacters: Int? = nil
    ) -> String? {
        guard maxBytes > 0 else { return "" }
        guard !data.isEmpty else { return "" }
        let upper = min(data.count, maxBytes)
        var sliceEnd = upper
        if upper < data.count {
            let minStart = max(0, upper - 4)
            while sliceEnd > minStart {
                if String(data: data[..<sliceEnd], encoding: .utf8) != nil {
                    break
                }
                sliceEnd -= 1
            }
        }
        guard var decoded = String(data: data[..<sliceEnd], encoding: .utf8) else {
            return nil
        }
        if let maxCharacters {
            decoded = truncateCharacters(decoded, maxCharacters: maxCharacters, suffix: "")
        }
        return decoded
    }

    /// Preserves leading spaces/tabs and trailing newlines verbatim for code and transcript blocks.
    public static func preserveTranscriptBlock(_ text: String) -> String {
        text
    }
}

/// Validation failure reason produced by `CalendarDateTimeValidator` (`O9`).
public enum CalendarValidationError: Error, LocalizedError, Sendable, Equatable {
    case invalidFormat
    case impossibleDate(year: Int, month: Int, day: Int)
    case impossibleTime(hour: Int, minute: Int, second: Int)
    case impossibleTimezoneOffset(hour: Int, minute: Int)

    public var errorDescription: String? {
        switch self {
        case .invalidFormat:
            return "날짜·시간 형식이 올바르지 않습니다."
        case .impossibleDate(let year, let month, let day):
            return String(format: "존재하지 않는 날짜입니다 (%04d-%02d-%02d).", year, month, day)
        case .impossibleTime(let hour, let minute, let second):
            return String(format: "올바르지 않은 시각입니다 (%02d:%02d:%02d).", hour, minute, second)
        case .impossibleTimezoneOffset(let hour, let minute):
            return String(format: "올바르지 않은 시간대 오프셋입니다 (%02d:%02d).", hour, minute)
        }
    }
}

/// Pure Swift Gregorian calendar and clock validator rejecting impossible dates and times (`O9`).
public enum CalendarDateTimeValidator {
    public static func isLeapYear(_ year: Int) -> Bool {
        guard year >= 1 else { return false }
        return (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
    }

    public static func daysInMonth(year: Int, month: Int) -> Int? {
        guard (1...9999).contains(year), (1...12).contains(month) else {
            return nil
        }
        switch month {
        case 1, 3, 5, 7, 8, 10, 12:
            return 31
        case 4, 6, 9, 11:
            return 30
        case 2:
            return isLeapYear(year) ? 29 : 28
        default:
            return nil
        }
    }

    public static func validateDate(year: Int, month: Int, day: Int) -> Result<Void, CalendarValidationError> {
        guard let maxDay = daysInMonth(year: year, month: month), (1...maxDay).contains(day) else {
            return .failure(.impossibleDate(year: year, month: month, day: day))
        }
        return .success(())
    }

    public static func validateTime(hour: Int, minute: Int, second: Int = 0) -> Result<Void, CalendarValidationError> {
        guard (0...23).contains(hour), (0...59).contains(minute), (0...59).contains(second) else {
            return .failure(.impossibleTime(hour: hour, minute: minute, second: second))
        }
        return .success(())
    }

    /// Strictly validates an ISO-8601 date string (`YYYY-MM-DD`).
    public static func validateISODate(_ raw: String) -> Result<DateComponents, CalendarValidationError> {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = trimmed.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 3,
              parts[0].count == 4, parts[1].count == 2, parts[2].count == 2,
              parts.allSatisfy({ $0.allSatisfy(\.isASCII) && $0.allSatisfy(\.isNumber) }),
              let year = Int(parts[0]),
              let month = Int(parts[1]),
              let day = Int(parts[2]) else {
            return .failure(.invalidFormat)
        }
        if case .failure(let error) = validateDate(year: year, month: month, day: day) {
            return .failure(error)
        }
        var components = DateComponents()
        components.calendar = Calendar(identifier: .gregorian)
        components.year = year
        components.month = month
        components.day = day
        return .success(components)
    }

    /// Strictly validates an ISO-8601 date-time string (`YYYY-MM-DDTHH:MM[:SS[.sss]][Z|±HH:MM]`).
    public static func validateISODateTime(_ raw: String) -> Result<DateComponents, CalendarValidationError> {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let separatorIndex = trimmed.firstIndex(where: { $0 == "T" || $0 == "t" }) else {
            return .failure(.invalidFormat)
        }
        let datePart = String(trimmed[..<separatorIndex])
        let restStart = trimmed.index(after: separatorIndex)
        let timeAndZone = String(trimmed[restStart...])
        guard case .success(var components) = validateISODate(datePart) else {
            if case .failure(let dateErr) = validateISODate(datePart) {
                return .failure(dateErr)
            }
            return .failure(.invalidFormat)
        }

        let timeSlice: String
        let tzOffsetSeconds: Int?
        if timeAndZone.hasSuffix("Z") || timeAndZone.hasSuffix("z") {
            timeSlice = String(timeAndZone.dropLast())
            tzOffsetSeconds = 0
        } else if let tzIndex = timeAndZone.lastIndex(where: { $0 == "+" || $0 == "-" }) {
            timeSlice = String(timeAndZone[..<tzIndex])
            let sign = timeAndZone[tzIndex] == "-" ? -1 : 1
            let offsetPart = String(timeAndZone[timeAndZone.index(after: tzIndex)...])
            let offsetPieces = offsetPart.split(separator: ":", omittingEmptySubsequences: false)
            guard offsetPieces.count == 2,
                  offsetPieces[0].count == 2, offsetPieces[1].count == 2,
                  offsetPieces.allSatisfy({ $0.allSatisfy(\.isASCII) && $0.allSatisfy(\.isNumber) }),
                  let tzHour = Int(offsetPieces[0]),
                  let tzMinute = Int(offsetPieces[1]) else {
                return .failure(.invalidFormat)
            }
            guard (0...23).contains(tzHour), (0...59).contains(tzMinute) else {
                return .failure(.impossibleTimezoneOffset(hour: tzHour, minute: tzMinute))
            }
            tzOffsetSeconds = sign * ((tzHour * 3600) + (tzMinute * 60))
        } else {
            timeSlice = timeAndZone
            tzOffsetSeconds = nil
        }

        let mainAndFraction = timeSlice.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        let clockStr = String(mainAndFraction[0])
        if mainAndFraction.count == 2 {
            let frac = mainAndFraction[1]
            guard !frac.isEmpty, frac.allSatisfy({ $0.isASCII && $0.isNumber }) else {
                return .failure(.invalidFormat)
            }
        }
        let clockParts = clockStr.split(separator: ":", omittingEmptySubsequences: false)
        guard clockParts.count == 2 || clockParts.count == 3,
              clockParts[0].count == 2, clockParts[1].count == 2,
              (clockParts.count == 2 || clockParts[2].count == 2),
              clockParts.allSatisfy({ $0.allSatisfy(\.isASCII) && $0.allSatisfy(\.isNumber) }),
              let hour = Int(clockParts[0]),
              let minute = Int(clockParts[1]) else {
            return .failure(.invalidFormat)
        }
        let second = clockParts.count == 3 ? (Int(clockParts[2]) ?? -1) : 0
        if case .failure(let error) = validateTime(hour: hour, minute: minute, second: second) {
            return .failure(error)
        }

        components.hour = hour
        components.minute = minute
        components.second = second
        if let tzOffsetSeconds {
            components.timeZone = TimeZone(secondsFromGMT: tzOffsetSeconds)
        }
        return .success(components)
    }
}

/// Bounded pagination clamping and slicing helpers (`O9`).
public enum BoundedPaging {
    public static let defaultPageLimit = 50
    public static let defaultMessagePageLimit = 100
    public static let maxPageLimit = 100
    public static let defaultAssetConcurrency = 4

    public static func clampLimit(_ requested: Int?) -> Int {
        guard let requested else { return defaultPageLimit }
        return min(max(1, requested), maxPageLimit)
    }

    public static func clampOffset(_ requested: Int?) -> Int {
        max(0, requested ?? 0)
    }

    public static func slice<T>(_ items: [T], limit: Int? = nil, offset: Int? = nil) -> [T] {
        let clampedOffset = clampOffset(offset)
        guard clampedOffset < items.count else { return [] }
        let clampedLimit = clampLimit(limit)
        let upper = min(items.count, clampedOffset + clampedLimit)
        return Array(items[clampedOffset..<upper])
    }
}

/// Cancellation-aware concurrency limiter for bounded image and artifact loading (`O9`).
public actor BoundedConcurrencyGate {
    private struct Waiter {
        let id: UUID
        let continuation: CheckedContinuation<Void, Error>
    }

    public let maxConcurrent: Int
    private var activeCount: Int = 0
    private var waiters: [Waiter] = []

    public init(maxConcurrent: Int = BoundedPaging.defaultAssetConcurrency) {
        self.maxConcurrent = max(1, maxConcurrent)
    }

    public func withPermit<T: Sendable>(
        _ operation: @Sendable () async throws -> T
    ) async throws -> T {
        try await acquire()
        do {
            let value = try await operation()
            release()
            return value
        } catch {
            release()
            throw error
        }
    }

    private func acquire() async throws {
        try Task.checkCancellation()
        if activeCount < maxConcurrent {
            activeCount += 1
            return
        }
        let waiterId = UUID()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                if Task.isCancelled {
                    continuation.resume(throwing: CancellationError())
                    return
                }
                waiters.append(Waiter(id: waiterId, continuation: continuation))
            }
        } onCancel: {
            Task { await self.cancelWaiter(id: waiterId) }
        }
    }

    private func release() {
        while !waiters.isEmpty {
            let next = waiters.removeFirst()
            next.continuation.resume(returning: ())
            return
        }
        activeCount = max(0, activeCount - 1)
    }

    private func cancelWaiter(id: UUID) {
        guard let index = waiters.firstIndex(where: { $0.id == id }) else {
            return
        }
        let removed = waiters.remove(at: index)
        removed.continuation.resume(throwing: CancellationError())
    }
}
