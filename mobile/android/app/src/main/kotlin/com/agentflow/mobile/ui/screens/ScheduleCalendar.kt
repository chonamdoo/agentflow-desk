package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ScheduleUpcomingItem
import com.agentflow.mobile.ui.UiFormat
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.collections.immutable.ImmutableList

internal enum class CalendarRange(val label: String) {
    Day("일간"), Week("주간"), Month("월간");

    fun move(day: LocalDate, direction: Long): LocalDate = when (this) {
        Day -> day.plusDays(direction)
        Week -> day.plusWeeks(direction)
        Month -> day.plusMonths(direction)
    }

    fun dates(day: LocalDate): List<LocalDate> {
        val start = when (this) {
            Day -> day
            Week -> day.minusDays(day.dayOfWeek.value - 1L)
            Month -> day.withDayOfMonth(1)
        }
        return List((move(start, 1).toEpochDay() - start.toEpochDay()).toInt()) { start.plusDays(it.toLong()) }
    }
}

private val dateLabel = DateTimeFormatter.ofPattern("uuuu년 M월 d일 (E)", Locale.KOREAN)

@Composable
internal fun ScheduleCalendar(nowMs: Long, queryZone: String, upcoming: ImmutableList<ScheduleUpcomingItem>) {
    val colors = AgentFlowTokens.colors
    val zone = ZoneId.systemDefault()
    fun localDate(ms: Long) = Instant.ofEpochMilli(ms).atZone(zone).toLocalDate()
    val today = localDate(nowMs)
    var savedDay by rememberSaveable { mutableStateOf<Long?>(null) }
    val day = savedDay?.let(LocalDate::ofEpochDay) ?: today
    var range by rememberSaveable { mutableStateOf(CalendarRange.Day) }
    var help by rememberSaveable { mutableStateOf(false) }
    val scheduled = upcoming.groupBy { localDate(it.scheduledAtEpochMs) }
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(day.format(dateLabel), Modifier.weight(1f), color = colors.fg, style = MaterialTheme.typography.titleMedium)
            IconButton(onClick = { help = !help }) {
                Icon(DsIcons.Info, if (help) "시간 기준 닫기" else "시간 기준 보기", tint = colors.fg2)
            }
        }
        if (help) {
            Text(
                "이 기기의 시간(${zone.id})으로 표시합니다. 조회 기준은 ${queryZone.ifBlank { "미확인" }}입니다. 예약마다 실행 시간대가 다를 수 있습니다.",
                color = colors.fg2,
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = { savedDay = range.move(day, -1).toEpochDay() }) {
                Icon(DsIcons.Chevron, "이전 기간", Modifier.rotate(180f), tint = colors.fg)
            }
            TextAction(label = "오늘", onClick = { savedDay = null })
            IconButton(onClick = { savedDay = range.move(day, 1).toEpochDay() }) {
                Icon(DsIcons.Chevron, "다음 기간", tint = colors.fg)
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            CalendarRange.entries.forEach { mode ->
                val active = range == mode
                Box(
                    Modifier.weight(1f).heightIn(min = AgentFlowComponentSize.controlLg)
                        .background(if (active) colors.accentTint else colors.s1, MaterialTheme.shapes.medium)
                        .border(AgentFlowBorder.hairline, if (active) colors.accent else colors.line, MaterialTheme.shapes.medium)
                        .selectable(active, role = Role.Tab) { range = mode },
                    contentAlignment = Alignment.Center,
                ) {
                    Text(mode.label, color = if (active) colors.accentTintInk else colors.fg2)
                }
            }
        }
        if (range != CalendarRange.Day) {
            val dates = range.dates(day)
            val offset = dates.first().dayOfWeek.value - 1
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val minimum = AgentFlowComponentSize.controlMd
                val compact = maxWidth + AgentFlowSpacing.s4u < minimum * 7
                val columns = if (compact) 4 else 7
                val start = if (compact) 0 else offset
                val width = if (compact) maxWidth else maxOf(maxWidth, minimum * columns)
                val cell = width / columns
                Column(Modifier.requiredWidth(width)) {
                    if (!compact) {
                        Row {
                            "월화수목금토일".forEach {
                                Box(Modifier.width(cell), contentAlignment = Alignment.Center) {
                                    Text(it.toString(), color = colors.fg2, style = MaterialTheme.typography.labelMedium)
                                }
                            }
                        }
                    }
                    repeat((dates.size + start + columns - 1) / columns) { week ->
                        Row {
                            repeat(columns) { col ->
                                val date = dates.getOrNull(week * columns + col - start)
                                if (date == null) {
                                    Box(Modifier.width(cell))
                                } else {
                                    val active = date == day
                                    val count = scheduled[date]?.size ?: 0
                                    Column(
                                        Modifier.width(cell).heightIn(min = AgentFlowComponentSize.controlLg)
                                            .background(if (active) colors.accentTint else colors.s1, MaterialTheme.shapes.medium)
                                            .semantics { contentDescription = "${date.format(dateLabel)} 예정 ${count}건" }
                                            .selectable(active, role = Role.Button) { savedDay = date.toEpochDay() },
                                        horizontalAlignment = Alignment.CenterHorizontally,
                                        verticalArrangement = Arrangement.Center,
                                    ) {
                                        if (compact) {
                                            Text("월화수목금토일"[date.dayOfWeek.value - 1].toString(), color = colors.fg2, style = MaterialTheme.typography.labelSmall)
                                        }
                                        Text(date.dayOfMonth.toString(), color = if (active) colors.accentTintInk else colors.fg)
                                        if (count > 0) Box(Modifier.size(AgentFlowSpacing.s1u).background(colors.accent, CircleShape))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        val items = scheduled[day].orEmpty().sortedBy { it.scheduledAtEpochMs }
        if (items.isEmpty()) {
            Text("불러온 일정 중 이 날짜에 예정된 실행이 없습니다.", color = colors.fg2, style = MaterialTheme.typography.bodyMedium)
        }
        items.forEach { item ->
            Row(
                Modifier.fillMaxWidth().background(colors.accentTint, MaterialTheme.shapes.medium).padding(AgentFlowSpacing.s3u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                Text(UiFormat.clock(item.scheduledAtEpochMs, zone), color = colors.accentTintInk, style = MaterialTheme.typography.titleSmall)
                Text(item.title, Modifier.weight(1f), color = colors.fg)
            }
        }
    }
}
