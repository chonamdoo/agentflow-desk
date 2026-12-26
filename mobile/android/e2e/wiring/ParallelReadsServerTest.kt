package com.agentflow.mobile.e2e

import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.BotOperationsRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ParallelReadsServerTest : WiringServerCase() {
    @Test
    fun parallelHomeBotDetailAndPersonalReadsReturnConsistentDataAndFailOn401() {
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val botId = call(
            "POST",
            "/api/bots",
            """{"slug":"parallel-read-bot","displayName":"병렬 읽기 봇","kind":"specialist","role":"ops"}""",
        ).getValue("bot").jsonObject.text("botId")
        val hosts = InMemoryHostRepository(listOf(phone.host), token)
        val registry = ActiveHostRegistry().apply {
            update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(http, json))
        val botOps = BotOperationsRepositoryImpl(hosts, api)

        runBlocking {
            val snapshot = phone.snapshots.fetchSnapshot().getOrThrow()
            assertTrue(snapshot.serverVersion.isNotBlank())
            assertTrue(snapshot.bots.any { it.botId == botId })

            val detail = botOps.loadBotDetail(botId).getOrThrow()
            assertEquals(botId, detail.bot.botId)
            assertEquals("병렬 읽기 봇", detail.bot.displayName)

            val overview = phone.personal.fetchOverview()
            assertTrue(overview is PersonalAssistResult.Success)

            val badToken = "afm_invalid_token_0123456789"
            val badHost = HostProfile(
                id = "live-bad-401",
                displayName = "Bad Token Desk",
                baseUrl = phone.host.baseUrl,
                scope = MobileScope.MOBILE_STANDARD.wire,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                isActive = true,
                pairedAtEpochMs = System.currentTimeMillis(),
            )
            val badHosts = InMemoryHostRepository(listOf(badHost), badToken)
            val badRegistry = ActiveHostRegistry().apply {
                update(badHost.baseUrl, badToken, badHost.id, badHost.pairedAtEpochMs)
            }
            val badHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(badRegistry))
            val badApi = NetworkModule.provideApiService(NetworkModule.provideRetrofit(badHttp, json))
            val badSnapshot = DeskSnapshotRepositoryImpl(badHosts, badApi).fetchSnapshot()
            assertTrue(badSnapshot.isFailure)
            assertTrue(badSnapshot.exceptionOrNull() is UnauthorizedSessionException)
        }
    }
}
