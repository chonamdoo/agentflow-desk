package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import com.agentflow.mobile.core.designsystem.components.nara.InMemoryTurnJumpBookmarkPersistence
import com.agentflow.mobile.core.designsystem.components.nara.LocalTurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.NaraTurnJumpRail
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpBookmarkPersistence
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpBookmarkState
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.TurnJumpRailItem
import com.agentflow.mobile.core.designsystem.components.nara.clampTurnStepIndex
import com.agentflow.mobile.core.designsystem.components.nara.decodeTurnJumpBookmarkState
import com.agentflow.mobile.core.designsystem.components.nara.decodeTurnJumpBookmarks
import com.agentflow.mobile.core.designsystem.components.nara.encodeTurnJumpBookmarkState
import com.agentflow.mobile.core.designsystem.components.nara.encodeTurnJumpBookmarks
import com.agentflow.mobile.core.designsystem.components.nara.extractBotTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.extractRoomTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.extractSessionTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.filterTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.isValidTurnJumpScopeKey
import com.agentflow.mobile.core.designsystem.components.nara.resolveNextTurnJumpTarget
import com.agentflow.mobile.core.designsystem.components.nara.sampleRailTickItems
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpHostOwnerKey
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForBot
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForRoom
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForSession
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.RoomMessagesPage
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.repository.AccessForbiddenException
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.domain.repository.RoomSubmission
import com.agentflow.mobile.domain.repository.isForbiddenScopeCode
import com.agentflow.mobile.ui.screens.shouldClearBotTurnJumpScope
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import java.io.IOException
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w400dp-h800dp-xhdpi")
class TurnJumpRailTests {
    @get:Rule val compose = createComposeRule()

    @Test
    fun extractsSessionTurnsWithIndexingErrorsQuestionsAndBookmarks() {
        val longBody = "가".repeat(160)
        val messages = listOf(
            ProjectSessionMessage(
                messageId = "s-1",
                role = BotChatRole.USER,
                content = "  첫 번째   질문입니다\n줄바꿈 포함 ",
                createdAtEpochMs = 1_700_000_000_000L,
            ),
            ProjectSessionMessage(
                messageId = "s-empty",
                role = BotChatRole.ASSISTANT,
                content = "   ",
            ),
            ProjectSessionMessage(
                messageId = "s-2",
                role = BotChatRole.ASSISTANT,
                content = longBody,
                isError = true,
            ),
            ProjectSessionMessage(
                messageId = "s-3",
                role = BotChatRole.ASSISTANT,
                content = "",
                userQuestion = SessionUserQuestion(
                    requestId = "req-1",
                    status = "pending",
                    questions = persistentListOf(
                        SessionQuestion(
                            id = "q-1",
                            question = "어느 브랜치에서 진행할까요?",
                        ),
                    ),
                ),
            ),
        )

        val extracted = extractSessionTurnJumpItems(messages, bookmarkedIds = setOf("s-2"))

        assertEquals(3, extracted.size)
        assertEquals(0, extracted[0].turnIndex)
        assertEquals("s-1", extracted[0].id)
        assertEquals("나", extracted[0].speakerLabel)
        assertEquals("첫 번째 질문입니다 줄바꿈 포함", extracted[0].preview)
        assertTrue(extracted[0].timestamp.matches(Regex("\\d{2}:\\d{2}")))
        assertFalse(extracted[0].isBookmarked)
        assertFalse(extracted[0].hasError)

        assertEquals(1, extracted[1].turnIndex)
        assertEquals("s-2", extracted[1].id)
        assertEquals("어시스턴트", extracted[1].speakerLabel)
        assertEquals(120, extracted[1].preview.length)
        assertTrue(extracted[1].preview.endsWith("…"))
        assertTrue(extracted[1].isBookmarked)
        assertTrue(extracted[1].hasError)

        assertEquals(2, extracted[2].turnIndex)
        assertEquals("s-3", extracted[2].id)
        assertEquals("어느 브랜치에서 진행할까요?", extracted[2].preview)
    }

    @Test
    fun extractsBotTurnsWithDisplayNameAndSkipsBlankMessages() {
        val messages = listOf(
            BotChatMessage(
                messageId = "b-1",
                conversationId = "c-1",
                seq = 1,
                role = BotChatRole.USER,
                content = "배포 상태 확인해줘",
            ),
            BotChatMessage(
                messageId = "b-blank",
                conversationId = "c-1",
                seq = 2,
                role = BotChatRole.ASSISTANT,
                content = "",
            ),
            BotChatMessage(
                messageId = "b-2",
                conversationId = "c-1",
                seq = 3,
                role = BotChatRole.ASSISTANT,
                content = "정상 운영 중입니다.",
                createdAtEpochMs = 1_700_000_060_000L,
            ),
        )

        val extracted = extractBotTurnJumpItems(messages, botDisplayName = "운영 봇", bookmarkedIds = setOf("b-1"))

        assertEquals(2, extracted.size)
        assertEquals("나", extracted[0].speakerLabel)
        assertTrue(extracted[0].isBookmarked)
        assertEquals("운영 봇", extracted[1].speakerLabel)
        assertEquals(1, extracted[1].turnIndex)
        assertEquals("정상 운영 중입니다.", extracted[1].preview)
    }

    @Test
    fun extractsMultiBotRoomTurnsSkippingPassSignalsAndFlaggingFailures() {
        val messages = listOf(
            RoomMessage(
                messageId = "r-1",
                roomId = "room-a",
                senderRole = "user",
                content = "@alpha @beta 설계 검토 부탁해",
            ),
            RoomMessage(
                messageId = "r-pass",
                roomId = "room-a",
                senderRole = "assistant",
                senderBotId = "alpha",
                content = "(pass)",
            ),
            RoomMessage(
                messageId = "r-2",
                roomId = "room-a",
                senderRole = "assistant",
                senderBotId = "alpha",
                content = "API 경계가 명확합니다.",
            ),
            RoomMessage(
                messageId = "r-3",
                roomId = "room-a",
                senderRole = "assistant",
                senderBotId = "beta",
                content = "",
                status = "failed",
            ),
        )

        val extracted = extractRoomTurnJumpItems(
            messages = messages,
            participantNames = mapOf("alpha" to "알파", "beta" to "베타"),
            bookmarkedIds = setOf("r-2"),
        )

        assertEquals(3, extracted.size)
        assertEquals("나", extracted[0].speakerLabel)
        assertEquals(0, extracted[0].turnIndex)
        assertEquals("알파", extracted[1].speakerLabel)
        assertTrue(extracted[1].isBookmarked)
        assertEquals(1, extracted[1].turnIndex)
        assertEquals("베타", extracted[2].speakerLabel)
        assertEquals("응답 실패", extracted[2].preview)
        assertTrue(extracted[2].hasError)
        assertEquals(2, extracted[2].turnIndex)
    }

    private fun testHost(
        id: String = "host-1",
        baseUrl: String = "https://host-1.ts.net",
        scope: String = "mobile:owner",
        pairedAtEpochMs: Long = 1000L,
    ) = HostProfile(
        id = id,
        displayName = "Host",
        baseUrl = baseUrl,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        scope = scope,
        pairedAtEpochMs = pairedAtEpochMs,
    )

    @Test
    fun bookmarksAreIsolatedPerScopeAndPersistAcrossReload() {
        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val persistence = InMemoryTurnJumpBookmarkPersistence()
        val store = TurnJumpBookmarkStore(persistence = persistence, initialOwnerKey = ownerKey)
        val sessionScope = turnJumpScopeForSession("sess-1")
        val botScope = turnJumpScopeForBot("bot-1")
        val roomScope = turnJumpScopeForRoom("room-1")

        assertEquals("session:sess-1", sessionScope)
        assertEquals("bot:bot-1", botScope)
        assertEquals("room:room-1", roomScope)

        assertTrue(store.toggle(sessionScope, "m-1"))
        assertTrue(store.toggle(botScope, "m-1"))
        assertTrue(store.toggle(roomScope, "m-2"))

        assertTrue(store.isBookmarked(sessionScope, "m-1"))
        assertTrue(store.isBookmarked(botScope, "m-1"))
        assertFalse(store.isBookmarked(roomScope, "m-1"))
        assertTrue(store.isBookmarked(roomScope, "m-2"))

        val reloaded = TurnJumpBookmarkStore(persistence = persistence)
        reloaded.syncHost(ownerKey)
        assertEquals(setOf("m-1"), reloaded.bookmarkedIds(sessionScope))
        assertEquals(setOf("m-1"), reloaded.bookmarkedIds(botScope))
        assertEquals(setOf("m-2"), reloaded.bookmarkedIds(roomScope))

        assertFalse(reloaded.toggle(sessionScope, "m-1"))
        assertFalse(reloaded.isBookmarked(sessionScope, "m-1"))
        assertTrue(reloaded.isBookmarked(botScope, "m-1"))
        assertTrue(reloaded.isBookmarked(roomScope, "m-2"))
    }

    @Test
    fun syncHostPreservesColdLaunchAndWipesOnMismatchScopeChangeDisconnectAndLegacyData() {
        val hostA = requireNotNull(turnJumpHostOwnerKey(testHost(id = "a", scope = "mobile:owner")))
        val hostADowngraded = requireNotNull(turnJumpHostOwnerKey(testHost(id = "a", scope = "mobile:readonly")))
        val hostARepaired = requireNotNull(turnJumpHostOwnerKey(testHost(id = "a", pairedAtEpochMs = 2000L)))
        val hostB = requireNotNull(turnJumpHostOwnerKey(testHost(id = "b")))
        assertNull(turnJumpHostOwnerKey(null))
        assertNull(turnJumpHostOwnerKey(testHost(id = " ")))
        assertNull(turnJumpHostOwnerKey(testHost(scope = "")))

        val persistence = InMemoryTurnJumpBookmarkPersistence()
        val store = TurnJumpBookmarkStore(persistence = persistence, initialOwnerKey = hostA)
        store.toggle(turnJumpScopeForSession("s1"), "m-1")

        val coldLaunchStore = TurnJumpBookmarkStore(persistence = persistence)
        coldLaunchStore.syncHost(hostA)
        assertEquals(setOf("m-1"), coldLaunchStore.bookmarkedIds(turnJumpScopeForSession("s1")))

        coldLaunchStore.syncHost(hostADowngraded)
        assertEquals(0, coldLaunchStore.totalCount())
        assertTrue(persistence.loadState().orderedEntries.isEmpty())

        coldLaunchStore.toggle(turnJumpScopeForSession("s1"), "m-2")
        coldLaunchStore.syncHost(hostARepaired)
        assertEquals(0, coldLaunchStore.totalCount())

        coldLaunchStore.toggle(turnJumpScopeForSession("s1"), "m-3")
        coldLaunchStore.syncHost(hostB)
        assertEquals(0, coldLaunchStore.totalCount())

        coldLaunchStore.toggle(turnJumpScopeForSession("s1"), "m-4")
        coldLaunchStore.syncHost(null)
        assertEquals(0, coldLaunchStore.totalCount())
        assertFalse(coldLaunchStore.toggle(turnJumpScopeForSession("s1"), "after-disconnect"))

        val legacyPersistence = InMemoryTurnJumpBookmarkPersistence(
            initial = TurnJumpBookmarkState(
                ownerKey = null,
                orderedEntries = listOf("session:legacy" to "m-9"),
            ),
        )
        val afterLegacy = TurnJumpBookmarkStore(persistence = legacyPersistence, initialOwnerKey = hostA)
        assertEquals(0, afterLegacy.totalCount())
        assertTrue(legacyPersistence.loadState().orderedEntries.isEmpty())
    }

    @Test
    fun bookmarkStoreEvictsOldestEntriesByPerScopeAndGlobalCaps() {
        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val persistence = InMemoryTurnJumpBookmarkPersistence()
        val store = TurnJumpBookmarkStore(
            persistence = persistence,
            maxPerScope = 2,
            maxTotalEntries = 3,
            initialOwnerKey = ownerKey,
        )
        val sessionScope = turnJumpScopeForSession("s1")
        val roomScope = turnJumpScopeForRoom("r1")

        store.toggle(sessionScope, "a")
        store.toggle(sessionScope, "b")
        store.toggle(sessionScope, "c")

        assertEquals(setOf("b", "c"), store.bookmarkedIds(sessionScope))
        assertEquals(2, store.scopeCount(sessionScope))

        store.toggle(roomScope, "x")
        store.toggle(roomScope, "y")

        assertEquals(3, store.totalCount())
        assertFalse(store.isBookmarked(sessionScope, "b"))
        assertTrue(store.isBookmarked(sessionScope, "c"))
        assertEquals(setOf("x", "y"), store.bookmarkedIds(roomScope))
    }

    @Test
    fun crossScopeInsertionOrderIsPreservedAcrossRestartForGlobalEviction() {
        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val persistence = InMemoryTurnJumpBookmarkPersistence()
        val sessionScope = turnJumpScopeForSession("s1")
        val roomScope = turnJumpScopeForRoom("r1")
        val botScope = turnJumpScopeForBot("b1")

        val store = TurnJumpBookmarkStore(
            persistence = persistence,
            maxPerScope = 10,
            maxTotalEntries = 3,
            initialOwnerKey = ownerKey,
        )
        store.toggle(sessionScope, "m-1")
        store.toggle(roomScope, "m-2")
        store.toggle(sessionScope, "m-3")

        val encoded = encodeTurnJumpBookmarkState(persistence.loadState())
        val decodedPersistence = InMemoryTurnJumpBookmarkPersistence(decodeTurnJumpBookmarkState(encoded))
        val restarted = TurnJumpBookmarkStore(
            persistence = decodedPersistence,
            maxPerScope = 10,
            maxTotalEntries = 3,
            initialOwnerKey = ownerKey,
        )
        restarted.toggle(botScope, "m-4")

        assertEquals(3, restarted.totalCount())
        assertFalse(restarted.isBookmarked(sessionScope, "m-1"))
        assertTrue(restarted.isBookmarked(roomScope, "m-2"))
        assertTrue(restarted.isBookmarked(sessionScope, "m-3"))
        assertTrue(restarted.isBookmarked(botScope, "m-4"))
    }

    @Test
    fun clearAllRemovesAllScopesAndClearsPersistenceOnAuthLoss() {
        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val persistence = InMemoryTurnJumpBookmarkPersistence()
        val store = TurnJumpBookmarkStore(persistence = persistence, initialOwnerKey = ownerKey)
        store.toggle(turnJumpScopeForSession("s1"), "m-1")
        store.toggle(turnJumpScopeForBot("b1"), "m-2")
        store.toggle(turnJumpScopeForRoom("r1"), "m-3")

        assertEquals(3, store.totalCount())
        store.clearAll()

        assertEquals(0, store.totalCount())
        assertTrue(store.snapshots.value.isEmpty())
        assertTrue(persistence.loadState().orderedEntries.isEmpty())
        assertTrue(store.bookmarkedIds(turnJumpScopeForSession("s1")).isEmpty())
        assertFalse(store.toggle(turnJumpScopeForSession("s1"), "after-clear"))
    }

    @Test
    fun clearAllAndConcurrentTogglesNeverLeaveStalePersistedStateAfterClear() {
        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val events = Collections.synchronizedList(mutableListOf<String>())
        val saveEntered = CountDownLatch(1)
        val allowSaveFinish = CountDownLatch(1)
        val armSavePause = AtomicBoolean(false)
        val clearEntered = CountDownLatch(1)
        val allowClearFinish = CountDownLatch(1)
        val armClearPause = AtomicBoolean(false)
        val delegate = InMemoryTurnJumpBookmarkPersistence()
        val spy = object : TurnJumpBookmarkPersistence {
            override fun loadState(): TurnJumpBookmarkState = delegate.loadState()
            override fun saveState(state: TurnJumpBookmarkState) {
                if (armSavePause.compareAndSet(true, false)) {
                    saveEntered.countDown()
                    allowSaveFinish.await(5, TimeUnit.SECONDS)
                }
                events.add("save:${state.orderedEntries.size}")
                delegate.saveState(state)
            }
            override fun clear() {
                if (armClearPause.compareAndSet(true, false)) {
                    clearEntered.countDown()
                    allowClearFinish.await(5, TimeUnit.SECONDS)
                }
                events.add("clear")
                delegate.clear()
            }
        }
        val pool = Executors.newFixedThreadPool(4)
        try {
            val saveFirstStore = TurnJumpBookmarkStore(persistence = spy, initialOwnerKey = ownerKey)
            val scope = turnJumpScopeForSession("s-race")
            val toggleDone = CountDownLatch(1)
            val clearStarted = CountDownLatch(1)
            val clearDone = CountDownLatch(1)
            armSavePause.set(true)
            pool.execute {
                try {
                    saveFirstStore.toggle(scope, "m-race")
                } finally {
                    toggleDone.countDown()
                }
            }
            assertTrue(saveEntered.await(5, TimeUnit.SECONDS))
            pool.execute {
                clearStarted.countDown()
                try {
                    saveFirstStore.clearAll()
                } finally {
                    clearDone.countDown()
                }
            }
            assertTrue(clearStarted.await(5, TimeUnit.SECONDS))
            assertFalse(clearDone.await(150, TimeUnit.MILLISECONDS))
            allowSaveFinish.countDown()
            assertTrue(toggleDone.await(5, TimeUnit.SECONDS))
            assertTrue(clearDone.await(5, TimeUnit.SECONDS))
            assertEquals(0, saveFirstStore.totalCount())
            assertTrue(saveFirstStore.snapshots.value.isEmpty())
            assertTrue(delegate.loadState().orderedEntries.isEmpty())
            assertEquals("clear", events.last())
            assertFalse(saveFirstStore.toggle(scope, "late-write"))
            assertTrue(delegate.loadState().orderedEntries.isEmpty())

            events.clear()
            val clearFirstStore = TurnJumpBookmarkStore(persistence = spy, initialOwnerKey = ownerKey)
            clearFirstStore.toggle(scope, "m-seed")
            val clearFirstDone = CountDownLatch(1)
            val toggleBlockedStarted = CountDownLatch(1)
            val toggleBlockedDone = CountDownLatch(1)
            val lateToggleResult = AtomicBoolean(true)
            armClearPause.set(true)
            pool.execute {
                try {
                    clearFirstStore.clearAll()
                } finally {
                    clearFirstDone.countDown()
                }
            }
            assertTrue(clearEntered.await(5, TimeUnit.SECONDS))
            pool.execute {
                toggleBlockedStarted.countDown()
                try {
                    lateToggleResult.set(clearFirstStore.toggle(scope, "m-after-clear"))
                } finally {
                    toggleBlockedDone.countDown()
                }
            }
            assertTrue(toggleBlockedStarted.await(5, TimeUnit.SECONDS))
            assertFalse(toggleBlockedDone.await(150, TimeUnit.MILLISECONDS))
            allowClearFinish.countDown()
            assertTrue(clearFirstDone.await(5, TimeUnit.SECONDS))
            assertTrue(toggleBlockedDone.await(5, TimeUnit.SECONDS))
            assertFalse(lateToggleResult.get())
            assertEquals(0, clearFirstStore.totalCount())
            assertTrue(clearFirstStore.snapshots.value.isEmpty())
            assertTrue(delegate.loadState().orderedEntries.isEmpty())
            assertEquals("clear", events.last())
        } finally {
            allowSaveFinish.countDown()
            allowClearFinish.countDown()
            pool.shutdownNow()
        }
    }

    @Test
    fun bookmarkEncodingHandlesSpecialCharactersOverflowAndCorruptInput() {
        val original = mapOf(
            "session:a:b;c" to listOf("id:1;2\nline", "id-2"),
            "room:r|9" to listOf("msg:x"),
        )
        val encoded = encodeTurnJumpBookmarks(original)
        assertEquals(original, decodeTurnJumpBookmarks(encoded))
        assertTrue(decodeTurnJumpBookmarks("corrupt-data").isEmpty())
        assertTrue(decodeTurnJumpBookmarks("").isEmpty())
        assertTrue(decodeTurnJumpBookmarks("1;99:short").isEmpty())
        assertTrue(decodeTurnJumpBookmarks("1;2147483647:abc").isEmpty())

        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost(id = "a|b:c")))
        val state = TurnJumpBookmarkState(
            ownerKey = ownerKey,
            orderedEntries = listOf(
                "session:a:b;c" to "id:1;2",
                "room:r|9" to "msg:x",
                "session:a:b;c" to "id-2",
            ),
        )
        val encodedState = encodeTurnJumpBookmarkState(state)
        assertEquals(state, decodeTurnJumpBookmarkState(encodedState))
        assertTrue(decodeTurnJumpBookmarkState("v2;5:owner1;2147483647:abc1:x").orderedEntries.isEmpty())
        assertNull(decodeTurnJumpBookmarkState(encoded).ownerKey)
        assertTrue(decodeTurnJumpBookmarkState("v2;").orderedEntries.isEmpty())
    }

    @Test
    fun rejectsEmptyIdScopeKeysAndTracksForbiddenAccessStates() {
        assertFalse(isValidTurnJumpScopeKey(""))
        assertFalse(isValidTurnJumpScopeKey("   "))
        assertFalse(isValidTurnJumpScopeKey("session:"))
        assertFalse(isValidTurnJumpScopeKey("session:   "))
        assertFalse(isValidTurnJumpScopeKey("bot:"))
        assertFalse(isValidTurnJumpScopeKey("room:"))
        assertFalse(isValidTurnJumpScopeKey(":abc"))
        assertTrue(isValidTurnJumpScopeKey("session:abc"))

        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val store = TurnJumpBookmarkStore(InMemoryTurnJumpBookmarkPersistence(), initialOwnerKey = ownerKey)
        assertFalse(store.toggle("session:", "m-1"))
        assertFalse(store.toggle("bot:", "m-1"))
        assertFalse(store.toggle("room:   ", "m-1"))
        assertEquals(0, store.totalCount())

        assertTrue(isForbiddenScopeCode("forbidden"))
        assertTrue(isForbiddenScopeCode("mobile_scope_denied"))
        assertTrue(isForbiddenScopeCode("project_forbidden"))
        assertFalse(isForbiddenScopeCode("session_not_found"))

        val roomForbidden = RoomThreadReducer.loadFailed(
            state = RoomThreadUiState(roomId = "room-1"),
            message = "권한 없음",
            roomId = "room-1",
            isAccessForbidden = true,
        )
        assertTrue(roomForbidden.isAccessForbidden)
        val roomStillForbidden = RoomThreadReducer.loadFailed(
            state = roomForbidden,
            message = "네트워크 오류",
            roomId = "room-1",
            isConnectionLost = true,
            isAccessForbidden = false,
        )
        assertTrue(roomStillForbidden.isAccessForbidden)
        val roomSwitched = RoomThreadReducer.switchRoom(roomStillForbidden, "room-2")
        assertFalse(roomSwitched.isAccessForbidden)

        val botForbidden = BotLiveReducer.reduce(
            BotLiveUiState(),
            BotLiveUiIntent.HistoryFailed(message = "권한 없음", isForbidden = true),
        ).state
        assertTrue(botForbidden.isHistoryForbidden)
        val botStillForbiddenOnLoading = BotLiveReducer.reduce(botForbidden, BotLiveUiIntent.HistoryLoading).state
        assertTrue(botStillForbiddenOnLoading.isHistoryForbidden)
        val botStillForbiddenOnGenericFailure = BotLiveReducer.reduce(
            botStillForbiddenOnLoading,
            BotLiveUiIntent.HistoryFailed(message = "일시 오류", isForbidden = false),
        ).state
        assertTrue(botStillForbiddenOnGenericFailure.isHistoryForbidden)
        val botClearedOnSuccess = BotLiveReducer.reduce(
            botStillForbiddenOnGenericFailure,
            BotLiveUiIntent.HistoryLoaded(
                conversationId = null,
                messages = emptyList(),
                replaceConversation = true,
            ),
        ).state
        assertFalse(botClearedOnSuccess.isHistoryForbidden)
    }

    @Test
    fun botTurnJumpClearScopeGuardRejectsStaleForbiddenStateDuringBotSwitch() {
        assertFalse(
            shouldClearBotTurnJumpScope(
                botId = "bot-b",
                liveBotId = "bot-a",
                isHistoryForbidden = true,
                scopeKey = turnJumpScopeForBot("bot-b"),
            ),
        )
        assertFalse(
            shouldClearBotTurnJumpScope(
                botId = null,
                liveBotId = "bot-a",
                isHistoryForbidden = true,
                scopeKey = turnJumpScopeForBot("bot-a"),
            ),
        )
        assertFalse(
            shouldClearBotTurnJumpScope(
                botId = "bot-b",
                liveBotId = "bot-b",
                isHistoryForbidden = false,
                scopeKey = turnJumpScopeForBot("bot-b"),
            ),
        )
        assertFalse(
            shouldClearBotTurnJumpScope(
                botId = "bot-b",
                liveBotId = "bot-b",
                isHistoryForbidden = true,
                scopeKey = turnJumpScopeForBot(""),
            ),
        )
        assertTrue(
            shouldClearBotTurnJumpScope(
                botId = "bot-b",
                liveBotId = "bot-b",
                isHistoryForbidden = true,
                scopeKey = turnJumpScopeForBot("bot-b"),
            ),
        )
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun roomThreadViewModelPreservesForbiddenAcrossConcurrentAndGenericFailures() {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) {
                val room = RoomSummary(
                    roomId = "room-403",
                    name = "보안 방",
                    mode = "coordinator",
                    memberCount = 2,
                    turnSeq = 1,
                    maxHops = 4,
                    chainStatus = "idle",
                    state = "IDLE",
                )
                var roomFetch: () -> Result<RoomSummary> = { Result.failure(IOException("timeout")) }
                var pageFetch: () -> Result<RoomMessagesPage> = {
                    Result.failure(AccessForbiddenException(403, "forbidden"))
                }
                val repo = object : TestRoomRepository {
                    override suspend fun listRooms(): Result<List<RoomSummary>> = Result.success(listOf(room))
                    override suspend fun getRoom(roomId: String): Result<RoomSummary> = roomFetch()
                    override suspend fun listRoomMessagesPage(
                        roomId: String,
                        beforeSeq: String?,
                        limit: Int,
                    ): Result<RoomMessagesPage> = pageFetch()
                    override suspend fun createRoom(
                        name: String,
                        botIds: List<String>,
                        mode: String,
                        maxHops: Int?,
                        coordinatorBotId: String?,
                        starterPrompt: String?,
                    ): Result<RoomSummary> = Result.success(room)
                    override suspend fun updateRoom(
                        roomId: String,
                        name: String?,
                        botIds: List<String>?,
                        mode: String?,
                        maxHops: Int?,
                        coordinatorBotId: String?,
                        turnSeq: Int,
                    ): Result<RoomSummary> = Result.success(room)
                    override suspend fun submit(
                        context: RoomDeliveryContext,
                        submission: RoomSubmission,
                    ): Result<RoomSendResult> = error("Unexpected submit")
                    override suspend fun stopRoom(roomId: String, reason: String?): Result<RoomSummary> =
                        Result.success(room)
                    override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
                }

                val vm = RoomThreadViewModel(repo)
                vm.openRoom(room.roomId)
                runCurrent()
                assertTrue(vm.state.value.isAccessForbidden)
                assertFalse(vm.state.value.isConnectionLost)

                roomFetch = { Result.failure(IOException("offline")) }
                pageFetch = { Result.failure(IOException("offline")) }
                vm.refresh()
                runCurrent()
                assertTrue(vm.state.value.isAccessForbidden)

                roomFetch = { Result.success(room) }
                pageFetch = { Result.failure(IOException("transient")) }
                vm.refresh()
                runCurrent()
                assertTrue(vm.state.value.isAccessForbidden)

                roomFetch = { Result.success(room) }
                pageFetch = {
                    Result.success(
                        RoomMessagesPage(
                            roomId = room.roomId,
                            messages = emptyList(),
                            hasMore = false,
                            nextBeforeSeq = null,
                        ),
                    )
                }
                vm.refresh()
                runCurrent()
                assertFalse(vm.state.value.isAccessForbidden)

                roomFetch = { Result.failure(AccessForbiddenException(403, "forbidden")) }
                pageFetch = { Result.failure(IOException("transient")) }
                vm.refresh()
                runCurrent()
                assertTrue(vm.state.value.isAccessForbidden)
                assertFalse(vm.state.value.isConnectionLost)
            }
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun filterBookmarkedSteppingAndPrevNextClampingWorkCorrectly() {
        val items = listOf(
            TurnJumpRailItem(id = "t0", turnIndex = 0, preview = "p0", speakerLabel = "나", isBookmarked = false),
            TurnJumpRailItem(id = "t1", turnIndex = 1, preview = "p1", speakerLabel = "봇", isBookmarked = true),
            TurnJumpRailItem(id = "t2", turnIndex = 2, preview = "p2", speakerLabel = "나", isBookmarked = false),
            TurnJumpRailItem(id = "t3", turnIndex = 3, preview = "p3", speakerLabel = "봇", isBookmarked = true),
            TurnJumpRailItem(id = "t4", turnIndex = 4, preview = "p4", speakerLabel = "나", isBookmarked = false),
        )

        assertEquals(0, clampTurnStepIndex(0, -1, 5))
        assertEquals(4, clampTurnStepIndex(4, 1, 5))
        assertEquals(2, clampTurnStepIndex(1, 1, 5))
        assertNull(clampTurnStepIndex(0, 1, 0))

        assertEquals(listOf("t1", "t3"), filterTurnJumpItems(items, bookmarkedOnly = true).map { it.id })
        assertEquals(5, filterTurnJumpItems(items, bookmarkedOnly = false).size)

        assertNull(resolveNextTurnJumpTarget(items, "t0", delta = -1, bookmarkedOnly = true))
        assertEquals("t1", resolveNextTurnJumpTarget(items, "t0", delta = 1, bookmarkedOnly = true)?.id)
        assertNull(resolveNextTurnJumpTarget(items, "t1", delta = -1, bookmarkedOnly = true))
        assertEquals("t1", resolveNextTurnJumpTarget(items, "t2", delta = -1, bookmarkedOnly = true)?.id)
        assertEquals("t3", resolveNextTurnJumpTarget(items, "t2", delta = 1, bookmarkedOnly = true)?.id)
        assertNull(resolveNextTurnJumpTarget(items, "t3", delta = 1, bookmarkedOnly = true))
        assertEquals("t3", resolveNextTurnJumpTarget(items, "t4", delta = -1, bookmarkedOnly = true)?.id)
        assertNull(resolveNextTurnJumpTarget(items, "t4", delta = 1, bookmarkedOnly = true))
        assertEquals("t0", resolveNextTurnJumpTarget(items, "t0", delta = -1, bookmarkedOnly = false)?.id)
        assertEquals("t4", resolveNextTurnJumpTarget(items, "t4", delta = 1, bookmarkedOnly = false)?.id)

        val unstarred = items.map { it.copy(isBookmarked = false) }
        assertNull(resolveNextTurnJumpTarget(unstarred, "t0", delta = 1, bookmarkedOnly = true))
    }

    @Test
    fun sampleRailTicksPreservesEndpointsAndHighlightsBookmarks() {
        val items = (0 until 40).map { idx ->
            TurnJumpRailItem(
                id = "t-$idx",
                turnIndex = idx,
                preview = "turn $idx",
                speakerLabel = if (idx % 2 == 0) "나" else "봇",
                isBookmarked = idx == 15,
                hasError = idx == 27,
            )
        }
        val ticks = sampleRailTickItems(items, maxTicks = 10)
        assertEquals(10, ticks.size)
        assertEquals("t-0", ticks.first().id)
        assertEquals("t-39", ticks.last().id)
        assertTrue(ticks.any { it.id == "t-15" })
        assertTrue(ticks.any { it.id == "t-27" })
    }

    @Test
    fun railStaysHiddenOnPhoneWhilePreservingBookmarksAcrossSwitchAndAuthLoss() {
        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val store = TurnJumpBookmarkStore(InMemoryTurnJumpBookmarkPersistence(), initialOwnerKey = ownerKey)
        val sessionScope = turnJumpScopeForSession("sess-a")
        store.toggle(sessionScope, "m-2")
        val twoTurns = listOf(
            TurnJumpRailItem(id = "m-1", turnIndex = 0, preview = "첫 질문", speakerLabel = "나"),
            TurnJumpRailItem(id = "m-2", turnIndex = 1, preview = "첫 답변", speakerLabel = "봇"),
        )
        var items by mutableStateOf(twoTurns.take(1))
        var conversationKey by mutableStateOf("sess-a")
        var authExpired by mutableStateOf(false)
        var scopeRevoked by mutableStateOf(false)
        var darkTheme by mutableStateOf(false)

        compose.setContent {
            CompositionLocalProvider(LocalTurnJumpBookmarkStore provides store) {
                AgentFlowTheme(darkTheme = darkTheme) {
                    val listState = rememberLazyListState()
                    Box(modifier = Modifier.fillMaxSize()) {
                        LazyColumn(state = listState) {
                            items(items, key = { it.id }) { item ->
                                Text(item.preview)
                            }
                        }
                        NaraTurnJumpRail(
                            items = items,
                            listState = listState,
                            scopeKey = turnJumpScopeForSession(conversationKey),
                            conversationKey = conversationKey,
                            authExpired = authExpired,
                            scopeRevoked = scopeRevoked,
                        )
                    }
                }
            }
        }

        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-panel").fetchSemanticsNodes().size)

        compose.runOnIdle { items = twoTurns }
        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-panel").fetchSemanticsNodes().size)
        assertTrue(store.isBookmarked(sessionScope, "m-2"))

        compose.runOnIdle {
            conversationKey = "sess-b"
            darkTheme = true
        }
        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-panel").fetchSemanticsNodes().size)
        assertTrue(store.isBookmarked(sessionScope, "m-2"))

        compose.runOnIdle { scopeRevoked = true }
        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)

        compose.runOnIdle {
            scopeRevoked = false
            authExpired = true
        }
        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w844dp-h390dp-xhdpi")
    fun railStaysHiddenOnPhoneLandscapeWhilePreservingBookmarks() {
        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val store = TurnJumpBookmarkStore(InMemoryTurnJumpBookmarkPersistence(), initialOwnerKey = ownerKey)
        val roomScope = turnJumpScopeForRoom("room-landscape")
        store.toggle(roomScope, "m-2")
        val turns = listOf(
            TurnJumpRailItem(id = "m-1", turnIndex = 0, preview = "가로 질문", speakerLabel = "나"),
            TurnJumpRailItem(id = "m-2", turnIndex = 1, preview = "가로 답변", speakerLabel = "봇"),
            TurnJumpRailItem(id = "m-3", turnIndex = 2, preview = "후속 질문", speakerLabel = "나"),
        )

        compose.setContent {
            CompositionLocalProvider(LocalTurnJumpBookmarkStore provides store) {
                AgentFlowTheme(darkTheme = false) {
                    val listState = rememberLazyListState()
                    Box(modifier = Modifier.fillMaxSize()) {
                        LazyColumn(state = listState) {
                            items(turns, key = { it.id }) { item ->
                                Text(item.preview)
                            }
                        }
                        NaraTurnJumpRail(
                            items = turns,
                            listState = listState,
                            scopeKey = roomScope,
                            conversationKey = "room-landscape",
                        )
                    }
                }
            }
        }

        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-panel").fetchSemanticsNodes().size)
        assertTrue(store.isBookmarked(roomScope, "m-2"))
    }

    @Test
    @Config(sdk = [34], qualifiers = "w960dp-h720dp-xhdpi")
    fun railStaysHiddenOnAndroidTabletWhilePreservingBookmarks() {
        val ownerKey = requireNotNull(turnJumpHostOwnerKey(testHost()))
        val store = TurnJumpBookmarkStore(InMemoryTurnJumpBookmarkPersistence(), initialOwnerKey = ownerKey)
        val roomScope = turnJumpScopeForRoom("room-tablet")
        store.toggle(roomScope, "m-2")
        val turns = listOf(
            TurnJumpRailItem(id = "m-1", turnIndex = 0, preview = "아키텍처 점검", speakerLabel = "나"),
            TurnJumpRailItem(id = "m-2", turnIndex = 1, preview = "리스크 2건 발견", speakerLabel = "봇", hasError = true),
            TurnJumpRailItem(id = "m-3", turnIndex = 2, preview = "패치 완료", speakerLabel = "봇"),
        )

        compose.setContent {
            CompositionLocalProvider(LocalTurnJumpBookmarkStore provides store) {
                AgentFlowTheme(darkTheme = true) {
                    val listState = rememberLazyListState()
                    Box(modifier = Modifier.fillMaxSize()) {
                        LazyColumn(state = listState) {
                            items(turns, key = { it.id }) { item ->
                                Text(item.preview)
                            }
                        }
                        NaraTurnJumpRail(
                            items = turns,
                            listState = listState,
                            scopeKey = roomScope,
                            conversationKey = "room-tablet",
                        )
                    }
                }
            }
        }

        compose.waitForIdle()
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-rail").fetchSemanticsNodes().size)
        assertEquals(0, compose.onAllNodesWithTag("nara-turn-jump-panel").fetchSemanticsNodes().size)
        assertTrue(store.isBookmarked(roomScope, "m-2"))
    }
}
