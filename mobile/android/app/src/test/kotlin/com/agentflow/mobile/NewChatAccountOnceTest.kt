package com.agentflow.mobile

import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HomeProjectRequestInput
import com.agentflow.mobile.core.model.HomeProjectRequestResult
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderFailoverPolicyData
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HomeInstructionReceipt
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.domain.repository.NewChatAccount
import com.agentflow.mobile.notification.OngoingStatusNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.viewmodel.BriefingViewModel
import com.agentflow.mobile.viewmodel.SettingsViewModel
import com.agentflow.mobile.viewmodel.newChatStartLabel
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NewChatAccountOnceTest {
    private val first = account("acc-1", "하나", 0)
    private val second = account("acc-2", "둘", 1)
    private val projects = listOf(
        RegisteredProject("claude-project", "Alpha", defaultProvider = "claude"),
        RegisteredProject("server-default", "Beta"),
        RegisteredProject("local", "Gamma", defaultProvider = "brand-new-local"),
    )
    private val accountRepository = object : AccountFailoverRepository {
        override suspend fun load() = Result.success(
            AccountFailoverSnapshot(accounts = persistentListOf(first, second), allowConversationAccountSwitch = true),
        )

        override suspend fun patchPolicy(
            provider: ProviderId,
            autoSwitchOnLimit: Boolean?,
            backupAccountIds: List<String>?,
        ): Result<ImmutableMap<ProviderId, ProviderFailoverPolicyData>> = error("Unexpected patch")
    }
    private val realtime = object : DeskRealtimeRepository {
        override fun observeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
    }

    private class Chats : TestQuickInstructionRepository {
        var answer = CompletableDeferred<Boolean>()
        val opened = mutableListOf<String?>()
        val requested = mutableListOf<String?>()

        override suspend fun resolveSession(): Result<ProjectSessionSummary> =
            Result.success(ProjectSessionSummary("home", "", "전체", "idle"))

        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> =
            Result.success(ProjectSessionDetail(ProjectSessionSummary(sessionId, "", "전체", "idle")))

        override suspend fun send(sessionId: String?, text: String, selection: ChatModelOption?): Result<HomeInstructionReceipt> =
            error("Unexpected send")

        override suspend fun startProjectChat(
            projectId: String,
            text: String,
            attachments: List<ChatAttachmentDraft>,
            account: NewChatAccount?,
            onCreated: () -> Unit,
        ): Result<String> {
            opened += account?.accountId
            if (!answer.await()) return Result.failure(IllegalStateException("서버가 받지 않았어요"))
            onCreated()
            return Result.success("pm-$projectId")
        }

        override suspend fun sendHomeProjectRequest(input: HomeProjectRequestInput): Result<HomeProjectRequestResult> {
            requested += input.targetProjectId
            return Result.success(HomeProjectRequestResult.Delivered("b", "h", input.targetProjectId.orEmpty(), "pm-old"))
        }
    }

    private fun account(id: String, label: String, priority: Int) = ProviderAccountItem(
        id = id,
        provider = ProviderId("claude"),
        label = label,
        authMode = "subscription_cli",
        enabled = true,
        priority = priority,
        verificationState = "verified",
    )

    private inner class Phone(private val scope: TestScope) {
        val chats = Chats()
        val settings = SettingsViewModel(
            DevicePrefs(RuntimeEnvironment.getApplication()),
            InMemoryHostRepository(emptyList()),
            OngoingStatusNotifier(RuntimeEnvironment.getApplication()),
            accountRepository,
            realtime,
        )
        val briefing = BriefingViewModel(chats)

        val picked get() = settings.accountFailover.value.selectedNewChatAccounts[ProviderId("claude")]

        fun send(projectId: String) {
            briefing.selectProjectTarget(projectId)
            briefing.edit("해 줘")
            briefing.send(null, projects, settings.accountFailover.value.selectedNewChatAccounts, settings.holdNewChatAccounts())
            scope.runCurrent()
        }

        fun answer(created: Boolean) {
            chats.answer.complete(created)
            scope.runCurrent()
            chats.answer = CompletableDeferred()
        }
    }

    private fun phone(block: Phone.() -> Unit) = runTest {
        Dispatchers.setMain(StandardTestDispatcher(testScheduler))
        try {
            val phone = Phone(this)
            phone.settings.loadAccountFailover()
            runCurrent()
            phone.block()
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun aPickedAccountIsUsedOnceAndTheNextConversationFollowsTheServerDefault() = phone {
        settings.selectConversationAccount(first)
        send("claude-project")
        assertEquals("acc-1", picked)
        answer(created = true)
        assertNull(picked)
        send("server-default")
        assertEquals(listOf<String?>("acc-1"), chats.opened)
        assertEquals(listOf<String?>("server-default"), chats.requested)
    }

    @Test
    fun aFailedStartKeepsThePickedAccountForTheNextTry() = phone {
        settings.selectConversationAccount(first)
        send("claude-project")
        answer(created = false)
        assertEquals("acc-1", picked)
        send("claude-project")
        answer(created = true)
        assertEquals(listOf<String?>("acc-1", "acc-1"), chats.opened)
        assertNull(picked)
    }

    @Test
    fun aLateAnswerDoesNotClearAnAccountPickedWhileWaiting() = phone {
        settings.selectConversationAccount(first)
        send("claude-project")
        settings.selectConversationAccount(second)
        answer(created = true)
        assertEquals("acc-2", picked)
        send("claude-project")
        settings.selectConversationAccount(second)
        answer(created = true)
        assertEquals("acc-2", picked)
        assertEquals(listOf<String?>("acc-1", "acc-2"), chats.opened)
    }

    @Test
    fun anAnswerThatArrivesAfterTheComputerChangedOpensNothing() = phone {
        send("claude-project")
        briefing.resetConnection()
        answer(created = true)
        assertEquals(HomeProjectRequestUiState.Idle, briefing.state.value.projectRequestState)
        assertNull(briefing.state.value.sessionId)
    }

    @Test
    fun theNewConversationNamesTheAiAndTheAccountItWillStartWith() = phone {
        val slices = settings.accountFailover.value.slices
        val picks = mapOf(ProviderId("claude") to "acc-1")
        assertEquals("시작 AI: Claude · 하나", newChatStartLabel(testProviders, projects[0], picks, slices))
        assertEquals("시작 AI: Claude · 고른 계정", newChatStartLabel(testProviders, projects[0], picks, emptyList()))
        assertEquals("시작 AI: Claude · 기본 계정", newChatStartLabel(testProviders, projects[0], emptyMap(), slices))
        assertEquals("시작 AI: Claude · 하나", newChatStartLabel(testProviders, projects[1], picks, slices))
        assertEquals("시작 AI: 컴퓨터에 정한 기본 AI", newChatStartLabel(testProviders, projects[1], emptyMap(), slices))
        assertEquals("시작 AI: brand-new-local · 기본 계정", newChatStartLabel(testProviders, projects[2], picks, slices))
        val opened = projects[0].copy(sessions = persistentListOf(ProjectSessionSummary("pm", "claude-project", "PM", "idle", role = "pm")))
        assertNull(newChatStartLabel(testProviders, opened, picks, slices))
    }
}
