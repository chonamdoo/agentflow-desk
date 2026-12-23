package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotPageBlock
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.viewmodel.BotParityViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class OpenBotPageWatchTest {
    private val dispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun TestScope.opened(desk: BotPageDesk): BotParityViewModel {
        val vm = BotParityViewModel(desk, desk)
        vm.bind(botPageHost, "b1")
        advanceUntilIdle()
        vm.openPageBundle("p1")
        advanceUntilIdle()
        assertNotNull(vm.state.value.selectedPageBundle)
        return vm
    }

    private fun BotParityViewModel.shownBody() =
        (state.value.selectedPageBundle?.blocks?.single() as? BotPageBlock.Text)?.text

    @Test
    fun aPageRevokedElsewhereLeavesTheScreenWithTheReason() = runTest(dispatcher) {
        val desk = BotPageDesk()
        val vm = opened(desk)
        desk.revoke()
        desk.changed()
        advanceUntilIdle()
        assertNull(vm.state.value.selectedPageBundle)
        assertEquals("철회된 자료라 화면에서 지웠습니다.", vm.state.value.pagesError)
        assertEquals(true, vm.state.value.pages.single().isRevoked)
        assertEquals(0, desk.events.subscriptionCount.value)
    }

    @Test
    fun anUpdateShowsTheNewTextAndAnotherPagesEventChangesNothing() = runTest(dispatcher) {
        val desk = BotPageDesk()
        val vm = opened(desk)
        desk.body = "새 본문"
        desk.changed(pageId = "other")
        desk.changed(botId = "other")
        advanceUntilIdle()
        assertEquals("처음 본문", vm.shownBody())
        desk.changed()
        advanceUntilIdle()
        assertEquals("새 본문", vm.shownBody())
        vm.closePageBundle()
        advanceUntilIdle()
        assertEquals(0, desk.events.subscriptionCount.value)
    }

    @Test
    fun reconnectingChecksAgain() = runTest(dispatcher) {
        val desk = BotPageDesk()
        val vm = opened(desk)
        desk.revoke()
        desk.events.tryEmit(DeskRealtimeEvent.Reconnected("ws_reconnected", 1L))
        advanceUntilIdle()
        assertNull(vm.state.value.selectedPageBundle)
    }

    @Test
    fun aCheckThatCannotReachTheServerKeepsThePage() = runTest(dispatcher) {
        val desk = BotPageDesk()
        val vm = opened(desk)
        desk.refusal = ParityFailureException("offline", "끊김")
        vm.recheckOpenPage()
        advanceUntilIdle()
        assertEquals("처음 본문", vm.shownBody())
        vm.closePageBundle()
        advanceUntilIdle()
    }

    @Test
    fun runningOutOfTimeClosesOnlyThatPage() = runTest(dispatcher) {
        val desk = BotPageDesk()
        val vm = opened(desk)
        vm.expireOpenPage("other")
        assertNotNull(vm.state.value.selectedPageBundle)
        vm.expireOpenPage("p1")
        advanceUntilIdle()
        assertNull(vm.state.value.selectedPageBundle)
        assertEquals("만료된 자료라 화면에서 지웠습니다.", vm.state.value.pagesError)
    }
}
