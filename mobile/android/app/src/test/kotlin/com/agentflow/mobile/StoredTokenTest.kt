package com.agentflow.mobile

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.core.network.vpn.AndroidVpnTransportMonitor
import com.agentflow.mobile.data.repository.HostConnectionRepositoryImpl
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.security.Security
import java.util.concurrent.atomic.AtomicReference
import javax.crypto.SecretKey
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class StoredTokenTest {
    private val json = NetworkModule.provideJson()
    private val store by lazy {
        EncryptedHostProfileStore(RuntimeEnvironment.getApplication(), KeystoreTokenCipher(), json)
    }

    private class KeyThatRuns(private val key: SecretKey, change: suspend () -> Unit) : SecretKey {
        private val waiting = AtomicReference<(suspend () -> Unit)?>(change)

        val hasRun: Boolean
            get() = waiting.get() == null

        override fun getAlgorithm(): String = key.algorithm
        override fun getFormat(): String = key.format
        override fun getEncoded(): ByteArray {
            waiting.getAndSet(null)?.let { runBlocking { it() } }
            return key.encoded
        }
    }

    private fun host(id: String) = HostProfile(
        id = id,
        displayName = id,
        baseUrl = "https://$id.example.test",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
    )

    private fun whileATokenIsBeingSaved(change: suspend () -> Unit, save: suspend () -> Unit) = runBlocking {
        val key = requireNotNull(SoftwareAndroidKeyStore.key.get())
        val running = KeyThatRuns(key, change)
        SoftwareAndroidKeyStore.key.set(running)
        save()
        SoftwareAndroidKeyStore.key.set(key)
        assertEquals(true, running.hasRun)
    }

    @Before
    fun saveOneListedAndOneUnlistedToken() {
        SoftwareAndroidKeyStore.key.set(null)
        Security.addProvider(SoftwareAndroidKeyStore)
        runBlocking {
            store.saveProfiles(listOf(host("kept")))
            store.saveToken("kept", "token-kept")
            store.saveToken("removed", "token-removed")
        }
    }

    @After
    fun forgetEverything() {
        runBlocking {
            store.saveProfiles(emptyList())
            store.forgetUnlistedTokens()
        }
        SoftwareAndroidKeyStore.key.set(null)
        Security.removeProvider(SoftwareAndroidKeyStore.name)
    }

    @Test
    fun openingTheAppForgetsTheUnlistedTokenAndKeepsTheComputer() = runBlocking {
        assertEquals("token-removed", store.readToken("removed"))
        val registry = ActiveHostRegistry()
        val hosts = HostConnectionRepositoryImpl(
            store,
            registry,
            NetworkModule.provideUnauthenticatedApiService(NetworkModule.provideUnauthenticatedOkHttpClient(), json),
            AndroidVpnTransportMonitor(RuntimeEnvironment.getApplication()),
            NetworkModule.provideApiService(
                NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json),
            ),
            object : BiometricKeyProvider {
                override fun publicKeyBase64(): String? = null
            },
            json,
            SessionExpiry(),
        )
        withTimeout(10_000) {
            while (store.readToken("removed") != null || hosts.activeProfile.value == null) delay(20)
        }
        assertEquals(listOf("kept"), store.readProfiles().map { it.id })
        assertEquals("token-kept", hosts.activeBearerToken())
    }

    @Test
    fun aForgottenTokenDoesNotComeBackWhenAnotherIsBeingSaved() {
        whileATokenIsBeingSaved({ store.forgetUnlistedTokens() }) { store.saveToken("kept", "token-new") }
        assertNull(runBlocking { store.readToken("removed") })
        assertEquals("token-new", runBlocking { store.readToken("kept") })

        runBlocking { store.saveToken("removed", "token-removed") }
        whileATokenIsBeingSaved({ store.saveToken("removed", null) }) { store.saveToken("kept", "token-newer") }
        assertNull(runBlocking { store.readToken("removed") })
        assertEquals("token-newer", runBlocking { store.readToken("kept") })
    }

    @Test
    fun twoTokensSavedAtOnceAreBothKept() {
        whileATokenIsBeingSaved({ store.saveToken("second", "token-second") }) { store.saveToken("kept", "token-new") }
        assertEquals("token-second", runBlocking { store.readToken("second") })
        assertEquals("token-new", runBlocking { store.readToken("kept") })
    }
}
