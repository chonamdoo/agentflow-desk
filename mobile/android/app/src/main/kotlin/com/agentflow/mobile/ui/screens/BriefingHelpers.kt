package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.domain.repository.RecentProjectMaterial
import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BriefingSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.HostConnectionNotice
import java.time.Instant
import java.time.ZoneId

enum class HomeStatusPillAction {
    OPEN_HALT,
    OPEN_PAIRING,
    RETRY,
    OPEN_HOST_DETAIL,
    OPEN_APPROVALS,
    OPEN_QA,
    OPEN_SETTINGS,
}

@Immutable
data class HomeStatusPill(
    val label: String,
    val tone: StatusTone,
    val action: HomeStatusPillAction,
)

@Immutable
data class HomeAttentionSectionModel(
    val title: String,
    val badgeText: String,
    val summaryLines: List<String>,
    val cards: List<BoardCard>,
    val pendingConfirmCount: Int,
    val pendingQaCount: Int,
)

@Immutable
data class HomeComposerPermissionMode(
    val label: String,
    val detail: String,
    val isReadOnly: Boolean,
    val policyLabel: String,
)

enum class HomeStarterIcon {
    HEADLINE,
    IDEAS,
    EDIT,
    CHECKLIST,
    FOLDER,
}

sealed interface HomeStarterAction {
    @Immutable
    data class InsertPrompt(val prompt: String) : HomeStarterAction

    @Immutable
    data object OpenProjectPicker : HomeStarterAction
}

@Immutable
data class HomeStarterItem(
    val id: String,
    val label: String,
    val icon: HomeStarterIcon,
    val action: HomeStarterAction,
)

fun resolveHomeComposerPermissionMode(
    writable: Boolean,
    selectedProject: RegisteredProject?,
): HomeComposerPermissionMode? {
    if (!writable) {
        return HomeComposerPermissionMode(
            label = "읽기 전용",
            detail = "이 기기는 읽기 전용 권한으로 연결되어 있어 파일을 바꾸지 않습니다.",
            isReadOnly = true,
            policyLabel = "기기 읽기 전용",
        )
    }
    val projectName = selectedProject?.name ?: "선택한 프로젝트"
    return when (selectedProject?.autonomy?.trim()?.lowercase()) {
        "readonly", "read_only", "read-only" -> HomeComposerPermissionMode(
            label = "읽기 전용",
            detail = "${projectName}는 서버 정책상 읽기 전용으로 설정되어 있습니다.",
            isReadOnly = true,
            policyLabel = "프로젝트 읽기 전용",
        )
        "supervised" -> HomeComposerPermissionMode(
            label = "승인 후 수정",
            detail = "파일을 바꾸기 전에 확인 탭에서 변경 내용을 먼저 검토하고 승인합니다.",
            isReadOnly = false,
            policyLabel = "승인 후 수정 (supervised)",
        )
        "auto" -> HomeComposerPermissionMode(
            label = "자동 수정",
            detail = "${projectName}는 작업공간 자동 수정(auto) 정책이라 별도 승인 없이 파일이 바뀔 수 있습니다.",
            isReadOnly = false,
            policyLabel = "자동 수정 (auto)",
        )
        "full" -> HomeComposerPermissionMode(
            label = "전체 허용",
            detail = "${projectName}는 전체 허용(full) 정책이라 별도 승인 없이 작업이 실행될 수 있습니다.",
            isReadOnly = false,
            policyLabel = "전체 허용 (full)",
        )
        else -> null
    }
}

object HomeBriefingHelpers {
    private val mentionParticles = listOf(
        "님에게", "님께", "님은", "님이", "에게", "에서", "으로", "한테", "이랑", "님", "씨",
        "야", "아", "을", "를", "이", "가", "은", "는", "에", "로", "와", "과", "도", "만", "께", "의", "랑",
    )

    private fun mentionBoundary(ch: Char?): Boolean =
        ch == null || ch.isWhitespace() || ch in "。、，！？：；…—–·”’）」』〉》" ||
            (ch in '!'..'~' && !ch.isLetterOrDigit() && ch !in "_-@")

    private fun mentionPositions(input: String) = sequence {
        var i = 0
        while (i < input.length) {
            when {
                input[i] == '`' -> {
                    val delimiter = if (input.startsWith("```", i)) "```" else "`"
                    val end = input.indexOf(delimiter, i + delimiter.length)
                    if (end < 0) break
                    i = end + delimiter.length
                }
                input.startsWith("http://", i) || input.startsWith("https://", i) || input.startsWith("mailto:", i) ->
                    while (i < input.length && !input[i].isWhitespace()) i++
                else -> {
                    if (input[i] == '@' && (i == 0 || input[i - 1].isWhitespace() || input[i - 1] in "([\u0022'“‘「『")) {
                        yield(i)
                    }
                    i++
                }
            }
        }
    }

    fun containsMention(input: String, slug: String): Boolean = mentionPositions(input).any { at ->
        if (!input.startsWith(slug, at + 1, ignoreCase = true)) return@any false
        val end = at + 1 + slug.length
        mentionBoundary(input.getOrNull(end)) || mentionParticles.any { particle ->
            input.startsWith(particle, end) && mentionBoundary(input.getOrNull(end + particle.length))
        }
    }

    fun mentionSuggestions(input: String, bots: List<BotSummary>): List<BotSummary> {
        val query = RoomThreadReducer.extractAtMentionQuery(input) ?: return emptyList()
        if (input.trimStart().startsWith("/") || mentionPositions(input).singleOrNull() != input.lastIndexOf('@')) {
            return emptyList()
        }
        return bots.filter {
            it.slug.contains(query, ignoreCase = true) ||
                it.displayName.filterNot(Char::isWhitespace).contains(query, ignoreCase = true)
        }
    }

    fun mentionableBots(bots: List<BotSummary>): List<BotSummary> {
        val active = bots.filter { it.stateRaw == "active" }
        val owners = mutableMapOf<String, MutableSet<String>>()
        for (bot in active) {
            for (name in listOf(bot.slug, bot.displayName)) {
                val key = name.filterNot(Char::isWhitespace).lowercase()
                owners.getOrPut(key) { mutableSetOf() }.add(bot.botId)
            }
        }
        return active.filter { bot ->
            bot.hasServerSlug && bot.botId.isNotBlank() && bot.slug.isNotBlank() &&
                bot.slug.none { it.isWhitespace() || it == '@' } &&
                owners[bot.slug.lowercase()]?.singleOrNull() == bot.botId
        }.distinctBy { it.botId }
    }

    fun greetingForHour(hour: Int): String = when (hour) {
        in 5..11 -> "좋은 아침이에요"
        in 12..17 -> "좋은 오후예요"
        else -> "즐거운 저녁이에요"
    }

    fun timeOfDayGreeting(
        epochMs: Long,
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val hour = Instant.ofEpochMilli(epochMs).atZone(zone).hour
        return greetingForHour(hour)
    }

    fun isConnectivityError(message: String?): Boolean {
        val normalized = message?.trim()?.lowercase() ?: return false
        if (normalized.isEmpty()) return false
        return CONNECTIVITY_ERROR_MARKERS.any { normalized.contains(it) }
    }

    fun formatUserFacingError(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || isConnectivityError(trimmed)) {
            return NETWORK_UNREACHABLE_KO
        }
        return trimmed
    }

    fun isEventMaterial(material: RecentProjectMaterial): Boolean =
        (material.kind == "document" || material.kind == "notes") && EVENT_MARKERS.any { material.title.contains(it) }

    fun homeStartItems(selectedProject: RegisteredProject?, material: RecentProjectMaterial? = null): List<HomeStarterItem> {
        if (selectedProject == null) return HOME_NEUTRAL_STARTERS
        if (material == null) return PROJECT_NEUTRAL_FALLBACK_STARTERS
        val next = HomeStarterItem("next-steps", "다음 할 일 정리", HomeStarterIcon.CHECKLIST,
            HomeStarterAction.InsertPrompt("다음에 할 일을 순서대로 정리해 주세요."))
        return when (material.kind) {
            "document", "notes" -> if (isEventMaterial(material)) {
                listOf(
                    HomeStarterItem("check-preparations", "빠진 준비 확인", HomeStarterIcon.CHECKLIST,
                        HomeStarterAction.InsertPrompt("메모를 바탕으로 빠진 준비가 있는지 확인할 점을 정리해 주세요.")),
                    HomeStarterItem("invitation", "초대 문구 쓰기", HomeStarterIcon.EDIT,
                        HomeStarterAction.InsertPrompt("행사 안내를 짧은 초대 문구로 작성해 줘.")),
                    next,
                )
            } else {
                listOf(
                    HomeStarterItem("paragraph", "첫 문단 다듬기", HomeStarterIcon.EDIT,
                        HomeStarterAction.InsertPrompt("원고 첫 문단을 내 말투를 살려 다듬어 줘.")),
                    HomeStarterItem("headline", "제목 제안받기", HomeStarterIcon.HEADLINE,
                        HomeStarterAction.InsertPrompt("이 글의 분위기에 어울리는 제목을 제안해 줘.")),
                    next,
                )
            }
            "code" -> listOf(
                HomeStarterItem("review-change", "변경 내용 검토", HomeStarterIcon.CHECKLIST,
                    HomeStarterAction.InsertPrompt("최근 변경 내용에서 확인할 부분과 테스트를 정리해 줘.")),
                HomeStarterItem("summary", "팀에 공유할 요약", HomeStarterIcon.EDIT,
                    HomeStarterAction.InsertPrompt("최근 작업 내용을 팀 공지로 요약해 줘.")),
                next,
            )
            "data" -> listOf(
                HomeStarterItem("summarize-data", "자료 요약하기", HomeStarterIcon.EDIT,
                    HomeStarterAction.InsertPrompt("자료에서 확인할 수 있는 주요 특징을 정리해 주세요.")),
                PROJECT_NEUTRAL_FALLBACK_STARTERS[1],
                next,
            )
            else -> PROJECT_NEUTRAL_FALLBACK_STARTERS
        }
    }

    private val EVENT_MARKERS = listOf("행사", "일정", "초대", "모임", "낭독회")

    internal fun resolveConnectionNotice(
        hostName: String,
        isReconnecting: Boolean,
        lastSnapshotAt: String?,
        nowMs: Long,
    ): HostConnectionNotice {
        val lastSeenMs = lastSnapshotAt?.let { runCatching { Instant.parse(it).toEpochMilli() }.getOrNull() }
        return HostConnectionNotice(
            label = if (isReconnecting) "에 다시 연결하는 중" else "연결이 끊겼어요",
            lastSeen = lastSeenMs?.let { "${UiFormat.lastSeenLabel(nowMs, it)}까지 받음" },
            canReconnect = !isReconnecting,
            hostName = if (isReconnecting) hostName.trim().ifEmpty { "컴퓨터" } else "",
            isReconnecting = isReconnecting,
        )
    }

    fun resolveTopStatusPill(
        contentState: HomeContentState,
        estopActive: Boolean,
        pendingConfirmCount: Int,
        hostStatus: HostStatus?,
        isOffline: Boolean = false,
    ): HomeStatusPill {
        if (estopActive) {
            return HomeStatusPill("정지 중", StatusTone.FAILED, HomeStatusPillAction.OPEN_HALT)
        }
        return when (contentState) {
            HomeContentState.Unpaired -> HomeStatusPill("기기 연결", StatusTone.IDLE, HomeStatusPillAction.OPEN_PAIRING)
            is HomeContentState.AuthExpired -> HomeStatusPill("재연결 필요", StatusTone.NEEDS, HomeStatusPillAction.OPEN_PAIRING)
            is HomeContentState.Unreachable -> HomeStatusPill("연결 끊김", StatusTone.IDLE, HomeStatusPillAction.RETRY)
            HomeContentState.Loading -> HomeStatusPill("연결 중…", StatusTone.IDLE, HomeStatusPillAction.OPEN_SETTINGS)
            is HomeContentState.Loaded -> when {
                isOffline ->
                    HomeStatusPill("연결 끊김", StatusTone.IDLE, HomeStatusPillAction.RETRY)
                hostStatus != null && hostStatus.mode != HostMode.NORMAL ->
                    HomeStatusPill(hostStatus.mode.labelKo, hostStatus.mode.tone, HomeStatusPillAction.OPEN_HOST_DETAIL)
                pendingConfirmCount > 0 ->
                    HomeStatusPill("확인 $pendingConfirmCount", StatusTone.NEEDS, HomeStatusPillAction.OPEN_APPROVALS)
                else ->
                    HomeStatusPill("연결됨", StatusTone.DONE, HomeStatusPillAction.OPEN_SETTINGS)
            }
        }
    }

    fun resolveHeroStatusPill(
        contentState: HomeContentState,
        estopActive: Boolean,
        pendingConfirmCount: Int,
        pendingQaCount: Int,
        hostStatus: HostStatus?,
        isOffline: Boolean = false,
    ): HomeStatusPill? {
        if (estopActive) {
            return HomeStatusPill("전체 봇 정지 중", StatusTone.FAILED, HomeStatusPillAction.OPEN_HALT)
        }
        return when (contentState) {
            HomeContentState.Unpaired -> HomeStatusPill("기기 연결하기", StatusTone.IDLE, HomeStatusPillAction.OPEN_PAIRING)
            is HomeContentState.AuthExpired -> HomeStatusPill("기기 다시 연결", StatusTone.NEEDS, HomeStatusPillAction.OPEN_PAIRING)
            is HomeContentState.Unreachable, HomeContentState.Loading -> null
            is HomeContentState.Loaded -> when {
                isOffline -> null
                hostStatus != null && hostStatus.mode != HostMode.NORMAL ->
                    HomeStatusPill(hostStatus.mode.labelKo, hostStatus.mode.tone, HomeStatusPillAction.OPEN_HOST_DETAIL)
                pendingConfirmCount > 0 ->
                    HomeStatusPill("확인 ${pendingConfirmCount}건 기다리는 중", StatusTone.NEEDS, HomeStatusPillAction.OPEN_APPROVALS)
                pendingQaCount > 0 ->
                    HomeStatusPill("모바일 QA ${pendingQaCount}건 대기", StatusTone.NEEDS, HomeStatusPillAction.OPEN_QA)
                else -> null
            }
        }
    }

    private val CONNECTIVITY_ERROR_MARKERS = listOf(
        "failed to connect",
        "unable to resolve host",
        "connection refused",
        "connection reset",
        "connect timed out",
        "read timed out",
        "socket timeout",
        "sockettimeoutexception",
        "connectexception",
        "unknownhostexception",
        "econnrefused",
        "ehostunreach",
        "enetunreach",
        "no route to host",
        "network is unreachable",
        "socket closed",
        "broken pipe",
        "unexpected end of stream",
        "end of stream",
        "stream was reset",
        "cleartext",
        "eofexception",
        "socketexception",
        "http://127.0.0.1",
        "https://127.0.0.1",
        "http://localhost",
        "https://localhost",
        "127.0.0.1:",
        "호스트에 연결할 수 없습니다",
        "연결할 수 없습니다",
        "연결 끊김",
        "응답 없음",
    )

    private const val NETWORK_UNREACHABLE_KO =
        "호스트에 연결할 수 없습니다. 데스크톱 상태를 확인한 뒤 다시 시도해 주세요."

    private val HOME_NEUTRAL_STARTERS = listOf(
        HomeStarterItem(
            id = "polish-writing",
            label = "글 다듬기",
            icon = HomeStarterIcon.EDIT,
            action = HomeStarterAction.InsertPrompt("아래 메모를 읽는 사람이 이해하기 쉽게 자연스럽게 다듬어 주세요."),
        ),
        HomeStarterItem(
            id = "organize-todos",
            label = "할 일 정리하기",
            icon = HomeStarterIcon.CHECKLIST,
            action = HomeStarterAction.InsertPrompt("해야 할 일을 우선순위와 순서대로 정리해 주세요."),
        ),
        HomeStarterItem(
            id = "continue-project",
            label = "프로젝트 이어가기",
            icon = HomeStarterIcon.FOLDER,
            action = HomeStarterAction.OpenProjectPicker,
        ),
    )

    private val PROJECT_NEUTRAL_FALLBACK_STARTERS = listOf(
        HomeStarterItem(
            id = "neutral-first-line",
            label = "첫 문장 써 보기",
            icon = HomeStarterIcon.EDIT,
            action = HomeStarterAction.InsertPrompt("어떤 내용부터 시작하면 좋을지 질문해 주세요."),
        ),
        HomeStarterItem(
            id = "neutral-prioritize",
            label = "순서 정하기",
            icon = HomeStarterIcon.CHECKLIST,
            action = HomeStarterAction.InsertPrompt("우선순위를 정할 수 있도록 핵심 기준을 정리해 주세요."),
        ),
        HomeStarterItem(
            id = "neutral-ideas",
            label = "아이디어 모으기",
            icon = HomeStarterIcon.IDEAS,
            action = HomeStarterAction.InsertPrompt("다양한 관점에서 아이디어를 제안해 주세요."),
        ),
    )

    fun buildAttentionSection(
        contentState: HomeContentState,
        pendingConfirmCount: Int,
        pendingQaCount: Int,
        nowMs: Long,
        approvalsAuthoritative: Boolean = true,
    ): HomeAttentionSectionModel? {
        val loaded = contentState as? HomeContentState.Loaded ?: return null
        val snapshot = loaded.snapshot
        val showApprovals = approvalsAuthoritative && snapshot.isApprovalFeedAuthoritative
        val shownBoardCards = visibleBoardCards(snapshot.boardCards, showApprovals)
        val shownApprovals = visibleApprovals(snapshot.approvals, showApprovals)
        val effectivePendingConfirmCount = if (showApprovals) pendingConfirmCount else 0
        val activeCards = shownBoardCards.filter {
            BoardProjection.isAttention(it) || it.cardState == CardState.WORKING
        }
        if (activeCards.isEmpty() && effectivePendingConfirmCount == 0 && pendingQaCount == 0) {
            return null
        }
        val workingCount = activeCards.count { it.cardState == CardState.WORKING }
        val badgeText = when {
            effectivePendingConfirmCount > 0 && workingCount > 0 -> "확인 $effectivePendingConfirmCount · 작업 $workingCount"
            effectivePendingConfirmCount > 0 -> "확인 $effectivePendingConfirmCount"
            workingCount > 0 -> "작업 $workingCount"
            pendingQaCount > 0 -> "QA $pendingQaCount"
            else -> "${activeCards.size}건"
        }
        return HomeAttentionSectionModel(
            title = "진행 · 확인 카드",
            badgeText = badgeText,
            summaryLines = BriefingSummary.lines(shownBoardCards, shownApprovals, nowMs),
            cards = activeCards.take(4),
            pendingConfirmCount = effectivePendingConfirmCount,
            pendingQaCount = pendingQaCount,
        )
    }
}
