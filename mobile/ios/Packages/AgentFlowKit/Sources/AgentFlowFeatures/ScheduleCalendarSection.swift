import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

extension ScheduleCalendarSnapshot {
    func timeBasisDescription(calendar: Calendar) -> String {
        let target = calendarOccurrences == nil ? "다음 실행 시각" : "달력의 날짜와 실행 시각"
        let queryZone = timezone.trimmingCharacters(in: .whitespacesAndNewlines)
        var basis = "\(target)은 기기 시간대(\(calendar.timeZone.identifier))로 표시합니다."
        if !queryZone.isEmpty {
            basis += " 서버의 일정 조회 기준은 \(queryZone)입니다."
        }
        let reservations = routines.map { routine in
            let zone = routine.timezone?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let label = zone.isEmpty ? "시간대 미확인" : zone
            let name = [routine.botName, routine.displayTitleKo].filter { !$0.isEmpty }.joined(separator: " · ")
            return "\(name) — \(label)"
        }
        if reservations.isEmpty { return basis }
        return ([basis, "예약 시간대가 다르면 표시 날짜나 시각이 달라질 수 있습니다."] + reservations).joined(separator: "\n")
    }
}

struct ScheduleTimeHelpButton: View {
    @Binding var isExpanded: Bool

    var body: some View {
        AgentFlowCircleIconButton(
            systemName: "info.circle",
            accessibilityLabel: isExpanded ? "시간대 안내 닫기" : "시간대 안내",
            accessibilityIdentifier: "schedule-calendar-time-help"
        ) {
            isExpanded.toggle()
        }
        .accessibilityHint(isExpanded ? "" : "표시 시각과 예약 시간대의 기준을 확인합니다.")
        .help("표시 시각과 예약 시간대 확인")
    }
}

struct ScheduleCalendarSection: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @Binding var showsTimeBasis: Bool
    let snapshot: ScheduleCalendarSnapshot

    let window: ScheduleCalendarWindow
    let calendar: Calendar
    private var occurrences: [ScheduleCalendarOccurrence] { snapshot.occurrences }
    let isLoading: Bool
    let today: Date
    let onChangeWindow: (ScheduleCalendarWindow) -> Void
    let onReload: () -> Void
    let onOpenOccurrence: (ScheduleCalendarOccurrence) -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            navigationRow(palette: palette)
            rangeRow
            if showsTimeBasis {
                Text(snapshot.timeBasisDescription(calendar: calendar))
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("schedule-calendar-time-description")
            }
            switch window.range {
            case .day:
                EmptyView()
            case .week:
                weekStrip(palette: palette)
            case .month:
                monthGrid(palette: palette)
            }
            occurrenceList(palette: palette)
        }
    }

    private var listedOccurrences: [ScheduleCalendarOccurrence] {
        switch window.range {
        case .day, .week:
            return window.occurrencesInWindow(occurrences)
        case .month:
            return window.occurrences(occurrences, on: window.selectedDay, calendar: calendar)
        }
    }

    private func navigationRow(palette: AgentFlowPalette) -> some View {
        let title = Text(window.title(calendar: calendar))
            .font(AgentFlowFont.title.weight(.bold))
            .foregroundStyle(palette.fg)
            .accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("schedule-calendar-title")
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: AgentFlowSpace.u1) {
                title.fixedSize()
                Spacer(minLength: 0)
                stepButtons
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                title.fixedSize(horizontal: false, vertical: true)
                HStack(spacing: AgentFlowSpace.u1) { stepButtons }
            }
        }
    }

    private var rangeRow: some View {
        HStack(spacing: AgentFlowSpace.u1_5) {
            AgentFlowSegmentedTabs(
                ScheduleCalendarRange.allCases,
                selected: window.range,
                separated: true,
                label: { $0.label },
                identifier: { "schedule-calendar-range-\($0.rawValue)" },
                select: { onChangeWindow(window.switching(to: $0, calendar: calendar)) }
            )
            ScheduleTimeHelpButton(isExpanded: $showsTimeBasis)
        }
    }

    @ViewBuilder
    private var stepButtons: some View {
        AgentFlowCircleIconButton(
            systemName: "chevron.left",
            accessibilityLabel: "이전 \(window.range.label)",
            accessibilityIdentifier: "schedule-calendar-prev"
        ) {
            onChangeWindow(window.shifted(by: -1, calendar: calendar))
        }
        Button("오늘") {
            onChangeWindow(window.selecting(today, calendar: calendar))
        }
        .buttonStyle(SurfaceSecondaryButtonStyle())
        .fixedSize()
        .disabled(calendar.isDate(window.selectedDay, inSameDayAs: today))
        .accessibilityIdentifier("schedule-calendar-today")
        AgentFlowCircleIconButton(
            systemName: "chevron.right",
            accessibilityLabel: "다음 \(window.range.label)",
            accessibilityIdentifier: "schedule-calendar-next"
        ) {
            onChangeWindow(window.shifted(by: 1, calendar: calendar))
        }
    }

    private func weekStrip(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1_5) {
            ForEach(window.days(calendar: calendar), id: \.self) { day in
                dayCell(day, weekdayLabel: ScheduleCalendarWindow.weekdayLabel(of: day, calendar: calendar), palette: palette)
            }
        }
    }

    private func monthGrid(palette: AgentFlowPalette) -> some View {
        let cells = window.monthGrid(calendar: calendar)
        let rows = stride(from: 0, to: cells.count, by: 7).map { Array(cells[$0..<min($0 + 7, cells.count)]) }
        return VStack(spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u1) {
                ForEach(ScheduleCalendarWindow.mondayFirstWeekdayLabels, id: \.self) { label in
                    Text(label)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .frame(maxWidth: .infinity)
                        .accessibilityHidden(true)
                }
            }
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(spacing: AgentFlowSpace.u1) {
                    ForEach(Array(row.enumerated()), id: \.offset) { _, day in
                        if let day {
                            dayCell(day, weekdayLabel: nil, palette: palette)
                        } else {
                            Color.clear
                                .frame(maxWidth: .infinity)
                                .accessibilityHidden(true)
                        }
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func dayCell(_ day: Date, weekdayLabel: String?, palette: AgentFlowPalette) -> some View {
        let isSelected = calendar.isDate(day, inSameDayAs: window.selectedDay)
        let isToday = calendar.isDate(day, inSameDayAs: today)
        let count = window.occurrences(occurrences, on: day, calendar: calendar).count
        let dayNumber = calendar.component(.day, from: day)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        return Button {
            withAnimation(reduceMotion ? nil : AgentFlowMotion.spring) {
                onChangeWindow(window.selecting(day, calendar: calendar))
            }
        } label: {
            VStack(spacing: AgentFlowSpace.u1) {
                if let weekdayLabel {
                    Text(weekdayLabel)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg2)
                }
                Text("\(dayNumber)")
                    .font(AgentFlowFont.ui.weight(.bold))
                    .foregroundStyle(isSelected ? palette.actionInk : palette.fg)
                    .frame(width: AgentFlowComponentSize.avatarSm, height: AgentFlowComponentSize.avatarSm)
                    .background(Circle().fill(isSelected ? palette.action : Color.clear))
                Circle()
                    .fill(count > 0 ? palette.accent : Color.clear)
                    .frame(width: AgentFlowSpace.u1, height: AgentFlowSpace.u1)
            }
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
            .padding(.vertical, AgentFlowSpace.u1)
            .background(shape.fill(isSelected ? palette.accentTint : palette.s1))
            .overlay(shape.strokeBorder(isSelected ? palette.accent : (isToday ? palette.line2 : palette.line), lineWidth: AgentFlowBorder.hairline))
            .contentShape(shape)
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(dayAccessibilityLabel(day, count: count, isToday: isToday))
        .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("schedule-calendar-day-\(dayNumber)")
    }

    private func dayAccessibilityLabel(_ day: Date, count: Int, isToday: Bool) -> String {
        let parts = calendar.dateComponents([.month, .day], from: day)
        let weekday = ScheduleCalendarWindow.weekdayLabel(of: day, calendar: calendar)
        let base = "\(parts.month ?? 0)월 \(parts.day ?? 0)일 \(weekday)요일"
        let todayText = isToday ? ", 오늘" : ""
        let countText = count > 0 ? ", 실행 \(count)건" : ", 실행 없음"
        return base + todayText + countText
    }

    private func occurrenceList(palette: AgentFlowPalette) -> some View {
        let items = listedOccurrences
        return VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(window.range == .month ? listTitleForSelectedDay : "일정별 다음 실행")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                AgentFlowCircleIconButton(
                    systemName: "arrow.clockwise",
                    accessibilityLabel: "일정 새로고침",
                    accessibilityIdentifier: "schedule-calendar-reload",
                    action: onReload
                )
                .disabled(isLoading)
            }
            .padding(.bottom, AgentFlowSpace.u2)
            if items.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(isLoading ? "일정을 불러오는 중…" : window.emptyListTitle(for: occurrences))
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                    if !isLoading {
                        Text("새 스케줄을 만들거나 다른 기간으로 이동해 보세요.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
                .padding(.vertical, AgentFlowSpace.u3)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("schedule-calendar-empty")
            } else {
                ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                    if index > 0 {
                        Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                    }
                    occurrenceRow(item, palette: palette)
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    private var listTitleForSelectedDay: String {
        let parts = calendar.dateComponents([.month, .day], from: window.selectedDay)
        return "\(parts.month ?? 0)월 \(parts.day ?? 0)일 실행"
    }

    private func occurrenceRow(_ item: ScheduleCalendarOccurrence, palette: AgentFlowPalette) -> some View {
        Button {
            onOpenOccurrence(item)
        } label: {
            HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(item.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(item.isPaused ? palette.fg3 : palette.fg)
                        .lineLimit(2)
                    Text(occurrenceDetail(item))
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(3)
                }
                Spacer(minLength: 0)
                StatusPill(text: item.statusLabel, tone: item.statusTone)
            }
            .padding(.vertical, AgentFlowSpace.u3)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("schedule-occurrence-\(item.routineId)")
    }

    private func occurrenceDetail(_ item: ScheduleCalendarOccurrence) -> String {
        let at = item.scheduledAt
        let parts = calendar.dateComponents([.month, .day, .hour, .minute], from: at)
        let weekday = ScheduleCalendarWindow.weekdayLabel(of: at, calendar: calendar)
        let time = String(format: "%02d:%02d", parts.hour ?? 0, parts.minute ?? 0)
        var segments = ["\(parts.month ?? 0)월 \(parts.day ?? 0)일 (\(weekday)) \(time)", item.botName]
        if !item.scheduleSummary.isEmpty {
            segments.append(item.scheduleSummary)
        }
        return segments.joined(separator: " · ")
    }
}
