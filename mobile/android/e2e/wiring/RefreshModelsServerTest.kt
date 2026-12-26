package com.agentflow.mobile.e2e

import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class RefreshModelsServerTest : WiringServerCase() {
    private fun repository(device: Device, token: String): WorkspaceRepository {
        val registry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs)
        }
        val retrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)),
            json,
        )
        val hosts = InMemoryHostRepository(listOf(device.host), token)
        return WorkspaceRepository(hosts, registry, NetworkModule.provideWorkspaceApi(retrofit), SessionExpiry()) {
            error("unused")
        }
    }

    @Test
    fun refreshModelsRespectsMobileScopeAndHandlesUnknownProviderOnRealServer() {
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val readonly = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val staleReadonly = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)

        val ownerRepo = repository(owner, ownerToken)
        val readonlyRepo = repository(readonly, readonlyToken)
        val staleReadonlyRepo = repository(staleReadonly, readonlyToken)

        val localBlocked = runBlocking { readonlyRepo.refreshProviderModels(readonly.host, "nova-local") }
        assertTrue(localBlocked.isFailure)
        assertEquals("읽기 전용 연결입니다.", localBlocked.exceptionOrNull()?.message)

        val serverRefused = runBlocking { staleReadonlyRepo.refreshProviderModels(staleReadonly.host, "nova-local") }
        assertTrue(serverRefused.isFailure)
        assertEquals("이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요.", serverRefused.exceptionOrNull()?.message)

        val invalidId = runBlocking { ownerRepo.refreshProviderModels(owner.host, "../x") }
        assertTrue(invalidId.isFailure)
        assertEquals("프로바이더를 확인할 수 없습니다.", invalidId.exceptionOrNull()?.message)

        val unknown = runBlocking { ownerRepo.refreshProviderModels(owner.host, "nova-local") }
        assertTrue(unknown.isFailure)
        assertEquals("요청을 처리하지 못했습니다 (HTTP 400).", unknown.exceptionOrNull()?.message)

        val providerId = call("GET", "/api/providers")
            .getValue("providers")
            .jsonArray
            .first()
            .jsonObject
            .text("id")
        val knownResult = runBlocking { ownerRepo.refreshProviderModels(owner.host, providerId) }
        if (knownResult.isFailure) {
            val message = knownResult.exceptionOrNull()?.message.orEmpty()
            assertTrue(message.isNotBlank())
            assertNotEquals("이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요.", message)
            assertNotEquals("읽기 전용 연결입니다.", message)
        }
    }
}
