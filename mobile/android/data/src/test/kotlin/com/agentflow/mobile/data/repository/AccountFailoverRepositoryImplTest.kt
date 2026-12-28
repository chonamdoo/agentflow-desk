package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.OwnerRotationEdit
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StarterIssueItem
import com.agentflow.mobile.core.model.StarterIssueReasonKind
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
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
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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
    fun loadParsesAliasesVerificationAndMobileSwitchFlag() = runTest {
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
    }

    @Test
    fun stale401FromPreviousHostRethrowsCancellationInsteadOfReturningFailure() = runTest {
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
        val thrown = runCatching { repo.load() }.exceptionOrNull()
        assertTrue(thrown is CancellationException)
        assertFalse(thrown is UnauthorizedSessionException)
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
        assertNull(body["serviceTier"])

        val fastBody = newSessionBody(
            WorkspaceEdit.Start(
                project = project,
                title = "빠름 새 대화",
                provider = "codex",
                serviceTier = "FAST",
            ),
        )
        assertEquals("fast", fastBody["serviceTier"]?.jsonPrimitive?.content)
        assertEquals("fast", sessionServiceTierBody("fast")["serviceTier"]?.jsonPrimitive?.content)
        assertTrue(sessionServiceTierBody("standard")["serviceTier"] is kotlinx.serialization.json.JsonNull)

        val selectionFast = com.agentflow.mobile.core.model.ChatModelOption(
            accountId = "cx2",
            provider = "codex",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(com.agentflow.mobile.core.model.ModelServiceTier("fast", "Fast")),
        ).withServiceTier("fast").toSelectionDto()
        assertEquals("fast", selectionFast.serviceTier?.jsonPrimitive?.content)
        val selectionStandard = com.agentflow.mobile.core.model.ChatModelOption(
            accountId = "cx2",
            provider = "codex",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(com.agentflow.mobile.core.model.ModelServiceTier("fast", "Fast")),
        ).withServiceTier(null).toSelectionDto()
        assertTrue(selectionStandard.serviceTier is kotlinx.serialization.json.JsonNull)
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

    private val json = NetworkModule.provideJson()

    private fun settings(accountFailover: String): DeskSettingsDto =
        json.decodeFromString(DeskSettingsDto.serializer(), """{"providers":{"accountFailover":$accountFailover}}""")

    @Test
    fun rotationPolicyDecodesAnyProviderFailsClosedAndNeverPromotesTheLegacySwitch() = runTest {
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = host("h1")
        val api = object : StubApiService() {
            override suspend fun getSnapshot() = Response.success(
                SnapshotResponseDto(
                    settings = settings(
                        """
                        {
                          "claude": {"autoSwitchOnLimit": true, "backupAccountIds": ["c2"]},
                          "codex": {"ownerAutoRotate": "true", "proactiveSwitchRemainingPct": 51},
                          "agy": {"ownerAutoRotate": true, "proactiveSwitchRemainingPct": "15"},
                          "fourth-cli": {"ownerAutoRotate": true, "proactiveSwitchRemainingPct": 50, "backupAccountIds": [" f2 ", ""]}
                        }
                        """,
                    ),
                    providers = testProviderDescriptors,
                ),
            )

            override suspend fun getProviderAccounts() = Response.success(
                json.decodeFromString(
                    ProviderAccountsResponseDto.serializer(),
                    """
                    {
                      "accounts": [{"id":"f1","account":{"id":"f1","providerKind":"fourth-cli"},"status":{"failureClass":"billing_inactive"}}],
                      "accountCapabilitiesByProvider": {
                        "claude": {"officialLogin": true, "identityVerification": true, "isolatedMultiProfile": true},
                        "codex": {"officialLogin": true, "identityVerification": true, "isolatedMultiProfile": false},
                        "fourth-cli": {"officialLogin": true, "identityVerification": true, "isolatedMultiProfile": true}
                      }
                    }
                    """,
                ),
            )
        }

        val snapshot = AccountFailoverRepositoryImpl(hostRepo, api).load().getOrThrow()
        fun policy(provider: String) = snapshot.policies.getValue(ProviderId(provider))
        assertFalse(policy("claude").ownerAutoRotate)
        assertFalse(policy("codex").ownerAutoRotate)
        assertEquals(null, policy("codex").proactiveSwitchRemainingPct)
        assertTrue(policy("agy").ownerAutoRotate)
        assertEquals(null, policy("agy").proactiveSwitchRemainingPct)
        assertEquals(50, policy("fourth-cli").proactiveSwitchRemainingPct)
        assertEquals(listOf("f2"), policy("fourth-cli").backupAccountIds)

        val slices = AccountFailoverProjection.buildSlices(snapshot).associateBy { it.provider.wire }
        assertEquals(setOf("claude", "fourth-cli"), slices.filterValues { it.autoRotateSupported }.keys)
        assertFalse(slices.getValue("agy").rotatesAccounts)
        assertTrue(slices.getValue("fourth-cli").rotatesAccounts)
        assertTrue(slices.getValue("fourth-cli").allAccounts.single().isBillingInactive)
    }

    @Test
    fun rotationPatchSendsOnlyTheChangedFieldAndSurfacesTheOwnerRefusal() = runTest {
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = host("h1")
        val sent = mutableListOf<String>()
        var refuse = false
        val api = object : StubApiService() {
            override suspend fun patchSettings(body: JsonObject): Response<DeskSettingsDto> {
                sent += body.toString()
                return if (refuse) {
                    Response.error(
                        403,
                        """{"error":{"code":"owner_required","message":"owner only"}}""".toResponseBody("application/json".toMediaType()),
                    )
                } else {
                    Response.success(settings("""{"fourth-cli":{"ownerAutoRotate":true,"proactiveSwitchRemainingPct":15}}"""))
                }
            }
        }
        val repo = AccountFailoverRepositoryImpl(hostRepo, api)
        val provider = ProviderId("fourth-cli")

        val saved = repo.patchPolicy(provider, OwnerRotationEdit.AutoRotate(true)).getOrThrow()
        assertEquals(15, saved.getValue(provider).proactiveSwitchRemainingPct)
        repo.patchPolicy(provider, OwnerRotationEdit.ProactiveThreshold(null)).getOrThrow()
        assertTrue(repo.patchPolicy(provider, OwnerRotationEdit.ProactiveThreshold(51)).isFailure)
        assertEquals(
            listOf(
                """{"providers":{"accountFailover":{"fourth-cli":{"ownerAutoRotate":true}}}}""",
                """{"providers":{"accountFailover":{"fourth-cli":{"proactiveSwitchRemainingPct":null}}}}""",
            ),
            sent,
        )

        refuse = true
        assertEquals("이 작업은 컴퓨터에서만 할 수 있습니다.", repo.patchPolicy(provider, OwnerRotationEdit.AutoRotate(true)).exceptionOrNull()?.message)
    }
}
