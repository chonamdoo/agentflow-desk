package com.agentflow.mobile.core.designsystem.components.nara

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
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

object TurnJumpRailDefaults {
    const val SHOW_ON_MOBILE = false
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
    return
}
