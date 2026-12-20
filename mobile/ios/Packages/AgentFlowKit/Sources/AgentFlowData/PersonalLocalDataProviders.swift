import AgentFlowDomain
import Foundation
#if canImport(EventKit)
import EventKit
#endif
#if canImport(Contacts)
import Contacts
#endif

public protocol PersonalCalendarBusyProviding: Sendable {
    func authorizationState() -> PersonalCalendarAuthorizationState
    func requestAccess() async -> PersonalCalendarAuthorizationState
    func availableCalendars() -> [PersonalCalendarDescriptor]
    func fetchBusyIntervals(
        calendarIds: Set<String>,
        scope: PersonalCalendarBusyScope
    ) throws -> [PersonalBusyInterval]
}

public enum PersonalContactSanitizer {
    public static let maxFieldLength = 256

    public static func sanitizeSingleField(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let filteredScalars = raw.unicodeScalars.filter { scalar in
            !CharacterSet.controlCharacters.contains(scalar)
        }
        let cleaned = String(String.UnicodeScalarView(filteredScalars))
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return nil }
        if cleaned.count <= maxFieldLength {
            return cleaned
        }
        return String(cleaned.prefix(maxFieldLength))
    }

    public static func extractAllowedFields(
        from candidate: PersonalRawContactCandidate,
        allowedFields: [PersonalContactField]
    ) -> PersonalContactPickerOutcome {
        var result: [PersonalContactField: String] = [:]
        for field in allowedFields {
            let rawValue: String?
            switch field {
            case .displayName:
                rawValue = candidate.displayName
            case .phone:
                rawValue = candidate.phone
            case .email:
                rawValue = candidate.email
            case .organization:
                rawValue = candidate.organization
            }
            if let clean = sanitizeSingleField(rawValue) {
                result[field] = clean
            }
        }
        guard !result.isEmpty else {
            return .noMatchingFields
        }
        return .selected(PersonalSelectedContactPayload(fields: result))
    }

    #if canImport(Contacts)
    public static func extractAllowedFields(
        from contact: CNContact,
        allowedFields: [PersonalContactField]
    ) -> PersonalContactPickerOutcome {
        let formattedName = CNContactFormatter.string(from: contact, style: .fullName)
        let candidate = PersonalRawContactCandidate(
            displayName: formattedName,
            phone: contact.phoneNumbers.first?.value.stringValue,
            email: contact.emailAddresses.first.map { String($0.value) },
            organization: contact.organizationName
        )
        return extractAllowedFields(from: candidate, allowedFields: allowedFields)
    }
    #endif
}

public final class EventKitCalendarBusyProvider: PersonalCalendarBusyProviding, @unchecked Sendable {
    #if canImport(EventKit)
    private let store = EKEventStore()
    #endif

    public init() {}

    public func authorizationState() -> PersonalCalendarAuthorizationState {
        #if canImport(EventKit)
        let status = EKEventStore.authorizationStatus(for: .event)
        switch status {
        case .fullAccess:
            return .fullAccess
        case .writeOnly:
            return .writeOnly
        case .denied:
            return .denied
        case .restricted:
            return .restricted
        case .notDetermined:
            return .notDetermined
        @unknown default:
            return .restricted
        }
        #else
        return .restricted
        #endif
    }

    public func requestAccess() async -> PersonalCalendarAuthorizationState {
        #if canImport(EventKit)
        let current = authorizationState()
        if current != .notDetermined {
            return current
        }
        do {
            _ = try await store.requestFullAccessToEvents()
        } catch {
            return authorizationState()
        }
        return authorizationState()
        #else
        return .restricted
        #endif
    }

    public func availableCalendars() -> [PersonalCalendarDescriptor] {
        #if canImport(EventKit)
        guard authorizationState().canReadBusyIntervals else { return [] }
        return store.calendars(for: .event)
            .map { calendar in
                PersonalCalendarDescriptor(
                    id: calendar.calendarIdentifier,
                    title: calendar.title,
                    sourceTitle: calendar.source?.title ?? ""
                )
            }
            .sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        #else
        return []
        #endif
    }

    public func fetchBusyIntervals(
        calendarIds: Set<String>,
        scope: PersonalCalendarBusyScope
    ) throws -> [PersonalBusyInterval] {
        #if canImport(EventKit)
        let state = authorizationState()
        guard state.canReadBusyIntervals else {
            throw DomainError.serverRefused(
                code: "calendar_permission_\(state.rawValue)",
                message: state.guidanceKo
            )
        }
        let calendars = store.calendars(for: .event).filter { calendar in
            calendarIds.contains(calendar.calendarIdentifier)
        }
        guard !calendars.isEmpty else {
            return []
        }
        let predicate = store.predicateForEvents(
            withStart: scope.startDate,
            end: scope.endDate,
            calendars: calendars
        )
        let events = store.events(matching: predicate)
        var intervals: [PersonalBusyInterval] = []
        intervals.reserveCapacity(events.count)
        for event in events {
            if event.status == .canceled || event.availability == .free {
                continue
            }
            guard let start = event.startDate, let end = event.endDate else {
                continue
            }
            let clippedStart = max(start, scope.startDate)
            let clippedEnd = min(end, scope.endDate)
            if let interval = PersonalBusyInterval(start: clippedStart, end: clippedEnd) {
                intervals.append(interval)
            }
        }
        return intervals.sorted()
        #else
        throw DomainError.serverRefused(code: "calendar_unavailable", message: "이 기기에서는 캘린더를 조회할 수 없습니다.")
        #endif
    }
}
