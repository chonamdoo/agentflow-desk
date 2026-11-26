package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.network.dto.EstopReleaseChallengeResponseDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.EstopResponseDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitRequestDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitResponseDto
import com.agentflow.mobile.core.network.dto.MobileDeviceDto
import com.agentflow.mobile.core.network.dto.MobileDevicesResponseDto
import com.agentflow.mobile.core.network.dto.PushEnabledDto
import com.agentflow.mobile.core.network.dto.PushTokenRequestDto
import com.agentflow.mobile.core.network.dto.PushTokenResponseDto
import com.agentflow.mobile.core.network.dto.RevokeDeviceResponseDto
import java.security.MessageDigest
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class HostFeatureRepositoriesTest {

    @Test
    fun genUiSubmitSendsOnlyTheValuesAndReturnsTheApprovalTheHostCreated() = runTest {
        var seen: Triple<String, String, GenUiSubmitRequestDto>? = null
        val api = object : StubApiService() {
            override suspend fun submitGenUiBlock(botId: String, blockId: String, request: GenUiSubmitRequestDto): Response<GenUiSubmitResponseDto> {
                seen = Triple(botId, blockId, request)
                return Response.success(201, GenUiSubmitResponseDto(blockId = blockId, approvalId = "apr_1", cardId = "apr:apr_1", actionClass = "write_external"))
            }
        }
        val result = GenUiRepositoryImpl(FakeHostRepository(), api).submit("bot-1", "gen_abc", mapOf("name" to "써니")).getOrThrow()
        assertEquals("apr_1", result.approvalId)
        assertEquals("apr:apr_1", result.cardId)
        assertEquals("bot-1", seen?.first)
        assertEquals("gen_abc", seen?.second)
        assertEquals(mapOf("name" to "써니"), seen?.third?.values)
    }

    @Test
    fun genUiSubmitFailureNamesTheHostCodeAndIsNeverAccepted() = runTest {
        var code = "block_not_open"
        var status = 409
        val api = object : StubApiService() {
            override suspend fun submitGenUiBlock(botId: String, blockId: String, request: GenUiSubmitRequestDto): Response<GenUiSubmitResponseDto> =
                Response.error(status, """{"error":{"code":"$code","message":"m"}}""".toResponseBody())
        }
        val repo = GenUiRepositoryImpl(FakeHostRepository(), api)
        assertTrue(repo.submit("b", "g", emptyMap()).exceptionOrNull()!!.message!!.contains("block_not_open"))
        code = "mobile_scope_denied"; status = 403
        assertTrue(repo.submit("b", "g", emptyMap()).exceptionOrNull()!!.message!!.contains("읽기 전용"))
        code = "invalid_values"; status = 400
        assertTrue(repo.submit("b", "g", emptyMap()).isFailure)
    }

    @Test
    fun devicesListKeepsScopeLastSeenAndCurrentMarker() = runTest {
        val api = object : StubApiService() {
            override suspend fun getMobileDevices(): Response<MobileDevicesResponseDto> = Response.success(
                MobileDevicesResponseDto(
                    devices = listOf(
                        MobileDeviceDto("d1", "Pixel 9", "mobile:standard", "2026-11-26T00:00:00Z", true, biometricKeyRegistered = true),
                        MobileDeviceDto("d2", "iPhone 16 Pro", "mobile:readonly", "", false),
                    ),
                    push = PushEnabledDto(apns = false, fcm = true),
                ),
            )
        }
        val overview = DeviceRepositoryImpl(FakeHostRepository(), api).load().getOrThrow()
        assertEquals(2, overview.devices.size)
        assertTrue(overview.devices[0].isCurrent)
        assertEquals("mobile:standard", overview.devices[0].scope)
        assertEquals(1_795_651_200_000L, overview.devices[0].lastSeenEpochMs)
        assertEquals(0L, overview.devices[1].lastSeenEpochMs)
        assertFalse(overview.devices[1].isCurrent)
        assertTrue(overview.devices[0].biometricKeyRegistered)
        assertFalse(overview.devices[1].biometricKeyRegistered)
        assertTrue(overview.fcmEnabled)
        assertFalse(overview.apnsEnabled)
    }

    @Test
    fun revokeCurrentForgetsTheProfileOnlyAfterTheHostRevoked() = runTest {
        var revoked = false
        val api = object : StubApiService() {
            override suspend fun revokeCurrentDevice(): Response<RevokeDeviceResponseDto> =
                if (revoked) Response.success(RevokeDeviceResponseDto(true, "d1"))
                else Response.error(403, """{"error":{"code":"device_revoke_own_only"}}""".toResponseBody())
        }
        val host = FakeHostRepository()
        val repo = DeviceRepositoryImpl(host, api)
        assertTrue(repo.revokeCurrent().isFailure)
        assertTrue(host.removed.isEmpty())
        revoked = true
        assertTrue(repo.revokeCurrent().isSuccess)
        assertEquals(listOf("pair-desk"), host.removed)
    }

    @Test
    fun pushRegistrationSendsAnFcmTokenAndReportsWhetherTheServerCanPush() = runTest {
        var sent: PushTokenRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun registerPushToken(request: PushTokenRequestDto): Response<PushTokenResponseDto> {
                sent = request
                return Response.success(PushTokenResponseDto(registered = true, platform = "fcm", serverPushEnabled = false))
            }
        }
        val enabled = PushRegistrationRepositoryImpl(FakeHostRepository(), api).registerFcmToken("token-12345678").getOrThrow()
        assertEquals("fcm", sent?.platform)
        assertEquals("token-12345678", sent?.token)
        assertFalse(enabled)
    }

    private fun sha(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    private fun visual(sha: String) = VisualEvidence("ev_1", "art_1", "moru_screenshot_jpeg", sha, "")

    @Test
    fun evidenceImageIsAcceptedOnlyWhenItsHashMatchesTheRecordedOne() = runTest {
        val bytes = byteArrayOf(1, 2, 3, 4, 5)
        var requested: Pair<String, String?>? = null
        val api = object : StubApiService() {
            override suspend fun getQaEvidenceImage(evidenceId: String, artifactId: String?): Response<ResponseBody> {
                requested = evidenceId to artifactId
                return Response.success(bytes.toResponseBody("image/jpeg".toMediaType()), okhttp3.Headers.headersOf("Content-Type", "image/jpeg"))
            }
        }
        val repo = EvidenceImageRepositoryImpl(FakeHostRepository(), api)

        val ok = repo.load(visual(sha(bytes).uppercase())).getOrThrow()
        assertTrue(ok.matchesRecorded)
        assertEquals(sha(bytes), ok.sha256)
        assertEquals("image/jpeg", ok.mimeType)
        assertEquals("ev_1" to "art_1", requested)

        val tampered = repo.load(visual("0".repeat(64))).getOrThrow()
        assertFalse(tampered.matchesRecorded)
        assertEquals(sha(bytes), tampered.sha256)
    }

    @Test
    fun evidenceImageErrorsCarryTheHostCode() = runTest {
        val api = object : StubApiService() {
            override suspend fun getQaEvidenceImage(evidenceId: String, artifactId: String?): Response<ResponseBody> =
                Response.error(409, """{"error":{"code":"artifact_unverified"}}""".toResponseBody())
        }
        val error = EvidenceImageRepositoryImpl(FakeHostRepository(), api).load(visual("a".repeat(64))).exceptionOrNull()
        assertTrue(error!!.message!!.contains("artifact_unverified"))
    }

    @Test
    fun estopReleaseSendsTheChallengeIdAndSignatureOnly() = runTest {
        var request: EstopRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun requestEstopReleaseChallenge(): Response<EstopReleaseChallengeResponseDto> =
                Response.success(EstopReleaseChallengeResponseDto("tbc_abc12345", "2026-11-26T00:01:00Z", "agentflow-bio-v1\ntbc_abc12345\nestop-release:4\n-"))

            override suspend fun setBotEstop(request: EstopRequestDto): Response<EstopResponseDto> {
                seen = request
                return Response.success(EstopResponseDto(estop = false, estopEpoch = 4))
            }
        }
        val repo = EstopRepositoryImpl(FakeHostRepository(), api)
        val challenge = repo.requestReleaseChallenge().getOrThrow()
        assertEquals("tbc_abc12345", challenge.id)
        assertEquals("agentflow-bio-v1\ntbc_abc12345\nestop-release:4\n-", challenge.signingPayload)
        val state = repo.release(challenge.id, "c2ln", "mobile_estop_release").getOrThrow()
        request = seen
        assertFalse(state.active)
        assertEquals(false, request?.active)
        assertEquals("tbc_abc12345", request?.biometricChallengeId)
        assertEquals("c2ln", request?.biometricSignature)
        val wire = com.agentflow.mobile.core.network.di.NetworkModule.provideJson().encodeToString(EstopRequestDto.serializer(), request!!)
        assertFalse(wire.contains("biometricVerified"))
    }

    private var seen: EstopRequestDto? = null

    @Test
    fun estopReleaseRefusalKeepsTheHaltAndNamesTheCode() = runTest {
        var code = "release_challenge_invalid"
        val api = object : StubApiService() {
            override suspend fun requestEstopReleaseChallenge(): Response<EstopReleaseChallengeResponseDto> =
                Response.error(409, """{"error":{"code":"estop_not_active"}}""".toResponseBody())

            override suspend fun setBotEstop(request: EstopRequestDto): Response<EstopResponseDto> =
                Response.error(403, """{"error":{"code":"$code"}}""".toResponseBody())
        }
        val repo = EstopRepositoryImpl(FakeHostRepository(), api)
        assertTrue(repo.requestReleaseChallenge().exceptionOrNull()!!.message!!.contains("estop_not_active"))
        assertTrue(repo.release("tbc_x", "sig", "r").exceptionOrNull()!!.message!!.contains("release_challenge_invalid"))
        code = "biometric_key_missing"
        assertTrue(repo.release("tbc_x", "sig", "r").exceptionOrNull()!!.message!!.contains("키가 등록돼 있지 않습니다"))
    }

    @Test
    fun biometricKeyRegistrationProvesTheKeyThenPostsOnlyThePublicKey() = runTest {
        var posted: String? = null
        var status = 200
        val api = object : StubApiService() {
            override suspend fun registerBiometricKey(request: com.agentflow.mobile.core.network.dto.BiometricKeyRequestDto): Response<Unit> {
                posted = request.publicKey
                return if (status == 200) Response.success(Unit)
                else Response.error(status, """{"error":{"code":"biometric_key_exists"}}""".toResponseBody())
            }
        }
        val keys = object : com.agentflow.mobile.domain.repository.BiometricKeyProvider {
            var available = true
            override fun publicKeyBase64(): String? = if (available) "U1BLSQ==" else null
        }
        val signer = FakeSigner()
        val repo = BiometricKeyRepositoryImpl(FakeHostRepository(), api, keys, signer)

        assertTrue(repo.register().isSuccess)
        assertEquals("U1BLSQ==", posted)
        assertEquals(listOf(com.agentflow.mobile.core.model.BiometricSigning.REGISTRATION_PROOF_PAYLOAD), signer.payloads)

        status = 409
        assertTrue(repo.register().exceptionOrNull()!!.message!!.contains("biometric_key_exists"))

        posted = null
        keys.available = false
        assertTrue(repo.register().isFailure)
        assertNull(posted)

        keys.available = true
        val refusedSigner = FakeSigner(Result.failure(IllegalStateException("지문 인증을 마치지 못했습니다")))
        assertTrue(BiometricKeyRepositoryImpl(FakeHostRepository(), api, keys, refusedSigner).register().isFailure)
        assertNull(posted)
    }
}
