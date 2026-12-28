package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.navigation3.runtime.NavKey
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ShellAction
import com.agentflow.mobile.navigation.dispatchShell
import com.agentflow.mobile.ui.FollowNewSession
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FollowNewSessionNavigationTest {
    @get:Rule
    val compose = createComposeRule()

    private var state by mutableStateOf(ProjectSessionUiState(sessionId = "s1", projectName = "책방"))
    private var moved = 0

    private fun show(vararg stack: NavKey) = mutableStateListOf(*stack).also { backStack ->
        compose.setContent { FollowNewSession(state, "s1", backStack) { moved++ } }
    }

    @Test
    fun theNewConversationOpensOnTopSoBackReturnsToTheOldOne() {
        val old = AppDestination.ProjectSession("s1", "책방")
        val stack = show(AppDestination.Home, old)
        compose.runOnIdle { state = state.copy(followSessionId = "s2") }
        compose.waitForIdle()
        assertEquals(listOf(AppDestination.Home, old, AppDestination.ProjectSession("s2", "책방")), stack.toList())
        assertEquals(1, moved)
        compose.runOnIdle { stack.dispatchShell(ShellAction.Back) }
        assertEquals(listOf(AppDestination.Home, old), stack.toList())
        compose.runOnIdle { state = ProjectSessionUiState(sessionId = "s1", projectName = "책방") }
        compose.waitForIdle()
        assertEquals(old, stack.last())
        assertEquals(1, moved)
    }

    @Test
    fun aScreenOpenedOnTopIsLeftAlone() {
        val stack = show(AppDestination.Home, AppDestination.ProjectSession("s1", "책방"), AppDestination.Search())
        compose.runOnIdle { state = state.copy(followSessionId = "s2") }
        compose.waitForIdle()
        assertEquals(AppDestination.Search(), stack.last())
        assertEquals(0, moved)
    }

    @Test
    fun nothingMovesWithoutANewConversation() {
        val stack = show(AppDestination.Home, AppDestination.ProjectSession("s1", "책방"))
        compose.waitForIdle()
        assertEquals(AppDestination.ProjectSession("s1", "책방"), stack.last())
        assertEquals(0, moved)
    }
}
