package com.agentflow.mobile.core.designsystem.components.nara

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.StarOutline
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowConversationMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.NaraQuestionDockMetrics
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.RoomMessage
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

object TurnJumpRailDefaults {
    const val MIN_VISIBLE_TURNS = 2
    const val DEFAULT_MAX_BOOKMARKS_PER_SCOPE = 64
    const val DEFAULT_MAX_TOTAL_BOOKMARKS = 512
    const val MAX_PREVIEW_CHARS = 120
    const val MAX_SPEAKER_CHARS = 32
    const val MAX_VISIBLE_TICKS = 28
    const val PREFS_NAME = "agentflow_turn_jump_bookmarks"
    const val PREFS_KEY = "bookmarks_v1"
}

@Immutable
data class TurnJumpRailItem(
    val id: String,
    val turnIndex: Int,
    val preview: String,
    val speakerLabel: String,
    val timestamp: String = "",
    val isBookmarked: Boolean = false,
    val hasError: Boolean = false,
)

private const val TURN_JUMP_STATE_PREFIX = "v2;"

private object TurnJumpRailLayoutMetrics {
    val panelMinWidth = AgentFlowConversationMetrics.userBubbleMaxWidth - AgentFlowSpacing.s7u
    val panelMaxWidth = AgentFlowComponentSize.composerPanel
    val panelMaxHeight = NaraQuestionDockMetrics.desktopOptionsMaxHeight + AgentFlowSpacing.s7u
    val sheetMaxHeight = NaraQuestionDockMetrics.desktopOptionsMaxHeight
    val railPhoneMinWidth = AgentFlowComponentSize.controlSm - AgentFlowSpacing.s1u
    val railExpandedMinWidth = AgentFlowComponentSize.controlSm
    val tickActiveWidth = AgentFlowSpacing.s4u
    val tickBookmarkedWidth = AgentFlowComponentSize.iconSm
    val tickErrorWidth = AgentFlowSpacing.s3u
    val tickDefaultWidth = AgentFlowSpacing.s2u
    val tickActiveHeight = AgentFlowLegacySpacing.dp3
    val tickDefaultHeight = AgentFlowSpacing.s0_5u
    val bookmarkDotSize = AgentFlowSpacing.s1_5u
}

fun turnJumpScopeForSession(sessionId: String): String = "session:${sessionId.trim()}"

fun turnJumpScopeForBot(botId: String): String = "bot:${botId.trim()}"

fun turnJumpScopeForRoom(roomId: String): String = "room:${roomId.trim()}"

fun isValidTurnJumpScopeKey(scopeKey: String): Boolean {
    val clean = scopeKey.trim()
    val colon = clean.indexOf(':')
    if (colon <= 0 || colon >= clean.lastIndex) return false
    val kind = clean.substring(0, colon)
    val targetId = clean.substring(colon + 1).trim()
    return kind.isNotEmpty() && targetId.isNotEmpty()
}

fun turnJumpHostOwnerKey(host: HostProfile?): String? {
    if (host == null) return null
    val id = host.id.trim()
    val baseUrl = host.baseUrl.trim()
    val scope = host.scope.trim()
    if (id.isEmpty() || baseUrl.isEmpty() || scope.isEmpty()) return null
    return "${id.length}:$id|${baseUrl.length}:$baseUrl|${host.pairedAtEpochMs}|${scope.length}:$scope"
}

data class TurnJumpBookmarkState(
    val ownerKey: String? = null,
    val orderedEntries: List<Pair<String, String>> = emptyList(),
)

interface TurnJumpBookmarkPersistence {
    fun loadState(): TurnJumpBookmarkState
    fun saveState(state: TurnJumpBookmarkState)
    fun clear()
}

class InMemoryTurnJumpBookmarkPersistence(
    initial: TurnJumpBookmarkState = TurnJumpBookmarkState(),
) : TurnJumpBookmarkPersistence {
    private val lock = Any()
    private var snapshot: TurnJumpBookmarkState = initial.copy(
        orderedEntries = initial.orderedEntries.toList(),
    )

    override fun loadState(): TurnJumpBookmarkState = synchronized(lock) {
        snapshot.copy(orderedEntries = snapshot.orderedEntries.toList())
    }

    override fun saveState(state: TurnJumpBookmarkState) {
        synchronized(lock) {
            snapshot = state.copy(orderedEntries = state.orderedEntries.toList())
        }
    }

    override fun clear() {
        synchronized(lock) {
            snapshot = TurnJumpBookmarkState()
        }
    }
}

class SharedPreferencesTurnJumpBookmarkPersistence(
    private val prefs: SharedPreferences,
    private val key: String = TurnJumpRailDefaults.PREFS_KEY,
) : TurnJumpBookmarkPersistence {
    override fun loadState(): TurnJumpBookmarkState {
        val raw = prefs.getString(key, null) ?: return TurnJumpBookmarkState()
        if (raw.isEmpty()) return TurnJumpBookmarkState()
        val decoded = decodeTurnJumpBookmarkState(raw)
        if (decoded.ownerKey == null) {
            prefs.edit().remove(key).apply()
            return TurnJumpBookmarkState()
        }
        return decoded
    }

    override fun saveState(state: TurnJumpBookmarkState) {
        val encoded = encodeTurnJumpBookmarkState(state)
        if (encoded.isEmpty()) {
            prefs.edit().remove(key).apply()
        } else {
            prefs.edit().putString(key, encoded).apply()
        }
    }

    override fun clear() {
        prefs.edit().remove(key).apply()
    }
}

private fun StringBuilder.appendLengthPrefixed(value: String): StringBuilder =
    append(value.length).append(':').append(value)

private class TurnJumpLengthPrefixedReader(private val raw: String) {
    private var cursor: Int = 0

    fun expectPrefix(prefix: String): Boolean {
        if (!raw.startsWith(prefix, cursor)) return false
        cursor += prefix.length
        return true
    }

    fun readIntUntil(delimiter: Char): Int? {
        val end = raw.indexOf(delimiter, cursor)
        if (end <= cursor) return null
        val parsed = raw.substring(cursor, end).toIntOrNull() ?: return null
        if (parsed < 0) return null
        cursor = end + 1
        return parsed
    }

    fun readLengthPrefixed(): String? {
        val len = readIntUntil(':') ?: return null
        if (len < 0 || len > raw.length - cursor) return null
        val value = raw.substring(cursor, cursor + len)
        cursor += len
        return value
    }

    val isAtEnd: Boolean
        get() = cursor == raw.length
}

fun encodeTurnJumpBookmarkState(state: TurnJumpBookmarkState): String {
    val cleanOwner = state.ownerKey?.trim().orEmpty()
    val validEntries = state.orderedEntries.filter { (scope, id) ->
        isValidTurnJumpScopeKey(scope) && id.isNotBlank()
    }
    if (cleanOwner.isEmpty() || validEntries.isEmpty()) return ""
    val sb = StringBuilder()
    sb.append(TURN_JUMP_STATE_PREFIX)
    sb.appendLengthPrefixed(cleanOwner)
    sb.append(validEntries.size).append(';')
    for ((scope, id) in validEntries) {
        sb.appendLengthPrefixed(scope.trim())
        sb.appendLengthPrefixed(id.trim())
    }
    return sb.toString()
}

fun decodeTurnJumpBookmarkState(raw: String): TurnJumpBookmarkState {
    if (raw.isEmpty() || !raw.startsWith(TURN_JUMP_STATE_PREFIX)) return TurnJumpBookmarkState()
    val reader = TurnJumpLengthPrefixedReader(raw)
    if (!reader.expectPrefix(TURN_JUMP_STATE_PREFIX)) return TurnJumpBookmarkState()
    val owner = reader.readLengthPrefixed()?.trim().orEmpty()
    if (owner.isEmpty()) return TurnJumpBookmarkState()
    val entryCount = reader.readIntUntil(';') ?: return TurnJumpBookmarkState()
    if (entryCount > raw.length / 4) return TurnJumpBookmarkState()
    val entries = ArrayList<Pair<String, String>>(
        entryCount.coerceAtMost(TurnJumpRailDefaults.DEFAULT_MAX_TOTAL_BOOKMARKS),
    )
    for (i in 0 until entryCount) {
        val scope = reader.readLengthPrefixed() ?: return TurnJumpBookmarkState()
        val id = reader.readLengthPrefixed() ?: return TurnJumpBookmarkState()
        val cleanScope = scope.trim()
        val cleanId = id.trim()
        if (isValidTurnJumpScopeKey(cleanScope) && cleanId.isNotEmpty()) {
            entries.add(cleanScope to cleanId)
        }
    }
    if (!reader.isAtEnd) return TurnJumpBookmarkState()
    return TurnJumpBookmarkState(ownerKey = owner, orderedEntries = entries)
}

fun encodeTurnJumpBookmarks(entries: Map<String, List<String>>): String {
    val nonEmpty = entries.filter { (scope, ids) -> isValidTurnJumpScopeKey(scope) && ids.isNotEmpty() }
    if (nonEmpty.isEmpty()) return ""
    val sb = StringBuilder()
    sb.append(nonEmpty.size).append(';')
    for ((scope, ids) in nonEmpty) {
        sb.appendLengthPrefixed(scope)
        sb.append(ids.size).append(';')
        for (id in ids) {
            sb.appendLengthPrefixed(id)
        }
    }
    return sb.toString()
}

fun decodeTurnJumpBookmarks(raw: String): Map<String, List<String>> {
    if (raw.isEmpty()) return emptyMap()
    val reader = TurnJumpLengthPrefixedReader(raw)
    val scopeCount = reader.readIntUntil(';') ?: return emptyMap()
    if (scopeCount > raw.length) return emptyMap()
    val result = LinkedHashMap<String, List<String>>()
    for (i in 0 until scopeCount) {
        val scope = reader.readLengthPrefixed() ?: return emptyMap()
        val idCount = reader.readIntUntil(';') ?: return emptyMap()
        if (idCount > raw.length) return emptyMap()
        val ids = ArrayList<String>(idCount.coerceAtMost(TurnJumpRailDefaults.DEFAULT_MAX_BOOKMARKS_PER_SCOPE))
        for (j in 0 until idCount) {
            val id = reader.readLengthPrefixed() ?: return emptyMap()
            if (id.isNotBlank()) ids.add(id)
        }
        if (isValidTurnJumpScopeKey(scope) && ids.isNotEmpty()) {
            result[scope] = ids
        }
    }
    if (!reader.isAtEnd) return emptyMap()
    return result
}

class TurnJumpBookmarkStore(
    private val persistence: TurnJumpBookmarkPersistence = InMemoryTurnJumpBookmarkPersistence(),
    private val maxPerScope: Int = TurnJumpRailDefaults.DEFAULT_MAX_BOOKMARKS_PER_SCOPE,
    private val maxTotalEntries: Int = TurnJumpRailDefaults.DEFAULT_MAX_TOTAL_BOOKMARKS,
    initialOwnerKey: String? = null,
) {
    private val lock = Any()
    private val effectiveMaxPerScope = maxPerScope.coerceAtLeast(1)
    private val effectiveMaxTotal = maxTotalEntries.coerceAtLeast(1)
    private val byScope = LinkedHashMap<String, MutableList<String>>()
    private val insertionOrder = ArrayDeque<Pair<String, String>>()
    private var currentOwnerKey: String? = null
    private val _snapshots = MutableStateFlow<Map<String, Set<String>>>(emptyMap())
    val snapshots: StateFlow<Map<String, Set<String>>> = _snapshots.asStateFlow()

    init {
        synchronized(lock) {
            val loaded = runCatching { persistence.loadState() }.getOrDefault(TurnJumpBookmarkState())
            val cleanInitialOwner = initialOwnerKey?.trim()?.takeIf { it.isNotEmpty() }
            val loadedOwner = loaded.ownerKey?.trim()?.takeIf { it.isNotEmpty() }
            if (loadedOwner == null && loaded.orderedEntries.isNotEmpty()) {
                persistence.clear()
                currentOwnerKey = cleanInitialOwner
            } else if (loadedOwner != null && cleanInitialOwner != null && loadedOwner != cleanInitialOwner) {
                persistence.clear()
                currentOwnerKey = cleanInitialOwner
            } else {
                currentOwnerKey = cleanInitialOwner ?: loadedOwner
                for ((rawScope, rawId) in loaded.orderedEntries) {
                    val scope = rawScope.trim()
                    val id = rawId.trim()
                    if (!isValidTurnJumpScopeKey(scope) || id.isEmpty()) continue
                    insertUnlocked(scope, id)
                }
                evictUnlocked()
            }
            _snapshots.value = buildSnapshotUnlocked()
        }
    }

    fun syncHost(ownerKey: String?) {
        val cleanOwner = ownerKey?.trim()?.takeIf { it.isNotEmpty() }
        synchronized(lock) {
            if (cleanOwner == null) {
                clearAllUnlocked()
                return
            }
            val ownerMismatch = currentOwnerKey != null && currentOwnerKey != cleanOwner
            val hasUnownedEntries = currentOwnerKey == null && insertionOrder.isNotEmpty()
            if (ownerMismatch || hasUnownedEntries) {
                clearAllUnlocked()
            }
            currentOwnerKey = cleanOwner
        }
    }

    fun toggle(scope: String, itemId: String): Boolean {
        val cleanScope = scope.trim()
        val cleanId = itemId.trim()
        if (!isValidTurnJumpScopeKey(cleanScope) || cleanId.isEmpty()) return false
        synchronized(lock) {
            val ownerKey = currentOwnerKey ?: return false
            val list = byScope[cleanScope]
            val added: Boolean
            if (list != null && list.remove(cleanId)) {
                insertionOrder.remove(cleanScope to cleanId)
                if (list.isEmpty()) {
                    byScope.remove(cleanScope)
                }
                added = false
            } else {
                insertUnlocked(cleanScope, cleanId)
                evictUnlocked()
                added = true
            }
            _snapshots.value = buildSnapshotUnlocked()
            if (insertionOrder.isEmpty()) {
                persistence.clear()
            } else {
                persistence.saveState(buildPersistableStateUnlocked(ownerKey))
            }
            return added
        }
    }

    fun isBookmarked(scope: String, itemId: String): Boolean {
        val cleanScope = scope.trim()
        val cleanId = itemId.trim()
        if (!isValidTurnJumpScopeKey(cleanScope) || cleanId.isEmpty()) return false
        return synchronized(lock) {
            byScope[cleanScope]?.contains(cleanId) == true
        }
    }

    fun bookmarkedIds(scope: String): Set<String> {
        val cleanScope = scope.trim()
        if (!isValidTurnJumpScopeKey(cleanScope)) return emptySet()
        return synchronized(lock) {
            byScope[cleanScope]?.toCollection(LinkedHashSet()) ?: emptySet()
        }
    }

    fun scopeCount(scope: String): Int {
        val cleanScope = scope.trim()
        if (!isValidTurnJumpScopeKey(cleanScope)) return 0
        return synchronized(lock) {
            byScope[cleanScope]?.size ?: 0
        }
    }

    fun totalCount(): Int = synchronized(lock) {
        insertionOrder.size
    }

    fun clearScope(scope: String) {
        val cleanScope = scope.trim()
        if (!isValidTurnJumpScopeKey(cleanScope)) return
        synchronized(lock) {
            val changed = byScope.remove(cleanScope) != null
            if (!changed) return
            insertionOrder.removeAll { it.first == cleanScope }
            _snapshots.value = buildSnapshotUnlocked()
            val ownerKey = currentOwnerKey
            if (insertionOrder.isEmpty() || ownerKey == null) {
                persistence.clear()
            } else {
                persistence.saveState(buildPersistableStateUnlocked(ownerKey))
            }
        }
    }

    fun clearAll() {
        synchronized(lock) {
            clearAllUnlocked()
        }
    }

    private fun clearAllUnlocked() {
        byScope.clear()
        insertionOrder.clear()
        currentOwnerKey = null
        _snapshots.value = emptyMap()
        persistence.clear()
    }

    private fun insertUnlocked(scope: String, id: String) {
        val list = byScope.getOrPut(scope) { mutableListOf() }
        if (list.remove(id)) {
            insertionOrder.remove(scope to id)
        }
        list.add(id)
        insertionOrder.addLast(scope to id)
        while (list.size > effectiveMaxPerScope) {
            val evicted = list.removeAt(0)
            insertionOrder.remove(scope to evicted)
        }
    }

    private fun evictUnlocked() {
        while (insertionOrder.size > effectiveMaxTotal) {
            val (evictedScope, evictedId) = insertionOrder.removeFirst()
            val list = byScope[evictedScope] ?: continue
            list.remove(evictedId)
            if (list.isEmpty()) {
                byScope.remove(evictedScope)
            }
        }
    }

    private fun buildPersistableStateUnlocked(ownerKey: String): TurnJumpBookmarkState =
        TurnJumpBookmarkState(
            ownerKey = ownerKey,
            orderedEntries = insertionOrder.toList(),
        )

    private fun buildSnapshotUnlocked(): Map<String, Set<String>> {
        val copy = LinkedHashMap<String, Set<String>>(byScope.size)
        for ((scope, ids) in byScope) {
            if (ids.isNotEmpty()) {
                copy[scope] = ids.toCollection(LinkedHashSet())
            }
        }
        return copy
    }
}

val LocalTurnJumpBookmarkStore = staticCompositionLocalOf { TurnJumpBookmarkStore() }

@Composable
fun rememberTurnJumpBookmarkStore(
    prefsName: String = TurnJumpRailDefaults.PREFS_NAME,
    key: String = TurnJumpRailDefaults.PREFS_KEY,
): TurnJumpBookmarkStore {
    val context = LocalContext.current
    return remember(context, prefsName, key) {
        val appContext = context.applicationContext ?: context
        val prefs = appContext.getSharedPreferences(prefsName, Context.MODE_PRIVATE)
        TurnJumpBookmarkStore(
            persistence = SharedPreferencesTurnJumpBookmarkPersistence(prefs = prefs, key = key),
        )
    }
}

private val TURN_TIMESTAMP_FORMATTER: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm")

internal fun sanitizeTurnJumpText(raw: String, maxChars: Int = TurnJumpRailDefaults.MAX_PREVIEW_CHARS): String {
    if (maxChars <= 0) return ""
    val normalized = buildString(raw.length.coerceAtMost(maxChars + 16)) {
        var lastWasSpace = true
        for (ch in raw) {
            val isSpace = ch.isWhitespace()
            if (isSpace) {
                if (!lastWasSpace) {
                    append(' ')
                    lastWasSpace = true
                }
            } else {
                append(ch)
                lastWasSpace = false
            }
        }
    }.trim()
    if (normalized.length <= maxChars) return normalized
    return normalized.take((maxChars - 1).coerceAtLeast(1)).trimEnd() + "…"
}

internal fun formatTurnJumpTimestamp(epochMs: Long): String {
    if (epochMs <= 0L) return ""
    return runCatching {
        Instant.ofEpochMilli(epochMs).atZone(ZoneId.systemDefault()).format(TURN_TIMESTAMP_FORMATTER)
    }.getOrDefault("")
}

fun extractSessionTurnJumpItems(
    messages: List<ProjectSessionMessage>,
    bookmarkedIds: Set<String> = emptySet(),
): List<TurnJumpRailItem> {
    val out = ArrayList<TurnJumpRailItem>(messages.size)
    for (message in messages) {
        val content = message.displayContent.ifBlank { message.content }
        val questionPreview = message.userQuestion?.questions?.firstOrNull()?.question.orEmpty()
        val hasContent = content.isNotBlank() ||
            questionPreview.isNotBlank() ||
            message.isError ||
            message.toolCalls.isNotEmpty()
        if (!hasContent) continue
        val speaker = when (message.role) {
            BotChatRole.USER -> "나"
            BotChatRole.ASSISTANT -> "어시스턴트"
            BotChatRole.SYSTEM -> "시스템"
            BotChatRole.TOOL -> "도구"
        }
        val rawPreview = when {
            content.isNotBlank() -> content
            questionPreview.isNotBlank() -> questionPreview
            message.isError -> "오류"
            else -> "도구 실행"
        }
        out.add(
            TurnJumpRailItem(
                id = message.messageId,
                turnIndex = out.size,
                preview = sanitizeTurnJumpText(rawPreview),
                speakerLabel = sanitizeTurnJumpText(speaker, TurnJumpRailDefaults.MAX_SPEAKER_CHARS),
                timestamp = formatTurnJumpTimestamp(message.createdAtEpochMs),
                isBookmarked = message.messageId in bookmarkedIds,
                hasError = message.isError,
            ),
        )
    }
    return out
}

fun extractBotTurnJumpItems(
    messages: List<BotChatMessage>,
    botDisplayName: String,
    bookmarkedIds: Set<String> = emptySet(),
): List<TurnJumpRailItem> {
    val cleanBotName = botDisplayName.trim().ifBlank { "봇" }
    val out = ArrayList<TurnJumpRailItem>(messages.size)
    for (message in messages) {
        val hasContent = message.content.isNotBlank() || message.toolEvents.isNotEmpty()
        if (!hasContent) continue
        val speaker = when (message.role) {
            BotChatRole.USER -> "나"
            BotChatRole.ASSISTANT -> cleanBotName
            BotChatRole.SYSTEM -> "시스템"
            BotChatRole.TOOL -> "도구"
        }
        val rawPreview = message.content.ifBlank { "도구 실행" }
        out.add(
            TurnJumpRailItem(
                id = message.messageId,
                turnIndex = out.size,
                preview = sanitizeTurnJumpText(rawPreview),
                speakerLabel = sanitizeTurnJumpText(speaker, TurnJumpRailDefaults.MAX_SPEAKER_CHARS),
                timestamp = formatTurnJumpTimestamp(message.createdAtEpochMs),
                isBookmarked = message.messageId in bookmarkedIds,
                hasError = false,
            ),
        )
    }
    return out
}

fun extractRoomTurnJumpItems(
    messages: List<RoomMessage>,
    participantNames: Map<String, String> = emptyMap(),
    bookmarkedIds: Set<String> = emptySet(),
): List<TurnJumpRailItem> {
    val out = ArrayList<TurnJumpRailItem>(messages.size)
    for (message in messages) {
        if (message.isPassSignal) continue
        val hasContent = message.content.isNotBlank() || message.isFailed || message.toolEvents.isNotEmpty()
        if (!hasContent) continue
        val speaker = when {
            message.isUser -> "나"
            message.isSystem -> "시스템"
            else -> {
                val botId = message.senderBotId?.trim().orEmpty()
                participantNames[botId]?.trim()?.takeIf { it.isNotEmpty() }
                    ?: botId.ifBlank { "봇" }
            }
        }
        val rawPreview = when {
            message.content.isNotBlank() -> message.content
            message.isFailed -> "응답 실패"
            else -> "도구 실행"
        }
        out.add(
            TurnJumpRailItem(
                id = message.messageId,
                turnIndex = out.size,
                preview = sanitizeTurnJumpText(rawPreview),
                speakerLabel = sanitizeTurnJumpText(speaker, TurnJumpRailDefaults.MAX_SPEAKER_CHARS),
                timestamp = formatTurnJumpTimestamp(message.createdAtEpochMs),
                isBookmarked = message.messageId in bookmarkedIds,
                hasError = message.isFailed,
            ),
        )
    }
    return out
}

fun filterTurnJumpItems(
    items: List<TurnJumpRailItem>,
    bookmarkedOnly: Boolean,
): List<TurnJumpRailItem> = if (bookmarkedOnly) items.filter { it.isBookmarked } else items

fun clampTurnStepIndex(
    currentIndex: Int,
    delta: Int,
    totalCount: Int,
): Int? {
    if (totalCount <= 0) return null
    if (currentIndex < 0) {
        return if (delta >= 0) 0 else totalCount - 1
    }
    return (currentIndex + delta).coerceIn(0, totalCount - 1)
}

fun resolveNextTurnJumpTarget(
    items: List<TurnJumpRailItem>,
    activeItemId: String?,
    delta: Int,
    bookmarkedOnly: Boolean,
): TurnJumpRailItem? {
    val filtered = filterTurnJumpItems(items, bookmarkedOnly)
    if (filtered.isEmpty()) return null
    val currentFilteredIndex = if (activeItemId != null) {
        filtered.indexOfFirst { it.id == activeItemId }
    } else {
        -1
    }
    if (currentFilteredIndex >= 0) {
        if (bookmarkedOnly) {
            val targetIndex = currentFilteredIndex + delta
            return if (targetIndex in filtered.indices) filtered[targetIndex] else null
        }
        val nextIndex = clampTurnStepIndex(currentFilteredIndex, delta, filtered.size) ?: return null
        return filtered[nextIndex]
    }
    val activeTurnIndex = activeItemId?.let { id -> items.firstOrNull { it.id == id }?.turnIndex }
    if (activeTurnIndex == null) {
        val target = clampTurnStepIndex(-1, delta, filtered.size) ?: return null
        return filtered[target]
    }
    return if (delta >= 0) {
        filtered.firstOrNull { it.turnIndex > activeTurnIndex }
            ?: if (bookmarkedOnly) null else filtered.last()
    } else {
        filtered.lastOrNull { it.turnIndex < activeTurnIndex }
            ?: if (bookmarkedOnly) null else filtered.first()
    }
}

fun sampleRailTickItems(
    items: List<TurnJumpRailItem>,
    maxTicks: Int = TurnJumpRailDefaults.MAX_VISIBLE_TICKS,
): List<TurnJumpRailItem> {
    if (items.isEmpty()) return emptyList()
    val cap = maxTicks.coerceAtLeast(2)
    if (items.size <= cap) return items
    val last = items.lastIndex
    val out = ArrayList<TurnJumpRailItem>(cap)
    for (slot in 0 until cap) {
        val start = ((slot.toLong() * items.size) / cap).toInt().coerceIn(0, last)
        val endExclusive = (((slot + 1L) * items.size) / cap).toInt().coerceIn(start + 1, items.size)
        val chosen = when (slot) {
            0 -> items[0]
            cap - 1 -> items[last]
            else -> {
                val bucket = items.subList(start, endExclusive)
                bucket.firstOrNull { it.isBookmarked }
                    ?: bucket.firstOrNull { it.hasError }
                    ?: bucket[bucket.size / 2]
            }
        }
        out.add(chosen)
    }
    return out
}

@Composable
fun NaraTurnJumpRail(
    items: List<TurnJumpRailItem>,
    listState: LazyListState,
    scopeKey: String,
    modifier: Modifier = Modifier,
    conversationKey: String? = scopeKey,
    authExpired: Boolean = false,
    scopeRevoked: Boolean = false,
    bookmarkStore: TurnJumpBookmarkStore = LocalTurnJumpBookmarkStore.current,
    resolveItemIndex: (TurnJumpRailItem) -> Int? = { it.turnIndex },
    scrollKeyForItem: (TurnJumpRailItem) -> Any = { it.id },
    onBeforeJump: () -> Unit = {},
    onToggleBookmark: ((TurnJumpRailItem, Boolean) -> Unit)? = null,
) {
    if (items.size < TurnJumpRailDefaults.MIN_VISIBLE_TURNS ||
        authExpired ||
        scopeRevoked ||
        !isValidTurnJumpScopeKey(scopeKey)
    ) {
        return
    }

    val tokens = AgentFlowTokens.colors
    val coroutineScope = rememberCoroutineScope()
    val configuration = LocalConfiguration.current
    val tier = resolveNaraLayoutTier(configuration.screenWidthDp, configuration.screenHeightDp)
    val isPhone = tier == NaraLayoutTier.PHONE

    val bookmarkSnapshots by bookmarkStore.snapshots.collectAsState()
    val scopedBookmarks = bookmarkSnapshots[scopeKey.trim()].orEmpty()
    val mergedItems = remember(items, scopedBookmarks) {
        items.map { item ->
            val marked = item.isBookmarked || item.id in scopedBookmarks
            if (marked == item.isBookmarked) item else item.copy(isBookmarked = marked)
        }
    }

    var expanded by remember(conversationKey, authExpired, scopeRevoked) { mutableStateOf(false) }
    var bookmarkedOnly by remember(conversationKey, authExpired, scopeRevoked) { mutableStateOf(false) }

    LaunchedEffect(conversationKey, authExpired, scopeRevoked) {
        expanded = false
        bookmarkedOnly = false
    }

    val scrollKeysByItemId = remember(mergedItems, scrollKeyForItem) {
        mergedItems.associate { item -> scrollKeyForItem(item) to item.id }
    }
    val activeItemId by remember(listState, scrollKeysByItemId, mergedItems) {
        derivedStateOf {
            val visibleMatch = listState.layoutInfo.visibleItemsInfo.firstNotNullOfOrNull { info ->
                scrollKeysByItemId[info.key]
            }
            visibleMatch ?: mergedItems.firstOrNull()?.id
        }
    }

    val filteredItems = remember(mergedItems, bookmarkedOnly) {
        filterTurnJumpItems(mergedItems, bookmarkedOnly)
    }
    val bookmarkedCount = remember(mergedItems) { mergedItems.count { it.isBookmarked } }
    val ticks = remember(filteredItems) {
        sampleRailTickItems(if (filteredItems.isNotEmpty()) filteredItems else mergedItems)
    }

    val jumpToItem: (TurnJumpRailItem, Boolean) -> Unit = { target, closeAfter ->
        val listIndex = resolveItemIndex(target)
        if (listIndex != null && listIndex >= 0) {
            onBeforeJump()
            coroutineScope.launch {
                listState.animateScrollToItem(listIndex)
            }
        }
        if (closeAfter) {
            expanded = false
        }
    }

    val stepBy: (Int) -> Unit = { delta ->
        val target = resolveNextTurnJumpTarget(mergedItems, activeItemId, delta, bookmarkedOnly)
        if (target != null && target.id != activeItemId) {
            jumpToItem(target, false)
        }
    }

    val toggleBookmark: (TurnJumpRailItem) -> Unit = { item ->
        val nowBookmarked = bookmarkStore.toggle(scopeKey, item.id)
        onToggleBookmark?.invoke(item, nowBookmarked)
    }

    val prevTarget = resolveNextTurnJumpTarget(mergedItems, activeItemId, -1, bookmarkedOnly)
    val nextTarget = resolveNextTurnJumpTarget(mergedItems, activeItemId, 1, bookmarkedOnly)
    val canStepPrev = prevTarget != null && prevTarget.id != activeItemId
    val canStepNext = nextTarget != null && nextTarget.id != activeItemId

    Box(modifier = modifier.fillMaxSize()) {
        if (!isPhone && expanded) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(tokens.scrim.copy(alpha = 0.25f))
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = { expanded = false },
                    ),
            )
            Surface(
                modifier = Modifier
                    .align(Alignment.CenterEnd)
                    .padding(end = AgentFlowSpacing.s9u, top = AgentFlowSpacing.s4u, bottom = AgentFlowSpacing.s4u)
                    .widthIn(
                        min = TurnJumpRailLayoutMetrics.panelMinWidth,
                        max = TurnJumpRailLayoutMetrics.panelMaxWidth,
                    )
                    .heightIn(max = TurnJumpRailLayoutMetrics.panelMaxHeight)
                    .testTag("nara-turn-jump-panel"),
                shape = RoundedCornerShape(AgentFlowRadius.xl),
                color = tokens.sheetBg,
                border = BorderStroke(AgentFlowBorder.hairline, tokens.line2),
                tonalElevation = AgentFlowSpacing.s1u,
                shadowElevation = AgentFlowSpacing.s2u,
            ) {
                TurnJumpNavigatorPanel(
                    items = filteredItems,
                    totalCount = mergedItems.size,
                    bookmarkedCount = bookmarkedCount,
                    bookmarkedOnly = bookmarkedOnly,
                    activeItemId = activeItemId,
                    canStepPrev = canStepPrev,
                    canStepNext = canStepNext,
                    onToggleBookmarkedOnly = { bookmarkedOnly = !bookmarkedOnly },
                    onClearFilter = { bookmarkedOnly = false },
                    onStepPrev = { stepBy(-1) },
                    onStepNext = { stepBy(1) },
                    onSelectItem = { item -> jumpToItem(item, true) },
                    onToggleBookmark = toggleBookmark,
                    onClose = { expanded = false },
                    showHeaderClose = true,
                )
            }
        }

        TurnJumpTickRail(
            ticks = ticks,
            activeItemId = activeItemId,
            bookmarkedCount = bookmarkedCount,
            expanded = expanded,
            isPhone = isPhone,
            canStepPrev = canStepPrev,
            canStepNext = canStepNext,
            onToggleExpand = { expanded = !expanded },
            onStepPrev = { stepBy(-1) },
            onStepNext = { stepBy(1) },
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = AgentFlowSpacing.s1u),
        )
    }

    if (isPhone && expanded) {
        NaraSheet(
            title = "대화 목차",
            onDismiss = { expanded = false },
            sheetId = "turn-jump-rail:$scopeKey",
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = TurnJumpRailLayoutMetrics.sheetMaxHeight)
                    .testTag("nara-turn-jump-panel"),
            ) {
                TurnJumpNavigatorPanel(
                    items = filteredItems,
                    totalCount = mergedItems.size,
                    bookmarkedCount = bookmarkedCount,
                    bookmarkedOnly = bookmarkedOnly,
                    activeItemId = activeItemId,
                    canStepPrev = canStepPrev,
                    canStepNext = canStepNext,
                    onToggleBookmarkedOnly = { bookmarkedOnly = !bookmarkedOnly },
                    onClearFilter = { bookmarkedOnly = false },
                    onStepPrev = { stepBy(-1) },
                    onStepNext = { stepBy(1) },
                    onSelectItem = { item -> jumpToItem(item, true) },
                    onToggleBookmark = toggleBookmark,
                    onClose = { expanded = false },
                    showHeaderClose = false,
                )
            }
        }
    }
}

@Composable
private fun TurnJumpTickRail(
    ticks: List<TurnJumpRailItem>,
    activeItemId: String?,
    bookmarkedCount: Int,
    expanded: Boolean,
    isPhone: Boolean,
    canStepPrev: Boolean,
    canStepNext: Boolean,
    onToggleExpand: () -> Unit,
    onStepPrev: () -> Unit,
    onStepNext: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val surfaceColor = if (expanded) tokens.s2 else tokens.s1.copy(alpha = 0.92f)
    val borderColor = if (expanded) tokens.accent else tokens.line

    Column(
        modifier = modifier
            .widthIn(
                min = if (isPhone) {
                    TurnJumpRailLayoutMetrics.railPhoneMinWidth
                } else {
                    TurnJumpRailLayoutMetrics.railExpandedMinWidth
                },
            )
            .clip(pillShape)
            .background(surfaceColor, pillShape)
            .border(AgentFlowBorder.hairline, borderColor, pillShape)
            .padding(vertical = AgentFlowSpacing.s1_5u, horizontal = AgentFlowSpacing.s1u)
            .testTag("nara-turn-jump-rail"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        if (!isPhone) {
            Box(
                modifier = Modifier
                    .size(AgentFlowComponentSize.iconMd)
                    .clip(CircleShape)
                    .clickable(
                        enabled = canStepPrev,
                        role = Role.Button,
                        onClick = onStepPrev,
                    )
                    .semantics { contentDescription = "이전 턴으로 이동" },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = DsIcons.ChevronUp,
                    contentDescription = null,
                    tint = if (canStepPrev) tokens.fg2 else tokens.fg4,
                    modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                )
            }
        }
        Column(
            modifier = Modifier
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .clickable(
                    role = Role.Button,
                    onClickLabel = "대화 목차 열기",
                    onClick = onToggleExpand,
                )
                .padding(horizontal = AgentFlowSpacing.s0_5u, vertical = AgentFlowSpacing.s1u)
                .semantics {
                    contentDescription = if (bookmarkedCount > 0) {
                        "대화 목차 열기, 별표 ${bookmarkedCount}개"
                    } else {
                        "대화 목차 열기"
                    }
                },
            horizontalAlignment = Alignment.End,
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            ticks.forEach { tick ->
                val isActive = tick.id == activeItemId
                val tickWidth = when {
                    isActive -> TurnJumpRailLayoutMetrics.tickActiveWidth
                    tick.isBookmarked -> TurnJumpRailLayoutMetrics.tickBookmarkedWidth
                    tick.hasError -> TurnJumpRailLayoutMetrics.tickErrorWidth
                    else -> TurnJumpRailLayoutMetrics.tickDefaultWidth
                }
                val tickHeight = if (isActive || tick.isBookmarked) {
                    TurnJumpRailLayoutMetrics.tickActiveHeight
                } else {
                    TurnJumpRailLayoutMetrics.tickDefaultHeight
                }
                val tickColor = when {
                    isActive -> tokens.action
                    tick.hasError -> tokens.failed
                    tick.isBookmarked -> tokens.needs
                    else -> tokens.fg4
                }
                Box(
                    modifier = Modifier
                        .width(tickWidth)
                        .height(tickHeight)
                        .clip(RoundedCornerShape(AgentFlowRadius.pill))
                        .background(tickColor),
                )
            }
        }
        if (bookmarkedCount > 0) {
            Box(
                modifier = Modifier
                    .size(TurnJumpRailLayoutMetrics.bookmarkDotSize)
                    .clip(CircleShape)
                    .background(tokens.needs),
            )
        }
        if (!isPhone) {
            Box(
                modifier = Modifier
                    .size(AgentFlowComponentSize.iconMd)
                    .clip(CircleShape)
                    .clickable(
                        enabled = canStepNext,
                        role = Role.Button,
                        onClick = onStepNext,
                    )
                    .semantics { contentDescription = "다음 턴으로 이동" },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = DsIcons.ChevronDown,
                    contentDescription = null,
                    tint = if (canStepNext) tokens.fg2 else tokens.fg4,
                    modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                )
            }
        }
    }
}

@Composable
private fun TurnJumpNavigatorPanel(
    items: List<TurnJumpRailItem>,
    totalCount: Int,
    bookmarkedCount: Int,
    bookmarkedOnly: Boolean,
    activeItemId: String?,
    canStepPrev: Boolean,
    canStepNext: Boolean,
    onToggleBookmarkedOnly: () -> Unit,
    onClearFilter: () -> Unit,
    onStepPrev: () -> Unit,
    onStepNext: () -> Unit,
    onSelectItem: (TurnJumpRailItem) -> Unit,
    onToggleBookmark: (TurnJumpRailItem) -> Unit,
    onClose: () -> Unit,
    showHeaderClose: Boolean,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(
                horizontal = if (showHeaderClose) AgentFlowSpacing.s3u else AgentFlowSpacing.zero,
                vertical = if (showHeaderClose) AgentFlowSpacing.s2_5u else AgentFlowSpacing.s1u,
            ),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (showHeaderClose) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Text(
                    text = "대화 목차",
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "${items.size}/${totalCount}",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                )
                IconButton(
                    onClick = onClose,
                    modifier = Modifier.size(AgentFlowComponentSize.controlSm),
                ) {
                    Icon(
                        imageVector = DsIcons.Close,
                        contentDescription = "닫기",
                        tint = tokens.fg2,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                }
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            val filterShape = RoundedCornerShape(AgentFlowRadius.pill)
            Row(
                modifier = Modifier
                    .clip(filterShape)
                    .background(if (bookmarkedOnly) tokens.accentTint else tokens.s2, filterShape)
                    .border(
                        AgentFlowBorder.hairline,
                        if (bookmarkedOnly) tokens.accent else tokens.line,
                        filterShape,
                    )
                    .clickable(role = Role.Button, onClick = onToggleBookmarkedOnly)
                    .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1_5u)
                    .semantics { selected = bookmarkedOnly }
                    .testTag("nara-turn-jump-filter-bookmarked"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Icon(
                    imageVector = if (bookmarkedOnly) Icons.Rounded.Star else Icons.Rounded.StarOutline,
                    contentDescription = null,
                    tint = if (bookmarkedOnly) tokens.needs else tokens.fg2,
                    modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                )
                Text(
                    text = if (bookmarkedCount > 0) "별표만 $bookmarkedCount" else "별표만",
                    style = MaterialTheme.typography.labelMedium,
                    color = if (bookmarkedOnly) tokens.accentTintInk else tokens.fg2,
                    maxLines = 1,
                )
            }
            if (!showHeaderClose) {
                Text(
                    text = "${items.size}/${totalCount}개",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                )
            }
            Spacer(modifier = Modifier.weight(1f))
            IconButton(
                onClick = onStepPrev,
                enabled = canStepPrev,
                modifier = Modifier
                    .size(AgentFlowComponentSize.controlSm)
                    .testTag("nara-turn-jump-prev"),
            ) {
                Icon(
                    imageVector = DsIcons.ChevronUp,
                    contentDescription = "이전 턴",
                    tint = if (canStepPrev) tokens.fg else tokens.fg4,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            }
            IconButton(
                onClick = onStepNext,
                enabled = canStepNext,
                modifier = Modifier
                    .size(AgentFlowComponentSize.controlSm)
                    .testTag("nara-turn-jump-next"),
            ) {
                Icon(
                    imageVector = DsIcons.ChevronDown,
                    contentDescription = "다음 턴",
                    tint = if (canStepNext) tokens.fg else tokens.fg4,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            }
        }
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        if (items.isEmpty()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = AgentFlowSpacing.s5u),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Text(
                    text = "별표한 턴이 없어요.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
                if (bookmarkedOnly) {
                    TextButton(onClick = onClearFilter) {
                        Text(text = "전체 보기", color = tokens.action)
                    }
                }
            }
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxWidth(),
                contentPadding = PaddingValues(bottom = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                items(
                    items = items,
                    key = { it.id },
                ) { item ->
                    TurnJumpRow(
                        item = item,
                        isActive = item.id == activeItemId,
                        onSelect = { onSelectItem(item) },
                        onToggleBookmark = { onToggleBookmark(item) },
                    )
                }
            }
        }
    }
}

@Composable
private fun TurnJumpRow(
    item: TurnJumpRailItem,
    isActive: Boolean,
    onSelect: () -> Unit,
    onToggleBookmark: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val rowShape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(rowShape)
            .background(if (isActive) tokens.sel else tokens.s1, rowShape)
            .border(
                AgentFlowBorder.hairline,
                when {
                    isActive -> tokens.accent
                    item.hasError -> tokens.failed
                    else -> tokens.line
                },
                rowShape,
            )
            .clickable(role = Role.Button, onClick = onSelect)
            .padding(
                start = AgentFlowSpacing.s2_5u,
                top = AgentFlowSpacing.s2u,
                bottom = AgentFlowSpacing.s2u,
                end = AgentFlowSpacing.s1u,
            )
            .semantics { selected = isActive }
            .testTag("nara-turn-jump-item-${item.id}"),
        verticalAlignment = Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Text(
                    text = "#${item.turnIndex + 1}",
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold),
                    color = if (isActive) tokens.accent else tokens.fg3,
                )
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                        .background(tokens.s2)
                        .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = item.speakerLabel,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg2,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (item.hasError) {
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(AgentFlowRadius.sm))
                            .background(tokens.failed.copy(alpha = 0.14f))
                            .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s0_5u),
                    ) {
                        Text(
                            text = "오류",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.failed,
                            maxLines = 1,
                        )
                    }
                }
                Spacer(modifier = Modifier.weight(1f))
                if (item.timestamp.isNotBlank()) {
                    Text(
                        text = item.timestamp,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                        maxLines = 1,
                    )
                }
            }
            Text(
                text = item.preview,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        IconButton(
            onClick = onToggleBookmark,
            modifier = Modifier
                .size(NaraTouchMetrics.touchTarget)
                .testTag("nara-turn-jump-star-${item.id}"),
        ) {
            Icon(
                imageVector = if (item.isBookmarked) Icons.Rounded.Star else Icons.Rounded.StarOutline,
                contentDescription = if (item.isBookmarked) "별표 해제" else "별표 추가",
                tint = if (item.isBookmarked) tokens.needs else tokens.fg3,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
        }
    }
}
