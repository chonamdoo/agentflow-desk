package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StarterIssueItem
import com.agentflow.mobile.core.model.StarterIssueReasonKind
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.MobileSettingsDto
import com.agentflow.mobile.core.network.dto.ProviderAccountDetailDto
import com.agentflow.mobile.core.network.dto.ProviderAccountEnvelopeDto
import com.agentflow.mobile.core.network.dto.ProviderAccountStatusDto
import com.agentflow.mobile.core.network.dto.ProviderAccountsResponseDto
import com.agentflow.mobile.core.network.dto.RateLimitWindowDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class AccountFailoverRepositoryImplTest {

    private fun host(id: String, pairedAt: Long = 1000L) = HostProfile(
        id = id,
        displayName = "Studio Mac",
        baseUrl = "https://host-$id.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        scope = "mobile:standard",
        isActive = true,
        pairedAtEpochMs = pairedAt,
    )

    @Test
    fun loadParsesAliasesVerificationAndMobileSwitchFlagWhileBlockingAutoSwitchPatch() = runTest {
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = host("h1")

        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(
                    SnapshotResponseDto(
                        settings = DeskSettingsDto(
                            mobile = MobileSettingsDto(allowConversationAccountSwitch = true),
                        ),
                        providers = testProviderDescriptors,
                    ),
                )

            override suspend fun getProviderAccounts(): Response<ProviderAccountsResponseDto> =
                Response.success(
                    ProviderAccountsResponseDto(
                        accounts = listOf(
                            ProviderAccountEnvelopeDto(
                                id = "cx1",
                                account = ProviderAccountDetailDto(
                                    id = "cx1",
                                    providerKind = "codex",
                                    label = "계정 1",
                                    authMode = "subscription_cli",
                                    enabled = true,
                                    priority = 0,
                                    defaultDisplayNumber = 1,
                                ),
                                status = ProviderAccountStatusDto(
                                    accountId = "cx1",
                                    authState = "ready",
                                    verificationState = "verified",
                                    isolationStatus = "isolated_verified",
                                    lastCheckedAt = "2026-12-20T05:00:00Z",
                                ),
                            ),
                            ProviderAccountEnvelopeDto(
                                id = "cx2",
                                account = ProviderAccountDetailDto(
                                    id = "cx2",
                                    providerKind = "codex",
                                    label = "계정 2",
                                    authMode = "subscription_cli",
                                    enabled = true,
                                    priority = 1,
                                    defaultDisplayNumber = 2,
                                    displayAlias = "노을",
                                ),
                                status = ProviderAccountStatusDto(
                                    accountId = "cx2",
                                    authState = "needs_login",
                                    verificationState = "needs_login",
                                    failureClass = "cli_auth_expired",
                                ),
                            ),
                        ),
                    ),
                )

            override suspend fun getUsageLimits(binding: HostBinding?): Response<RateLimitsDto> =
                Response.success(
                    RateLimitsDto(
                        windows = listOf(
                            RateLimitWindowDto(provider = "codex", accountId = "cx1", windowId = "5h", status = "ok", usedPercent = 28.0),
                        ),
                    ),
                )
        }

        val repo = AccountFailoverRepositoryImpl(hostRepo, api)
        val snapshot = repo.load().getOrThrow()
        assertTrue(snapshot.allowConversationAccountSwitch)
        assertEquals(2, snapshot.accounts.size)
        assertEquals("계정 1", snapshot.accounts[0].displayLabel)
        assertEquals(72, snapshot.accounts[0].remainingPercent)
        assertEquals("노을", snapshot.accounts[1].displayLabel)
        assertEquals("cli_auth_expired", snapshot.accounts[1].failureClass)

        val patchResult = repo.patchPolicy(ProviderId("codex"), true, listOf("cx2"))
        assertTrue(patchResult.isFailure)
    }

    @Test
    fun stale401FromPreviousHostDoesNotTriggerUnauthorizedOnCurrentHost() = runTest {
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = host("host-A", 1000L)

        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                hostRepo.activeProfile.value = host("host-B", 2000L)
                return Response.error(
                    401,
                    """{"error":{"code":"unauthorized"}}""".toResponseBody("application/json".toMediaType()),
                )
            }
        }

        val repo = AccountFailoverRepositoryImpl(hostRepo, api)
        val result = repo.load()
        assertTrue(result.isFailure)
        assertFalse(result.exceptionOrNull() is UnauthorizedSessionException)
        assertTrue(result.exceptionOrNull() is CancellationException)
    }

    @Test
    fun newSessionBodyIncludesSelectedAccountIdAndProviderForMobileNewChat() {
        val project = RegisteredProject(
            projectId = "proj-1",
            name = "Demo",
            path = "/tmp/demo",
            defaultProvider = "codex",
        )
        val body = newSessionBody(
            WorkspaceEdit.Start(
                project = project,
                title = "계정 2 새 대화",
                provider = "codex",
                accountId = "cx2",
            ),
        )
        assertEquals("proj-1", body["projectId"]?.jsonPrimitive?.content)
        assertEquals("codex", body["provider"]?.jsonPrimitive?.content)
        assertEquals("cx2", body["accountId"]?.jsonPrimitive?.content)
    }

    @Test
    fun newSessionBodyIncludesIssueAndWorkKeyWhenStarterIssueSelected() {
        val project = RegisteredProject(
            projectId = "proj-1",
            name = "Demo",
            path = "/tmp/demo",
            defaultProvider = "custom-cli-x",
        )
        val issue = StarterIssueItem(
            repo = "org/repo",
            number = 42L,
            title = "Fix\nbug",
            state = "open",
            reasonKind = StarterIssueReasonKind.LINKED_OPEN,
            lastActivityAt = "2026-12-01T00:00:00Z",
        )
        val linked = newSessionBody(
            WorkspaceEdit.Start(
                project = project,
                title = "이슈 대화",
                issue = issue,
            ),
        )
        assertEquals("custom-cli-x", linked["provider"]?.jsonPrimitive?.content)
        assertEquals("issue:org/repo#42", linked["workKey"]?.jsonPrimitive?.content)
        val issueObj = linked["issue"]?.jsonObject
        assertEquals("org/repo", issueObj?.get("repo")?.jsonPrimitive?.content)
        assertEquals(42, issueObj?.get("number")?.jsonPrimitive?.int)
        assertEquals("Fix bug", issueObj?.get("title")?.jsonPrimitive?.content)
        assertEquals("open", issueObj?.get("state")?.jsonPrimitive?.content)

        val invalid = newSessionBody(
            WorkspaceEdit.Start(
                project = project,
                title = "잘못된 이슈",
                issue = issue.copy(number = 0L),
            ),
        )
        assertFalse(invalid.containsKey("issue"))
        assertFalse(invalid.containsKey("workKey"))
    }
}
