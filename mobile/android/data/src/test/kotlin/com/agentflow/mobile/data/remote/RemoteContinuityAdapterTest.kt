package com.agentflow.mobile.data.remote

import java.math.BigInteger
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteContinuityAdapterTest {

    private class FakeNetworkPathProvider : RemoteNetworkPathProvider {
        val handles = mutableListOf<FakeHandle>()
        val callbacks = mutableListOf<RemoteNetworkPathCallback>()
        var registerCalls: Int = 0

        override fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle {
            registerCalls += 1
            callbacks += callback
            val handle = FakeHandle()
            handles += handle
            return handle
        }

        class FakeHandle : RemoteNetworkObserverHandle {
            var closeCalls: Int = 0
            override fun close() {
                closeCalls += 1
            }
        }
    }

    private fun generateP256KeyPair(): KeyPair {
        val generator = KeyPairGenerator.getInstance("EC")
        generator.initialize(ECGenParameterSpec("secp256r1"))
        return generator.generateKeyPair()
    }

    private fun signRawP256(keyPair: KeyPair, message: ByteArray): ByteArray {
        val signer = Signature.getInstance("SHA256withECDSA")
        signer.initSign(keyPair.private)
        signer.update(message)
        return HostKeyCrypto.derToRawEcdsaP256Signature(signer.sign())
    }

    private fun noiseKey(seed: Int): ByteArray =
        ByteArray(REMOTE_X25519_PUBLIC_KEY_LENGTH) { index ->
            val value = ((seed + index) and 0xFF).toByte()
            if (value == 0.toByte()) 1.toByte() else value
        }

    @Test
    fun adapterDefaultsToDisabledAndRejectsStartAndActivation() {
        val provider = FakeNetworkPathProvider()
        val adapter = RemoteContinuityAdapter(pathProvider = provider)

        assertFalse(adapter.isEncryptedRemoteEnabled)
        assertThrows(RemoteContinuityException.Disabled::class.java) {
            adapter.start()
        }
        assertEquals(0, provider.registerCalls)
        assertThrows(RemoteContinuityException.Disabled::class.java) {
            adapter.activateSession(
                RemoteRouteCandidate(
                    kind = RemoteRouteKind.RELAY,
                    verifiedHostKeyMatchesPin = true,
                    candidateAuthenticated = true,
                    hostKeyEpoch = 0uL,
                    deviceEpoch = 0uL,
                    permissionEpoch = 0uL,
                ),
                nowMs = 1_000L,
            )
        }
    }

    @Test
    fun networkObserverDropsStaleCallbacksAndCleansUpOnClose() {
        val provider = FakeNetworkPathProvider()
        val events = mutableListOf<RemoteNetworkPath>()
        val observer = EncryptedRemoteNetworkObserver(provider) { events += it }

        assertTrue(observer.start())
        val firstGen = observer.currentGeneration
        val firstCallback = provider.callbacks[0]
        val firstHandle = provider.handles[0]
        assertTrue(observer.isRunning)

        observer.stop()
        assertEquals(1, firstHandle.closeCalls)
        assertFalse(observer.isRunning)
        assertTrue(observer.currentGeneration > firstGen)

        firstCallback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 10L))
        assertTrue(events.isEmpty())

        assertTrue(observer.start())
        val secondCallback = provider.callbacks[1]
        val secondHandle = provider.handles[1]

        firstCallback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.ETHERNET, true, true, 11L))
        assertTrue(events.isEmpty())

        secondCallback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 20L))
        secondCallback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.CELLULAR, true, true, 21L))
        assertEquals(2, events.size)

        secondCallback.onPathLost(20L)
        assertEquals(RemoteNetworkPathKind.CELLULAR, events.last().kind)
        assertEquals(21L, events.last().networkId)

        secondCallback.onPathLost(21L)
        assertEquals(RemoteNetworkPathKind.UNAVAILABLE, events.last().kind)
        assertFalse(events.last().isAvailable)

        observer.close()
        assertEquals(1, secondHandle.closeCalls)
        assertTrue(observer.isClosed)
        assertFalse(observer.start())

        secondCallback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 22L))
        assertEquals(4, events.size)
    }

    @Test
    fun triStateDisconnectSeparatesTransportLostDeviceRevokedAndUserAbort() {
        val provider = FakeNetworkPathProvider()
        var nowMs = 1_000L
        var abortInvocations = 0
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pathProvider = provider,
            clockMs = { nowMs },
            onUserAbort = { abortInvocations += 1 },
        )

        assertTrue(adapter.start())
        val handle = provider.handles[0]
        val callback = provider.callbacks[0]
        callback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 1L))
        nowMs = 3_500L
        adapter.markJobRunning("job-1", "bookmark-42")
        val initialGen = adapter.activateSession(
            RemoteRouteCandidate(
                RemoteRouteKind.LAN,
                verifiedHostKeyMatchesPin = true,
                candidateAuthenticated = true,
                hostKeyEpoch = 0uL,
                deviceEpoch = 0uL,
                permissionEpoch = 0uL,
            ),
            nowMs = nowMs,
        )
        assertTrue(initialGen > 0uL)

        val binding = ResumeTicketBinding("host-1", "dev-1", 1uL, 1uL, 1uL)
        adapter.ticketStore.issue(ResumeTicket("ticket-1", binding, nowMs, nowMs + 60_000L), nowMs)
        adapter.cursorStore.saveCursor("/ws", globalSeq = 12uL, eventPermissionEpoch = 0uL)

        val lostOutcome = adapter.disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = nowMs + 100L)
        assertTrue(lostOutcome.trustPreserved)
        assertTrue(lostOutcome.jobsPreserved)
        assertTrue(lostOutcome.cursorsPreserved)
        assertTrue(lostOutcome.ticketsPreserved)
        assertFalse(lostOutcome.invokedAbort)
        assertEquals(0, abortInvocations)
        assertEquals(DeviceTrustState.PINNED, adapter.trustState)
        assertEquals(UserJobState.RUNNING, adapter.jobState)
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertEquals("bookmark-42", adapter.getJobBookmark("job-1"))
        assertEquals(0L, adapter.routeController.lanDwellMs(nowMs + 100L))
        assertEquals(1, adapter.ticketStore.activeCount)
        assertEquals(1, adapter.cursorStore.size)

        val abortOutcome = adapter.disconnect(RemoteDisconnectReason.USER_ABORT, nowMs = nowMs + 200L)
        assertTrue(abortOutcome.trustPreserved)
        assertFalse(abortOutcome.jobsPreserved)
        assertTrue(abortOutcome.invokedAbort)
        assertEquals(1, abortInvocations)
        assertEquals(DeviceTrustState.PINNED, adapter.trustState)
        assertEquals(UserJobState.ABORTED, adapter.jobState)

        val revokeOutcome = adapter.disconnect(RemoteDisconnectReason.DEVICE_REVOKED, nowMs = nowMs + 300L)
        assertFalse(revokeOutcome.trustPreserved)
        assertFalse(revokeOutcome.cursorsPreserved)
        assertFalse(revokeOutcome.ticketsPreserved)
        assertTrue(revokeOutcome.revoked)
        assertFalse(revokeOutcome.invokedAbort)
        assertEquals(1, abortInvocations)
        assertEquals(DeviceTrustState.REVOKED, adapter.trustState)
        assertEquals(LogicalSessionState.REVOKED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertNull(adapter.getJobBookmark("job-1"))
        assertEquals(0, adapter.ticketStore.activeCount)
        assertEquals(0, adapter.cursorStore.size)
        assertTrue(adapter.routeController.isRevoked)
        assertEquals(1, handle.closeCalls)

        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.disconnect(RemoteDisconnectReason.USER_ABORT, nowMs = nowMs + 400L)
        }
        assertEquals(1, abortInvocations)
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.start()
        }
    }

    @Test
    fun hostKeyPinStoreVerifiesDualSignedRotationMatchingAfRemoteSecureTranscript() {
        val oldKey = generateP256KeyPair()
        val newKey = generateP256KeyPair()
        val otherKey = generateP256KeyPair()
        val oldSec1 = HostKeyCrypto.encodeP256PublicKeySec1(oldKey.public as ECPublicKey)
        val newSec1 = HostKeyCrypto.encodeP256PublicKeySec1(newKey.public as ECPublicKey)
        val otherSec1 = HostKeyCrypto.encodeP256PublicKeySec1(otherKey.public as ECPublicKey)
        val oldNoise = noiseKey(1)
        val newNoise = noiseKey(40)
        val store = HostKeyPinStore()

        val initialPin = HostPin("host-alpha", 1uL, oldSec1, oldNoise)
        store.pinInitial(initialPin)
        store.pinInitial(initialPin)
        store.verifyDiscoveredHost("host-alpha", 1uL, oldSec1, oldNoise)

        val expectedOldTranscript = buildList<Byte> {
            addAll("nara-remote-host-rotate-v1\u0000".encodeToByteArray().toList())
            addAll("old\u0000".encodeToByteArray().toList())
            add(1.toByte())
            add(0.toByte())
            add("host-alpha".length.toByte())
            addAll("host-alpha".encodeToByteArray().toList())
            addAll(byteArrayOf(0, 0, 0, 0, 0, 0, 0, 1).toList())
            addAll(byteArrayOf(0, 0, 0, 0, 0, 0, 0, 2).toList())
            addAll(oldSec1.toList())
            addAll(newSec1.toList())
            addAll(newNoise.toList())
            addAll(byteArrayOf(0, 0, 0, 0, 0, 0, 0x13, 0x88.toByte()).toList())
        }.toByteArray()

        val oldTranscript = HostKeyCrypto.rotationTranscript(
            protocolVersion = REMOTE_PROTOCOL_VERSION,
            hostId = "host-alpha",
            prevHostKeyEpoch = 1uL,
            newHostKeyEpoch = 2uL,
            prevHostIdentityPubkey = oldSec1,
            newHostIdentityPubkey = newSec1,
            newHostNoisePubkey = newNoise,
            issuedAtMs = 5_000uL,
            role = HostKeyRotationRole.OLD_KEY,
        )
        val newTranscript = HostKeyCrypto.rotationTranscript(
            protocolVersion = REMOTE_PROTOCOL_VERSION,
            hostId = "host-alpha",
            prevHostKeyEpoch = 1uL,
            newHostKeyEpoch = 2uL,
            prevHostIdentityPubkey = oldSec1,
            newHostIdentityPubkey = newSec1,
            newHostNoisePubkey = newNoise,
            issuedAtMs = 5_000uL,
            role = HostKeyRotationRole.NEW_KEY,
        )
        assertArrayEquals(expectedOldTranscript, oldTranscript)

        val validCert = HostKeyRotationCertificate(
            protocolVersion = REMOTE_PROTOCOL_VERSION,
            hostId = "host-alpha",
            prevHostKeyEpoch = 1uL,
            newHostKeyEpoch = 2uL,
            newHostIdentityPubkey = newSec1,
            newHostNoisePubkey = newNoise,
            issuedAtMs = 5_000uL,
            oldKeySignature = signRawP256(oldKey, oldTranscript),
            newKeySignature = signRawP256(newKey, newTranscript),
        )

        val rotated = store.applyRotation(validCert)
        assertEquals(2uL, rotated.hostKeyEpoch)
        assertArrayEquals(newSec1, rotated.identityPublicKey)
        assertArrayEquals(newNoise, rotated.noiseStaticPublicKey)

        assertThrows(RemoteContinuityException.HostEpochDowngrade::class.java) {
            store.verifyDiscoveredHost("host-alpha", 1uL, oldSec1, oldNoise)
        }
        assertThrows(RemoteContinuityException.HostKeyRotationInvalid::class.java) {
            val badSigCert = HostKeyRotationCertificate(
                protocolVersion = REMOTE_PROTOCOL_VERSION,
                hostId = "host-alpha",
                prevHostKeyEpoch = 2uL,
                newHostKeyEpoch = 3uL,
                newHostIdentityPubkey = otherSec1,
                newHostNoisePubkey = noiseKey(90),
                issuedAtMs = 6_000uL,
                oldKeySignature = signRawP256(
                    oldKey,
                    HostKeyCrypto.rotationTranscript(
                        REMOTE_PROTOCOL_VERSION, "host-alpha", 2uL, 3uL, newSec1, otherSec1, noiseKey(90), 6_000uL,
                        HostKeyRotationRole.OLD_KEY,
                    ),
                ),
                newKeySignature = signRawP256(
                    otherKey,
                    HostKeyCrypto.rotationTranscript(
                        REMOTE_PROTOCOL_VERSION, "host-alpha", 2uL, 3uL, newSec1, otherSec1, noiseKey(90), 6_000uL,
                        HostKeyRotationRole.NEW_KEY,
                    ),
                ),
            )
            store.applyRotation(badSigCert)
        }
    }

    @Test
    fun hostKeyPinStoreRejectsInvalidKeysAliasingUnchangedKeysAndEmptyHostId() {
        val k1 = generateP256KeyPair()
        val k2 = generateP256KeyPair()
        val k3 = generateP256KeyPair()
        val s1 = HostKeyCrypto.encodeP256PublicKeySec1(k1.public as ECPublicKey)
        val s2 = HostKeyCrypto.encodeP256PublicKeySec1(k2.public as ECPublicKey)
        val s3 = HostKeyCrypto.encodeP256PublicKeySec1(k3.public as ECPublicKey)
        val n1 = noiseKey(1)
        val n2 = noiseKey(50)
        val n3 = noiseKey(100)
        val store = HostKeyPinStore()

        assertThrows(RemoteContinuityException.InvalidIdentifier::class.java) {
            HostPin("", 1uL, s1, n1)
        }
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            HostPin("host-bad", 1uL, ByteArray(64), n1)
        }
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            val badPrefix = s1.copyOf().apply { this[0] = 0x02 }
            HostPin("host-bad", 1uL, badPrefix, n1)
        }
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            val offCurve = ByteArray(REMOTE_P256_PUBLIC_KEY_LENGTH).apply {
                this[0] = 0x04
                this[32] = 0x01
                this[64] = 0x02
            }
            HostPin("host-bad", 1uL, offCurve, n1)
        }
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            HostPin("host-bad", 1uL, s1, ByteArray(REMOTE_X25519_PUBLIC_KEY_LENGTH))
        }

        store.pinInitial(HostPin("host-1", 1uL, s1, n1))
        assertThrows(RemoteContinuityException.KeyAliasingDetected::class.java) {
            store.pinInitial(HostPin("host-2", 1uL, s1, n2))
        }
        assertThrows(RemoteContinuityException.KeyAliasingDetected::class.java) {
            store.pinInitial(HostPin("host-2", 1uL, s2, n1))
        }

        val unchangedIdCert = HostKeyRotationCertificate(
            protocolVersion = REMOTE_PROTOCOL_VERSION,
            hostId = "host-1",
            prevHostKeyEpoch = 1uL,
            newHostKeyEpoch = 2uL,
            newHostIdentityPubkey = s1,
            newHostNoisePubkey = n2,
            issuedAtMs = 1_000uL,
            oldKeySignature = ByteArray(REMOTE_P256_SIGNATURE_LENGTH),
            newKeySignature = ByteArray(REMOTE_P256_SIGNATURE_LENGTH),
        )
        assertThrows(RemoteContinuityException.HostKeyRotationInvalid::class.java) {
            store.applyRotation(unchangedIdCert)
        }

        val unchangedNoiseCert = HostKeyRotationCertificate(
            protocolVersion = REMOTE_PROTOCOL_VERSION,
            hostId = "host-1",
            prevHostKeyEpoch = 1uL,
            newHostKeyEpoch = 2uL,
            newHostIdentityPubkey = s2,
            newHostNoisePubkey = n1,
            issuedAtMs = 1_000uL,
            oldKeySignature = ByteArray(REMOTE_P256_SIGNATURE_LENGTH),
            newKeySignature = ByteArray(REMOTE_P256_SIGNATURE_LENGTH),
        )
        assertThrows(RemoteContinuityException.HostKeyRotationInvalid::class.java) {
            store.applyRotation(unchangedNoiseCert)
        }

        store.pinInitial(HostPin("host-2", 1uL, s2, n2))
        val aliasRotateCert = HostKeyRotationCertificate(
            protocolVersion = REMOTE_PROTOCOL_VERSION,
            hostId = "host-1",
            prevHostKeyEpoch = 1uL,
            newHostKeyEpoch = 2uL,
            newHostIdentityPubkey = s2,
            newHostNoisePubkey = n3,
            issuedAtMs = 1_000uL,
            oldKeySignature = ByteArray(REMOTE_P256_SIGNATURE_LENGTH),
            newKeySignature = ByteArray(REMOTE_P256_SIGNATURE_LENGTH),
        )
        assertThrows(RemoteContinuityException.KeyAliasingDetected::class.java) {
            store.applyRotation(aliasRotateCert)
        }

        val staleEpochCert = HostKeyRotationCertificate(
            protocolVersion = REMOTE_PROTOCOL_VERSION,
            hostId = "host-1",
            prevHostKeyEpoch = 0uL,
            newHostKeyEpoch = 1uL,
            newHostIdentityPubkey = s3,
            newHostNoisePubkey = n3,
            issuedAtMs = 1_000uL,
            oldKeySignature = ByteArray(REMOTE_P256_SIGNATURE_LENGTH),
            newKeySignature = ByteArray(REMOTE_P256_SIGNATURE_LENGTH),
        )
        assertThrows(RemoteContinuityException.HostEpochDowngrade::class.java) {
            store.applyRotation(staleEpochCert)
        }
    }

    @Test
    fun routeControllerEnforcesLanDwellGenerationFencingRekeyAndClockRollback() {
        val controller = RemoteRouteController()
        val relayCandidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 0uL)
        val lanCandidate = RemoteRouteCandidate(RemoteRouteKind.LAN, true, true, 0uL, 0uL, 0uL)

        val relayGen = controller.trySwitchToCandidate(relayCandidate, nowMs = 10_000L)
        assertEquals(1uL, relayGen)

        assertThrows(RemoteContinuityException.HostKeyMismatch::class.java) {
            controller.trySwitchToCandidate(RemoteRouteCandidate(RemoteRouteKind.LAN, false, true, 0uL, 0uL, 0uL), nowMs = 10_100L)
        }
        assertThrows(RemoteContinuityException.HandshakeRequired::class.java) {
            controller.trySwitchToCandidate(RemoteRouteCandidate(RemoteRouteKind.LAN, true, false, 0uL, 0uL, 0uL), nowMs = 10_100L)
        }
        assertEquals(relayGen, controller.currentGeneration)

        assertTrue(controller.recordNetworkPath(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 1L), 10_200L))
        assertThrows(RemoteContinuityException.LanDwellIncomplete::class.java) {
            controller.trySwitchToCandidate(lanCandidate, nowMs = 12_199L)
        }

        assertTrue(controller.recordNetworkPath(RemoteNetworkPath(RemoteNetworkPathKind.CELLULAR, true, true, 2L), 12_200L))
        assertEquals(0L, controller.lanDwellMs(15_000L))

        assertTrue(controller.recordNetworkPath(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 3L), 15_000L))
        controller.handleTransportLost(16_500L)
        assertEquals(0L, controller.lanDwellMs(17_500L))

        assertTrue(controller.recordNetworkPath(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 4L), 18_000L))
        val lanGen = controller.trySwitchToCandidate(lanCandidate, nowMs = 20_000L)
        assertEquals(2uL, lanGen)
        assertEquals(RemoteRouteKind.LAN, controller.currentRoute)

        assertThrows(RemoteContinuityException.StaleGeneration::class.java) {
            controller.validateWrite(relayGen, txDeltaBytes = 10L, nowMs = 20_100L)
        }
        assertThrows(RemoteContinuityException.StaleGeneration::class.java) {
            controller.validateWrite(lanGen + 1uL, txDeltaBytes = 10L, nowMs = 20_100L)
        }
        controller.validateWrite(lanGen, txDeltaBytes = 1_024L, nowMs = 20_100L)

        assertEquals(RemoteRekeyReason.CLOCK_ROLLBACK, controller.evaluateRekey(nowMs = 20_099L))
        assertThrows(RemoteContinuityException.ClockRollback::class.java) {
            controller.validateWrite(lanGen, txDeltaBytes = 10L, nowMs = 20_099L)
        }

        assertEquals(
            RemoteRekeyReason.BYTE_LIMIT_REACHED,
            controller.recordReceive(lanGen, rxDeltaBytes = Long.MAX_VALUE, nowMs = 20_200L),
        )

        val timeGen = controller.trySwitchToCandidate(
            relayCandidate.copy(resetsRekeyWindow = true),
            nowMs = 30_000L,
        )
        assertEquals(3uL, timeGen)
        assertNull(controller.evaluateRekey(nowMs = 30_000L + REMOTE_DEFAULT_REKEY_AFTER_MS - 1L))
        assertEquals(
            RemoteRekeyReason.TIME_LIMIT_REACHED,
            controller.evaluateRekey(nowMs = 30_000L + REMOTE_DEFAULT_REKEY_AFTER_MS),
        )
    }

    @Test
    fun resumeTicketStoreEnforcesSingleUseBindingZeroRttBlockClockRollbackAndBoundedHistory() {
        val persistedWatermarks = mutableListOf<Long>()
        val store = ResumeTicketStore(
            maxTtlMs = 60_000L,
            maxConsumedHistory = 2,
            persistHighWaterMs = { persistedWatermarks += it },
        )
        val binding = ResumeTicketBinding("host-1", "dev-1", 2uL, 3uL, 4uL)
        store.issue(ResumeTicket("t-1", binding, 1_000L, 61_000L), nowMs = 1_000L)

        assertThrows(RemoteContinuityException.ZeroRttBusinessWriteDenied::class.java) {
            store.consume("t-1", binding, newNoiseHandshakeCompleted = true, containsZeroRttBusinessWrite = true, nowMs = 2_000L)
        }
        assertEquals(2_000L, persistedWatermarks.last())

        assertThrows(RemoteContinuityException.HandshakeRequired::class.java) {
            store.consume("t-1", binding, newNoiseHandshakeCompleted = false, nowMs = 3_000L)
        }
        assertEquals(3_000L, persistedWatermarks.last())

        assertThrows(RemoteContinuityException.TicketBindingMismatch::class.java) {
            store.consume("t-1", binding.copy(permissionEpoch = 99uL), newNoiseHandshakeCompleted = true, nowMs = 4_000L)
        }
        assertEquals(4_000L, persistedWatermarks.last())

        val consumed = store.consume("t-1", binding, newNoiseHandshakeCompleted = true, nowMs = 5_000L)
        assertEquals("t-1", consumed.ticketId)
        assertThrows(RemoteContinuityException.TicketAlreadyConsumed::class.java) {
            store.consume("t-1", binding, newNoiseHandshakeCompleted = true, nowMs = 5_100L)
        }

        store.issue(ResumeTicket("t-exp", binding, 5_000L, 65_000L), nowMs = 5_200L)
        assertThrows(RemoteContinuityException.TicketExpired::class.java) {
            store.consume("t-exp", binding, newNoiseHandshakeCompleted = true, nowMs = 65_000L)
        }
        assertEquals(65_000L, persistedWatermarks.last())
        assertThrows(RemoteContinuityException.ClockRollback::class.java) {
            store.consume("t-exp", binding, newNoiseHandshakeCompleted = true, nowMs = 60_000L)
        }

        store.issue(ResumeTicket("t-2", binding, 65_000L, 125_000L), nowMs = 65_000L)
        store.consume("t-2", binding, newNoiseHandshakeCompleted = true, nowMs = 65_100L)
        store.issue(ResumeTicket("t-3", binding, 65_200L, 125_200L), nowMs = 65_200L)
        store.consume("t-3", binding, newNoiseHandshakeCompleted = true, nowMs = 65_300L)
        assertEquals(2, store.consumedCount)
    }

    @Test
    fun cursorStoreParsesStrictlyEnforcesMonotonicityAndPermissionRecheck() {
        val store = RemoteCursorStore(
            initialScope = "mobile:readonly",
            initialPermissionEpoch = 1uL,
            initialAllowedProjectIds = setOf("proj-a", "proj-b"),
        )

        val agUi = RemoteCursorStore.parseLastEventId("r:7,g:42")
        assertEquals(7uL, agUi.runSeq)
        assertEquals(42uL, agUi.globalSeq)
        assertEquals("r:7,g:42", RemoteCursorStore.formatAgUiLastEventId(7uL, 42uL))

        val computer = RemoteCursorStore.parseLastEventId("g:100")
        assertNull(computer.runSeq)
        assertEquals(100uL, computer.globalSeq)
        assertEquals("g:100", RemoteCursorStore.formatComputerLastEventId(100uL))

        val invalidSamples = listOf(
            "",
            "g:",
            "r:1,g:",
            "g:+1",
            "g:-1",
            "g:1\n",
            "g:1\u0000",
            "g:1 ",
            "g:١",
            "g:18446744073709551616",
            "r:1,r:2",
            "g:2,r:1",
            "x:1",
        )
        for (sample in invalidSamples) {
            assertThrows("expected failure for $sample", RemoteContinuityException.InvalidCursorFormat::class.java) {
                RemoteCursorStore.parseLastEventId(sample)
            }
        }

        store.saveLastEventId("stream-a", "r:3,g:10", eventPermissionEpoch = 1uL, projectId = "proj-a")
        store.saveLastEventId("stream-b", "g:20", eventPermissionEpoch = 1uL, projectId = "proj-b")
        assertNotNull(store.getCursor("stream-a"))

        assertThrows(RemoteContinuityException.PermissionEpochMismatch::class.java) {
            store.saveLastEventId("stream-a", "r:4,g:11", eventPermissionEpoch = 2uL, projectId = "proj-a")
        }
        assertThrows(RemoteContinuityException.CursorSequenceRegression::class.java) {
            store.saveLastEventId("stream-a", "r:4,g:9", eventPermissionEpoch = 1uL, projectId = "proj-a")
        }
        assertThrows(RemoteContinuityException.CursorSequenceRegression::class.java) {
            store.saveLastEventId("stream-a", "r:2,g:12", eventPermissionEpoch = 1uL, projectId = "proj-a")
        }

        store.handlePermissionChanged(
            newScope = "mobile:standard",
            newPermissionEpoch = 2uL,
            newAllowedProjectIds = setOf("proj-a"),
        )
        assertTrue(store.isPermissionRecheckRequired)
        assertThrows(RemoteContinuityException.PermissionRecheckRequired::class.java) {
            store.getCursor("stream-a")
        }
        assertThrows(RemoteContinuityException.PermissionRecheckRequired::class.java) {
            store.saveLastEventId("stream-a", "r:5,g:15", eventPermissionEpoch = 2uL, projectId = "proj-a")
        }

        store.completePermissionRecheck(verifiedPermissionEpoch = 2uL)
        assertFalse(store.isPermissionRecheckRequired)
        assertNull(store.getCursor("stream-a"))
        assertNull(store.getCursor("stream-b"))

        store.saveLastEventId("stream-a", "r:5,g:15", eventPermissionEpoch = 2uL, projectId = "proj-a")
        assertEquals(1, store.size)
        store.clearAll()
        assertEquals(0, store.size)
    }

    @Test
    fun retryPolicyAllowsOnlyReadsAndMessageSendWithNonBlankClientMessageId() {
        assertTrue(RemoteRetryPolicy.canAutoRetry(RemoteOperationKind.READ))
        assertTrue(RemoteRetryPolicy.canAutoRetry(RemoteOperationKind.MESSAGE_SEND, "msg-123"))
        assertFalse(RemoteRetryPolicy.canAutoRetry(RemoteOperationKind.MESSAGE_SEND, null))
        assertFalse(RemoteRetryPolicy.canAutoRetry(RemoteOperationKind.MESSAGE_SEND, ""))
        assertFalse(RemoteRetryPolicy.canAutoRetry(RemoteOperationKind.MESSAGE_SEND, "   "))
        assertFalse(RemoteRetryPolicy.canAutoRetry(RemoteOperationKind.MESSAGE_SEND, "msg\n1"))

        val deniedOperations = listOf(
            RemoteOperationKind.ABORT,
            RemoteOperationKind.APPROVE,
            RemoteOperationKind.AGENT_RUN,
            RemoteOperationKind.GIT_COMMIT,
            RemoteOperationKind.GIT_PUSH,
            RemoteOperationKind.DEVICE_ENROLL,
            RemoteOperationKind.DEVICE_REVOKE,
            RemoteOperationKind.SETTINGS_WRITE,
        )
        for (operation in deniedOperations) {
            assertFalse(RemoteRetryPolicy.canAutoRetry(operation, "msg-123"))
        }
    }

    @Test
    fun disabledAdapterGuardsUserAbortAndObserverStartWhileAllowingRevoke() {
        val provider = FakeNetworkPathProvider()
        var abortCalls = 0
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = false,
            pathProvider = provider,
            onUserAbort = { abortCalls += 1 },
        )

        assertFalse(adapter.observer?.start() ?: true)
        assertEquals(0, provider.registerCalls)

        assertThrows(RemoteContinuityException.Disabled::class.java) {
            adapter.disconnect(RemoteDisconnectReason.USER_ABORT, nowMs = 1_000L)
        }
        assertEquals(0, abortCalls)
        assertEquals(UserJobState.IDLE, adapter.jobState)

        val revokeOutcome = adapter.disconnect(RemoteDisconnectReason.DEVICE_REVOKED, nowMs = 1_100L)
        assertTrue(revokeOutcome.revoked)
        assertEquals(DeviceTrustState.REVOKED, adapter.trustState)
        assertTrue(adapter.pinStore.isRevoked)
        assertTrue(adapter.routeController.isRevoked)
        assertTrue(adapter.ticketStore.isRevoked)
        assertTrue(adapter.cursorStore.isRevoked)
    }

    @Test
    fun deviceRevokedTerminatesAllStoresAndAuthoritativeAdapterOperationsAndAllowsReentry() {
        val k1 = generateP256KeyPair()
        val k2 = generateP256KeyPair()
        val s1 = HostKeyCrypto.encodeP256PublicKeySec1(k1.public as ECPublicKey)
        val s2 = HostKeyCrypto.encodeP256PublicKeySec1(k2.public as ECPublicKey)
        val n1 = noiseKey(1)
        val n2 = noiseKey(40)
        val provider = FakeNetworkPathProvider()
        var nowMs = 5_000L
        var abortCalls = 0
        lateinit var adapter: RemoteContinuityAdapter
        adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pathProvider = provider,
            clockMs = { nowMs },
            initialHostId = "host-1",
            initialDeviceId = "dev-1",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
            onUserAbort = {
                abortCalls += 1
                assertEquals(UserJobState.ABORTED, adapter.jobState)
                adapter.disconnect(RemoteDisconnectReason.DEVICE_REVOKED, nowMs = nowMs + 10L)
            },
        )
        adapter.pinStore.pinInitial(HostPin("host-1", 1uL, s1, n1))
        assertTrue(adapter.start())
        val gen = adapter.cutover(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
            nowMs = nowMs,
        )
        val ticket = adapter.issueResumeTicket("t-live", nowMs = nowMs)
        adapter.cursorStore.saveCursor("stream-1", globalSeq = 5uL, runSeq = 2uL, eventPermissionEpoch = 1uL)

        adapter.disconnect(RemoteDisconnectReason.USER_ABORT, nowMs = nowMs + 1L)
        assertEquals(1, abortCalls)
        assertEquals(DeviceTrustState.REVOKED, adapter.trustState)
        assertEquals(LogicalSessionState.REVOKED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertNull(adapter.pinStore.get("host-1"))
        assertEquals(0, adapter.ticketStore.activeCount)
        assertEquals(0, adapter.cursorStore.size)

        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.pinStore.pinInitial(HostPin("host-2", 1uL, s2, n2))
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.pinStore.verifyDiscoveredHost("host-1", 1uL, s1, n1)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.ticketStore.issue(ticket, nowMs = nowMs + 20L)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.ticketStore.consume("t-live", ticket.binding, true, nowMs = nowMs + 20L)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.cursorStore.saveCursor("stream-1", globalSeq = 6uL, runSeq = 3uL, eventPermissionEpoch = 1uL)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.cursorStore.getCursor("stream-1")
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.cursorStore.completePermissionRecheck(1uL)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = nowMs + 20L)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.validateWrite(gen, txDeltaBytes = 1L, nowMs = nowMs + 20L)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.resume("t-live", RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), true, nowMs = nowMs + 20L)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.updateHostKeyEpoch(2uL)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.updateDeviceEpoch(2uL)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.updatePermissionEpoch(newPermissionEpoch = 2uL)
        }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.disconnect(RemoteDisconnectReason.USER_ABORT, nowMs = nowMs + 20L)
        }
        assertEquals(1, abortCalls)
    }

    @Test
    fun authoritativeBindingEpochsAndStickyPermissionRecheckEnforced() {
        val oldKey = generateP256KeyPair()
        val newKey = generateP256KeyPair()
        val oldSec1 = HostKeyCrypto.encodeP256PublicKeySec1(oldKey.public as ECPublicKey)
        val newSec1 = HostKeyCrypto.encodeP256PublicKeySec1(newKey.public as ECPublicKey)
        val oldNoise = noiseKey(10)
        val newNoise = noiseKey(70)
        val provider = FakeNetworkPathProvider()
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pathProvider = provider,
            initialHostId = "host-a",
            initialDeviceId = "dev-a",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialScope = "mobile:read", initialPermissionEpoch = 1uL),
        )
        adapter.pinStore.pinInitial(HostPin("host-a", 1uL, oldSec1, oldNoise))
        adapter.cursorStore.saveCursor("stream-a", globalSeq = 1uL, runSeq = 1uL, eventPermissionEpoch = 1uL)

        val spoofed = ResumeTicketBinding("host-a", "dev-a", 1uL, 1uL, 99uL)
        val badTicket = ResumeTicket("t-bad", spoofed, 1_000L, 30_000L)
        adapter.ticketStore.issue(badTicket, nowMs = 1_000L)
        assertThrows(RemoteContinuityException.TicketBindingMismatch::class.java) {
            adapter.ticketStore.consume("t-bad", spoofed, true, nowMs = 1_100L)
        }

        val goodTicket = adapter.issueResumeTicket("t-good", nowMs = 1_200L)
        assertThrows(RemoteContinuityException.LanDwellIncomplete::class.java) {
            adapter.resume(
                ticketId = goodTicket.ticketId,
                candidate = RemoteRouteCandidate(RemoteRouteKind.LAN, true, true, 1uL, 1uL, 1uL),
                newNoiseHandshakeCompleted = true,
                nowMs = 1_300L,
            )
        }
        assertEquals(2, adapter.ticketStore.activeCount)

        val relayGen = adapter.resume(
            ticketId = goodTicket.ticketId,
            candidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
            newNoiseHandshakeCompleted = true,
            nowMs = 1_400L,
        )
        assertTrue(relayGen > 0uL)
        assertEquals(LogicalSessionState.ACTIVE, adapter.sessionState)

        adapter.issueResumeTicket("t-before-rotate", nowMs = 1_500L)
        val oldTranscript = HostKeyCrypto.rotationTranscript(
            REMOTE_PROTOCOL_VERSION, "host-a", 1uL, 2uL, oldSec1, newSec1, newNoise, 1_600uL, HostKeyRotationRole.OLD_KEY,
        )
        val newTranscript = HostKeyCrypto.rotationTranscript(
            REMOTE_PROTOCOL_VERSION, "host-a", 1uL, 2uL, oldSec1, newSec1, newNoise, 1_600uL, HostKeyRotationRole.NEW_KEY,
        )
        adapter.pinStore.applyRotation(
            HostKeyRotationCertificate(
                REMOTE_PROTOCOL_VERSION,
                "host-a",
                1uL,
                2uL,
                newSec1,
                newNoise,
                1_600uL,
                signRawP256(oldKey, oldTranscript),
                signRawP256(newKey, newTranscript),
            ),
        )
        assertEquals(2uL, adapter.hostKeyEpoch)
        assertEquals(0, adapter.ticketStore.activeCount)

        adapter.issueResumeTicket("t-before-host-epoch", nowMs = 1_700L)
        adapter.updateHostKeyEpoch(3uL)
        assertEquals(0, adapter.ticketStore.activeCount)

        adapter.issueResumeTicket("t-before-device-epoch", nowMs = 1_800L)
        adapter.updateDeviceEpoch(2uL)
        assertEquals(0, adapter.ticketStore.activeCount)

        adapter.issueResumeTicket("t-before-perm", nowMs = 1_900L)
        adapter.updatePermissionEpoch(newScope = "mobile:write", newPermissionEpoch = 2uL)
        assertTrue(adapter.cursorStore.isPermissionRecheckRequired)
        assertEquals(0, adapter.ticketStore.activeCount)

        adapter.cursorStore.clearAll()
        assertTrue(adapter.cursorStore.isPermissionRecheckRequired)
        assertThrows(RemoteContinuityException.PermissionRecheckRequired::class.java) {
            adapter.validateWrite(relayGen, txDeltaBytes = 1L, nowMs = 2_000L)
        }
        assertThrows(RemoteContinuityException.PermissionRecheckRequired::class.java) {
            adapter.cursorStore.saveCursor("stream-a", globalSeq = 2uL, runSeq = 2uL, eventPermissionEpoch = 2uL)
        }

        adapter.completePermissionRecheck(2uL)
        assertFalse(adapter.cursorStore.isPermissionRecheckRequired)
        adapter.cursorStore.saveCursor("stream-a", globalSeq = 2uL, runSeq = 2uL, eventPermissionEpoch = 2uL)
    }

    @Test
    fun routeControllerPreservesRekeyWindowRejectsNegativeTimestampsAndSharesClockWithTicketStore() {
        val controller = RemoteRouteController(rekeyAfterMs = 10_000L, rekeyAfterBytes = 100L)
        val gen1 = controller.trySwitchToCandidate(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 0uL),
            nowMs = 1_000L,
        )
        controller.validateWrite(gen1, txDeltaBytes = 60L, nowMs = 2_000L)

        val gen2 = controller.trySwitchToCandidate(
            RemoteRouteCandidate(RemoteRouteKind.P2P, true, true, 0uL, 0uL, 0uL, resetsRekeyWindow = false),
            nowMs = 3_000L,
        )
        assertThrows(RemoteContinuityException.RekeyRequired::class.java) {
            controller.validateWrite(gen2, txDeltaBytes = 40L, nowMs = 4_000L)
        }
        assertNull(controller.evaluateRekey(nowMs = 4_500L))
        assertEquals(
            RemoteRekeyReason.BYTE_LIMIT_REACHED,
            controller.recordReceive(gen2, rxDeltaBytes = 100L, nowMs = 4_800L),
        )
        assertThrows(RemoteContinuityException.RekeyRequired::class.java) {
            controller.trySwitchToCandidate(
                RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 0uL, resetsRekeyWindow = false),
                nowMs = 5_000L,
            )
        }
        val gen3 = controller.trySwitchToCandidate(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 0uL, resetsRekeyWindow = true),
            nowMs = 5_000L,
        )
        controller.validateWrite(gen3, txDeltaBytes = 10L, nowMs = 6_000L)

        assertThrows(RemoteContinuityException.ClockRollback::class.java) {
            controller.trySwitchToCandidate(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 0uL), nowMs = -1L)
        }
        assertThrows(RemoteContinuityException.ClockRollback::class.java) {
            controller.validateWrite(gen3, txDeltaBytes = 1L, nowMs = Long.MIN_VALUE)
        }

        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            initialHostId = "h1",
            initialDeviceId = "d1",
            initialHighWaterMs = 50_000L,
        )
        assertEquals(50_000L, adapter.routeController.currentHighWaterMs)
        assertEquals(50_000L, adapter.ticketStore.currentHighWaterMs)
        val adapterGen = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 0uL), nowMs = 60_000L)
        adapter.validateWrite(adapterGen, txDeltaBytes = 10L, nowMs = 70_000L)
        assertThrows(RemoteContinuityException.ClockRollback::class.java) {
            adapter.issueResumeTicket("t-old", nowMs = 69_999L)
        }
    }

    @Test
    fun ticketStoreNeverEvictsUnexpiredConsumedIdsPrunesFullScanRejectsPostDatedAndPersistsInitialWatermark() {
        val persisted = mutableListOf<Long>()
        val store = ResumeTicketStore(
            maxTtlMs = 60_000L,
            maxConsumedHistory = 2,
            initialHighWaterMs = 10_000L,
            persistHighWaterMs = { persisted += it },
        )
        val binding = ResumeTicketBinding("h1", "d1", 1uL, 1uL, 1uL)

        assertThrows(RemoteContinuityException.ClockRollback::class.java) {
            store.issue(ResumeTicket("t-rollback", binding, 9_000L, 20_000L), nowMs = 9_999L)
        }
        assertEquals(10_000L, persisted.last())

        assertThrows(RemoteContinuityException.TicketExpired::class.java) {
            store.issue(ResumeTicket("t-future", binding, 12_000L, 30_000L), nowMs = 10_000L)
        }
        assertThrows(RemoteContinuityException.TicketExpired::class.java) {
            store.issue(ResumeTicket("t-long-ttl", binding, 10_000L, 70_001L), nowMs = 10_000L)
        }
        assertThrows(RemoteContinuityException.ClockRollback::class.java) {
            store.issue(ResumeTicket("t-neg", binding, -10L, 10_000L), nowMs = -1L)
        }

        store.issue(ResumeTicket("t-long", binding, 10_000L, 60_000L), nowMs = 10_000L)
        store.consume("t-long", binding, true, nowMs = 10_100L)
        store.issue(ResumeTicket("t-short", binding, 10_000L, 20_000L), nowMs = 10_200L)
        store.consume("t-short", binding, true, nowMs = 10_300L)

        store.issue(ResumeTicket("t-blocked", binding, 15_000L, 70_000L), nowMs = 15_000L)
        assertThrows(RemoteContinuityException.TicketCapacityExceeded::class.java) {
            store.consume("t-blocked", binding, true, nowMs = 15_100L)
        }
        assertEquals(15_100L, persisted.last())
        assertThrows(RemoteContinuityException.TicketAlreadyConsumed::class.java) {
            store.consume("t-long", binding, true, nowMs = 15_200L)
        }
        assertThrows(RemoteContinuityException.TicketAlreadyConsumed::class.java) {
            store.consume("t-short", binding, true, nowMs = 15_300L)
        }

        store.consume("t-blocked", binding, true, nowMs = 20_000L)
        assertEquals(2, store.consumedCount)
        assertThrows(RemoteContinuityException.TicketAlreadyConsumed::class.java) {
            store.consume("t-long", binding, true, nowMs = 20_100L)
        }
    }

    @Test
    fun dualRadioBestPathPreservesLanDwellPerNetworkIdAndRejectsVpn() {
        val provider = FakeNetworkPathProvider()
        var nowMs = 1_000L
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pathProvider = provider,
            clockMs = { nowMs },
        )
        assertTrue(adapter.start())
        val callback = provider.callbacks[0]
        val initialGen = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 0uL), nowMs = nowMs)

        callback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 10L))
        nowMs = 2_200L
        callback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.CELLULAR, true, true, 20L))
        nowMs = 3_000L
        assertEquals(2_000L, adapter.routeController.lanDwellMs(nowMs))

        callback.onPathLost(10L)
        nowMs = 3_100L
        assertEquals(0L, adapter.routeController.lanDwellMs(nowMs))

        callback.onPathLost(20L)
        nowMs = 3_200L
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            adapter.validateWrite(initialGen, txDeltaBytes = 1L, nowMs = nowMs)
        }

        val controller = RemoteRouteController(lanDwellThresholdMs = 2_000L)
        assertTrue(controller.recordNetworkPath(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 100L), 10_000L))
        assertTrue(controller.recordNetworkPath(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 101L), 11_500L))
        assertEquals(500L, controller.lanDwellMs(12_000L))
        assertThrows(RemoteContinuityException.LanDwellIncomplete::class.java) {
            controller.trySwitchToCandidate(RemoteRouteCandidate(RemoteRouteKind.LAN, true, true, 0uL, 0uL, 0uL), nowMs = 12_000L)
        }

        assertNull(
            AndroidConnectivityManagerPathProvider.classifyCapabilities(
                networkId = 1L,
                hasVpnTransport = true,
                hasNotVpnCapability = true,
                hasEthernet = false,
                hasWifi = true,
                hasCellular = false,
                isValidated = true,
            ),
        )
        assertNull(
            AndroidConnectivityManagerPathProvider.classifyCapabilities(
                networkId = 2L,
                hasVpnTransport = false,
                hasNotVpnCapability = false,
                hasEthernet = false,
                hasWifi = true,
                hasCellular = false,
                isValidated = true,
            ),
        )
        val validWifi = AndroidConnectivityManagerPathProvider.classifyCapabilities(
            networkId = 3L,
            hasVpnTransport = false,
            hasNotVpnCapability = true,
            hasEthernet = false,
            hasWifi = true,
            hasCellular = false,
            isValidated = true,
        )
        assertEquals(RemoteNetworkPathKind.WIFI, validWifi?.kind)
    }

    @Test
    fun observerSerializesStopAgainstInFlightDeliveryAndRetainsHandleOnCloseFailure() {
        val failNextClose = AtomicBoolean(true)
        val registered = mutableListOf<RemoteNetworkPathCallback>()
        val closeAttempts = mutableListOf<Int>()
        val provider = object : RemoteNetworkPathProvider {
            override fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle {
                registered += callback
                return object : RemoteNetworkObserverHandle {
                    override fun close() {
                        closeAttempts += 1
                        if (failNextClose.getAndSet(false)) {
                            throw IllegalStateException("unregister_failed")
                        }
                    }
                }
            }
        }
        val inCallback = CountDownLatch(1)
        val releaseCallback = CountDownLatch(1)
        val callbackFinished = AtomicBoolean(false)
        val events = mutableListOf<ULong>()
        lateinit var observer: EncryptedRemoteNetworkObserver
        observer = EncryptedRemoteNetworkObserver(provider) {
            events += observer.currentGeneration
            if (inCallback.count > 0) {
                inCallback.countDown()
                releaseCallback.await(5, TimeUnit.SECONDS)
                callbackFinished.set(true)
            }
        }

        assertTrue(observer.start())
        val gen1 = observer.currentGeneration
        val executor = Executors.newFixedThreadPool(2)
        try {
            val callbackFuture = executor.submit {
                registered[0].onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 1L))
            }
            assertTrue(inCallback.await(5, TimeUnit.SECONDS))
            val stopFuture = executor.submit {
                assertThrows(IllegalStateException::class.java) {
                    observer.stop()
                }
                assertTrue(callbackFinished.get())
                assertTrue(observer.currentGeneration > gen1)
            }
            Thread.sleep(50L)
            assertTrue(observer.currentGeneration == gen1)
            releaseCallback.countDown()
            callbackFuture.get(5, TimeUnit.SECONDS)
            stopFuture.get(5, TimeUnit.SECONDS)
            assertEquals(listOf(gen1), events)
            assertEquals(1, closeAttempts.size)

            observer.stop()
            assertEquals(2, closeAttempts.size)
        } finally {
            executor.shutdownNow()
        }
    }

    @Test
    fun cursorStoreRejectsDroppingRunSeqAndHostKeyCryptoRejectsPointInfinityAndOversizedCoords() {
        val store = RemoteCursorStore(initialPermissionEpoch = 1uL)
        store.saveLastEventId("stream-shape", "r:10,g:20", eventPermissionEpoch = 1uL)
        assertThrows(RemoteContinuityException.CursorSequenceRegression::class.java) {
            store.saveLastEventId("stream-shape", "g:21", eventPermissionEpoch = 1uL)
        }
        assertEquals(10uL, store.getCursor("stream-shape")?.runSeq)

        store.saveLastEventId("stream-upgrade", "g:20", eventPermissionEpoch = 1uL)
        store.saveLastEventId("stream-upgrade", "r:1,g:21", eventPermissionEpoch = 1uL)
        assertThrows(RemoteContinuityException.CursorSequenceRegression::class.java) {
            store.saveLastEventId("stream-upgrade", "g:22", eventPermissionEpoch = 1uL)
        }

        val p384Generator = KeyPairGenerator.getInstance("EC")
        p384Generator.initialize(ECGenParameterSpec("secp384r1"))
        val p384Public = p384Generator.generateKeyPair().public as ECPublicKey
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            HostKeyCrypto.encodeP256PublicKeySec1(p384Public)
        }

        val validHighBit = ByteArray(33)
        validHighBit[0] = 0.toByte()
        validHighBit[1] = 0x80.toByte()
        val dest = ByteArray(32)
        HostKeyCrypto.writeFixedUnsigned(BigInteger(1, validHighBit), dest, 0, 32)
        assertEquals(0x80.toByte(), dest[0])

        val oversizedWithLeadingZero = ByteArray(49)
        oversizedWithLeadingZero[0] = 0.toByte()
        oversizedWithLeadingZero[1] = 0x80.toByte()
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            HostKeyCrypto.writeFixedUnsigned(BigInteger(1, oversizedWithLeadingZero), dest, 0, 32)
        }

        val infinityKey = object : ECPublicKey {
            override fun getW(): ECPoint = ECPoint.POINT_INFINITY
            override fun getParams(): ECParameterSpec = generateP256KeyPair().public.let { (it as ECPublicKey).params }
            override fun getAlgorithm(): String = "EC"
            override fun getFormat(): String = "X.509"
            override fun getEncoded(): ByteArray = ByteArray(0)
        }
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            HostKeyCrypto.encodeP256PublicKeySec1(infinityKey)
        }
    }

    @Test
    fun epochAdvancesInvalidateActiveRouteAndRejectStaleCutoverAndWrites() {
        val oldKey = generateP256KeyPair()
        val newKey = generateP256KeyPair()
        val otherKey = generateP256KeyPair()
        val oldSec1 = HostKeyCrypto.encodeP256PublicKeySec1(oldKey.public as ECPublicKey)
        val newSec1 = HostKeyCrypto.encodeP256PublicKeySec1(newKey.public as ECPublicKey)
        val otherSec1 = HostKeyCrypto.encodeP256PublicKeySec1(otherKey.public as ECPublicKey)
        val oldNoise = noiseKey(11)
        val newNoise = noiseKey(51)
        val otherNoise = noiseKey(91)

        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            initialHostId = "host-e",
            initialDeviceId = "dev-e",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        adapter.pinStore.pinInitial(HostPin("host-e", 1uL, oldSec1, oldNoise))

        val gen1 = adapter.cutover(
            RemoteRouteCandidate(
                kind = RemoteRouteKind.RELAY,
                verifiedHostKeyMatchesPin = true,
                candidateAuthenticated = true,
                hostKeyEpoch = 1uL,
                deviceEpoch = 1uL,
                permissionEpoch = 1uL,
            ),
            nowMs = 1_000L,
        )
        assertEquals(RemoteSessionEpochs(1uL, 1uL, 1uL), adapter.routeController.currentActiveEpochs)
        adapter.validateWrite(gen1, txDeltaBytes = 10L, nowMs = 1_100L)

        adapter.updateHostKeyEpoch(2uL)
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertNull(adapter.routeController.currentActiveEpochs)
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            adapter.validateWrite(gen1, txDeltaBytes = 1L, nowMs = 1_200L)
        }
        assertThrows(RemoteContinuityException.HostEpochDowngrade::class.java) {
            adapter.cutover(
                RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, hostKeyEpoch = 1uL, deviceEpoch = 1uL, permissionEpoch = 1uL),
                nowMs = 1_250L,
            )
        }
        assertThrows(RemoteContinuityException.HostKeyMismatch::class.java) {
            adapter.cutover(
                RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, hostKeyEpoch = 3uL, deviceEpoch = 1uL, permissionEpoch = 1uL),
                nowMs = 1_260L,
            )
        }

        val gen2 = adapter.cutover(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, hostKeyEpoch = 2uL, deviceEpoch = 1uL, permissionEpoch = 1uL),
            nowMs = 1_300L,
        )
        adapter.validateWrite(gen2, txDeltaBytes = 1L, nowMs = 1_350L)

        adapter.updateDeviceEpoch(2uL)
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            adapter.validateWrite(gen2, txDeltaBytes = 1L, nowMs = 1_400L)
        }
        assertThrows(RemoteContinuityException.TicketBindingMismatch::class.java) {
            adapter.cutover(
                RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, hostKeyEpoch = 2uL, deviceEpoch = 1uL, permissionEpoch = 1uL),
                nowMs = 1_450L,
            )
        }

        val gen3 = adapter.cutover(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, hostKeyEpoch = 2uL, deviceEpoch = 2uL, permissionEpoch = 1uL),
            nowMs = 1_500L,
        )
        adapter.validateWrite(gen3, txDeltaBytes = 1L, nowMs = 1_550L)

        val rotatedPinAdapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            initialHostId = "host-rot",
            initialDeviceId = "dev-rot",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        rotatedPinAdapter.pinStore.pinInitial(HostPin("host-rot", 1uL, oldSec1, oldNoise))
        val rotGen1 = rotatedPinAdapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 2_000L)
        val oldTranscript = HostKeyCrypto.rotationTranscript(
            REMOTE_PROTOCOL_VERSION, "host-rot", 1uL, 2uL, oldSec1, newSec1, newNoise, 2_100uL, HostKeyRotationRole.OLD_KEY,
        )
        val newTranscript = HostKeyCrypto.rotationTranscript(
            REMOTE_PROTOCOL_VERSION, "host-rot", 1uL, 2uL, oldSec1, newSec1, newNoise, 2_100uL, HostKeyRotationRole.NEW_KEY,
        )
        rotatedPinAdapter.pinStore.applyRotation(
            HostKeyRotationCertificate(
                REMOTE_PROTOCOL_VERSION,
                "host-rot",
                1uL,
                2uL,
                newSec1,
                newNoise,
                2_100uL,
                signRawP256(oldKey, oldTranscript),
                signRawP256(newKey, newTranscript),
            ),
        )
        assertEquals(LogicalSessionState.DISCONNECTED, rotatedPinAdapter.sessionState)
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            rotatedPinAdapter.validateWrite(rotGen1, txDeltaBytes = 1L, nowMs = 2_200L)
        }
        val rotGen2 = rotatedPinAdapter.cutover(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, hostKeyEpoch = 2uL, deviceEpoch = 1uL, permissionEpoch = 1uL),
            nowMs = 2_300L,
        )
        rotatedPinAdapter.validateWrite(rotGen2, txDeltaBytes = 1L, nowMs = 2_350L)

        rotatedPinAdapter.updatePermissionEpoch(newPermissionEpoch = 2uL)
        assertEquals(LogicalSessionState.DISCONNECTED, rotatedPinAdapter.sessionState)
        assertThrows(RemoteContinuityException.PermissionRecheckRequired::class.java) {
            rotatedPinAdapter.validateWrite(rotGen2, txDeltaBytes = 1L, nowMs = 2_400L)
        }
        rotatedPinAdapter.completePermissionRecheck(2uL)
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            rotatedPinAdapter.validateWrite(rotGen2, txDeltaBytes = 1L, nowMs = 2_450L)
        }
        assertThrows(RemoteContinuityException.PermissionEpochMismatch::class.java) {
            rotatedPinAdapter.cutover(
                RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, hostKeyEpoch = 2uL, deviceEpoch = 1uL, permissionEpoch = 1uL),
                nowMs = 2_500L,
            )
        }
        val rotGen3 = rotatedPinAdapter.cutover(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, hostKeyEpoch = 2uL, deviceEpoch = 1uL, permissionEpoch = 2uL),
            nowMs = 2_550L,
        )
        rotatedPinAdapter.validateWrite(rotGen3, txDeltaBytes = 1L, nowMs = 2_600L)

        val externalPinAdapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            initialHostId = "host-ext",
            initialDeviceId = "dev-ext",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        val extGen = externalPinAdapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 3_000L)
        externalPinAdapter.pinStore.pinInitial(HostPin("host-ext", 5uL, otherSec1, otherNoise))
        assertThrows(RemoteContinuityException.HostEpochDowngrade::class.java) {
            externalPinAdapter.validateWrite(extGen, txDeltaBytes = 1L, nowMs = 3_100L)
        }
        assertEquals(LogicalSessionState.DISCONNECTED, externalPinAdapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, externalPinAdapter.socketState)
    }

    @Test
    fun storesRejectSharingAcrossMultipleAdaptersWithoutPoisoningUnattachedStores() {
        val sharedPin = HostKeyPinStore()
        val sharedRoute = RemoteRouteController()
        val sharedTicket = ResumeTicketStore()
        val sharedCursor = RemoteCursorStore(initialPermissionEpoch = 1uL)

        val adapter1 = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pinStore = sharedPin,
            routeController = sharedRoute,
            ticketStore = sharedTicket,
            cursorStore = sharedCursor,
            initialHostId = "host-1",
            initialDeviceId = "dev-1",
            initialPermissionEpoch = 1uL,
        )
        val ticket1 = adapter1.issueResumeTicket("t-owner", nowMs = 1_000L)

        val freshPin = HostKeyPinStore()
        val freshRoute = RemoteRouteController()
        val freshTicket = ResumeTicketStore()
        val freshCursor = RemoteCursorStore(initialPermissionEpoch = 1uL)

        assertThrows(IllegalStateException::class.java) {
            RemoteContinuityAdapter(isEncryptedRemoteEnabled = true, pinStore = sharedPin, routeController = freshRoute, ticketStore = freshTicket, cursorStore = freshCursor)
        }
        assertThrows(IllegalStateException::class.java) {
            RemoteContinuityAdapter(isEncryptedRemoteEnabled = true, pinStore = freshPin, routeController = sharedRoute, ticketStore = freshTicket, cursorStore = freshCursor)
        }
        assertThrows(IllegalStateException::class.java) {
            RemoteContinuityAdapter(isEncryptedRemoteEnabled = true, pinStore = freshPin, routeController = freshRoute, ticketStore = sharedTicket, cursorStore = freshCursor)
        }
        assertThrows(IllegalStateException::class.java) {
            RemoteContinuityAdapter(isEncryptedRemoteEnabled = true, pinStore = freshPin, routeController = freshRoute, ticketStore = freshTicket, cursorStore = sharedCursor)
        }

        val adapter2 = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pinStore = freshPin,
            routeController = freshRoute,
            ticketStore = freshTicket,
            cursorStore = freshCursor,
            initialHostId = "host-2",
            initialDeviceId = "dev-2",
            initialPermissionEpoch = 1uL,
        )
        assertEquals("host-2", adapter2.currentBinding().hostId)
        assertEquals("host-1", adapter1.currentBinding().hostId)
        val consumed = adapter1.resume(ticket1.ticketId, RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 1uL), true, nowMs = 1_100L)
        assertTrue(consumed > 0uL)
        val revisionBeforeLoss = adapter1.currentDisconnectRevision
        adapter1.routeController.handleTransportLost(nowMs = 1_200L)
        assertEquals(LogicalSessionState.DISCONNECTED, adapter1.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter1.socketState)
        assertEquals(revisionBeforeLoss + 1L, adapter1.currentDisconnectRevision)
    }

    @Test
    fun adapterSyncsInitialPermissionEpochWithCursorStoreAndRejectsDowngrades() {
        val syncedCursor = RemoteCursorStore(initialPermissionEpoch = 0uL)
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            cursorStore = syncedCursor,
            initialHostId = "host-p",
            initialDeviceId = "dev-p",
            initialPermissionEpoch = 7uL,
        )
        assertEquals(7uL, adapter.permissionEpoch)
        assertEquals(7uL, adapter.cursorStore.permissionEpoch)
        assertFalse(adapter.cursorStore.isPermissionRecheckRequired)
        adapter.cursorStore.saveCursor("s1", globalSeq = 1uL, eventPermissionEpoch = 7uL)

        assertThrows(RemoteContinuityException.PermissionEpochMismatch::class.java) {
            adapter.updatePermissionEpoch(newPermissionEpoch = 7uL)
        }
        assertThrows(RemoteContinuityException.PermissionEpochMismatch::class.java) {
            adapter.updatePermissionEpoch(newPermissionEpoch = 1uL)
        }
        assertEquals(7uL, adapter.permissionEpoch)
        assertEquals(7uL, adapter.cursorStore.permissionEpoch)

        val higherCursor = RemoteCursorStore(initialPermissionEpoch = 7uL)
        val unusedPin = HostKeyPinStore()
        assertThrows(RemoteContinuityException.PermissionEpochMismatch::class.java) {
            RemoteContinuityAdapter(
                isEncryptedRemoteEnabled = true,
                pinStore = unusedPin,
                cursorStore = higherCursor,
                initialPermissionEpoch = 1uL,
            )
        }
        val validReuse = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pinStore = unusedPin,
            cursorStore = higherCursor,
            initialPermissionEpoch = 7uL,
        )
        assertEquals(7uL, validReuse.permissionEpoch)

        val staleCursor = RemoteCursorStore(initialPermissionEpoch = 1uL)
        staleCursor.saveCursor("old-stream", globalSeq = 10uL, eventPermissionEpoch = 1uL)
        val upgradedAdapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            cursorStore = staleCursor,
            initialPermissionEpoch = 7uL,
        )
        assertEquals(7uL, upgradedAdapter.cursorStore.permissionEpoch)
        assertTrue(upgradedAdapter.cursorStore.isPermissionRecheckRequired)
        assertEquals(0, upgradedAdapter.cursorStore.size)
    }

    @Test
    fun observerRetainsFailedHandlesAcrossStopStartAndMidStartCancellation() {
        val failClose = AtomicBoolean(true)
        var registerCount = 0
        val closeCounts = mutableListOf<Int>()
        val provider = object : RemoteNetworkPathProvider {
            override fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle {
                val index = registerCount
                registerCount += 1
                closeCounts += 0
                return object : RemoteNetworkObserverHandle {
                    override fun close() {
                        closeCounts[index] += 1
                        if (failClose.get()) {
                            throw IllegalStateException("unregister_failed_$index")
                        }
                    }
                }
            }
        }
        val observer = EncryptedRemoteNetworkObserver(provider) {}
        assertTrue(observer.start())
        assertEquals(1, registerCount)
        assertThrows(IllegalStateException::class.java) {
            observer.stop()
        }
        assertEquals(1, closeCounts[0])

        assertFalse(observer.start())
        assertEquals(1, registerCount)
        assertEquals(2, closeCounts[0])

        failClose.set(false)
        assertTrue(observer.start())
        assertEquals(2, registerCount)
        assertEquals(3, closeCounts[0])
        observer.stop()
        assertEquals(1, closeCounts[1])

        val inRegister = CountDownLatch(1)
        val releaseRegister = CountDownLatch(1)
        val failMidStartClose = AtomicBoolean(true)
        var midStartRegisters = 0
        val midStartCloses = mutableListOf<Int>()
        val racingProvider = object : RemoteNetworkPathProvider {
            override fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle {
                val index = midStartRegisters
                midStartRegisters += 1
                midStartCloses += 0
                if (index == 0) {
                    inRegister.countDown()
                    releaseRegister.await(5, TimeUnit.SECONDS)
                }
                return object : RemoteNetworkObserverHandle {
                    override fun close() {
                        midStartCloses[index] += 1
                        if (index == 0 && failMidStartClose.get()) {
                            throw IllegalStateException("mid_start_unregister_failed")
                        }
                    }
                }
            }
        }
        val racingObserver = EncryptedRemoteNetworkObserver(racingProvider) {}
        val executor = Executors.newFixedThreadPool(2)
        try {
            val startFuture = executor.submit<Throwable?> {
                try {
                    racingObserver.start()
                    null
                } catch (t: Throwable) {
                    t
                }
            }
            assertTrue(inRegister.await(5, TimeUnit.SECONDS))
            racingObserver.stop()
            releaseRegister.countDown()
            val startError = startFuture.get(5, TimeUnit.SECONDS)
            assertTrue(startError is IllegalStateException)
            assertEquals(1, midStartRegisters)
            assertEquals(1, midStartCloses[0])

            assertFalse(racingObserver.start())
            assertEquals(1, midStartRegisters)
            assertEquals(2, midStartCloses[0])

            failMidStartClose.set(false)
            racingObserver.stop()
            assertEquals(3, midStartCloses[0])

            assertTrue(racingObserver.start())
            assertEquals(2, midStartRegisters)
            racingObserver.close()
            assertEquals(1, midStartCloses[1])
        } finally {
            executor.shutdownNow()
        }
    }

    @Test
    fun persistFailureLeavesTicketUnconsumedAndSessionInactiveInConsumeAndResume() {
        val failPersist = AtomicBoolean(false)
        val persisted = mutableListOf<Long>()
        val standaloneStore = ResumeTicketStore(
            persistHighWaterMs = { watermark ->
                if (failPersist.get()) {
                    throw IllegalStateException("disk_full")
                }
                persisted += watermark
            },
        )
        val binding = ResumeTicketBinding("h-p", "d-p", 1uL, 1uL, 1uL)
        standaloneStore.issue(ResumeTicket("t-durable", binding, 1_000L, 61_000L), nowMs = 1_000L)

        failPersist.set(true)
        assertThrows(IllegalStateException::class.java) {
            standaloneStore.consume("t-durable", binding, newNoiseHandshakeCompleted = true, nowMs = 2_000L)
        }
        assertEquals(1, standaloneStore.activeCount)
        assertEquals(0, standaloneStore.consumedCount)
        assertEquals(1_000L, persisted.last())

        failPersist.set(false)
        val consumed = standaloneStore.consume("t-durable", binding, newNoiseHandshakeCompleted = true, nowMs = 2_000L)
        assertEquals("t-durable", consumed.ticketId)
        assertEquals(0, standaloneStore.activeCount)
        assertEquals(1, standaloneStore.consumedCount)
        assertEquals(2_000L, persisted.last())

        val adapterFailPersist = AtomicBoolean(false)
        val adapterPersisted = mutableListOf<Long>()
        val probeExecutor = Executors.newSingleThreadExecutor()
        try {
            lateinit var adapter: RemoteContinuityAdapter
            val adapterTicketStore = ResumeTicketStore(
                persistHighWaterMs = { watermark ->
                    if (adapterFailPersist.get()) {
                        val stateFromOtherThread = probeExecutor.submit<LogicalSessionState> {
                            adapter.sessionState
                        }.get(5, TimeUnit.SECONDS)
                        assertEquals(LogicalSessionState.DISCONNECTED, stateFromOtherThread)
                        throw IllegalStateException("persist_failed")
                    }
                    adapterPersisted += watermark
                },
            )
            adapter = RemoteContinuityAdapter(
                isEncryptedRemoteEnabled = true,
                ticketStore = adapterTicketStore,
                initialHostId = "h-r",
                initialDeviceId = "d-r",
                initialHostKeyEpoch = 1uL,
                initialDeviceEpoch = 1uL,
                initialPermissionEpoch = 1uL,
                cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
            )
            val ticket = adapter.issueResumeTicket("t-resume-durable", nowMs = 5_000L)
            adapterFailPersist.set(true)
            assertThrows(IllegalStateException::class.java) {
                adapter.resume(
                    ticketId = ticket.ticketId,
                    candidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
                    newNoiseHandshakeCompleted = true,
                    nowMs = 6_000L,
                )
            }
            assertEquals(1, adapter.ticketStore.activeCount)
            assertEquals(0, adapter.ticketStore.consumedCount)
            assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
            assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
            assertEquals(0uL, adapter.routeController.currentGeneration)
            assertEquals(5_000L, adapterPersisted.last())

            adapterFailPersist.set(false)
            val gen = adapter.resume(
                ticketId = ticket.ticketId,
                candidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
                newNoiseHandshakeCompleted = true,
                nowMs = 6_000L,
            )
            assertTrue(gen > 0uL)
            assertEquals(0, adapter.ticketStore.activeCount)
            assertEquals(1, adapter.ticketStore.consumedCount)
            assertEquals(LogicalSessionState.ACTIVE, adapter.sessionState)
            assertEquals(PhysicalSocketState.CONNECTED, adapter.socketState)
            assertEquals(6_000L, adapterPersisted.last())
        } finally {
            probeExecutor.shutdownNow()
        }
    }

    @Test
    fun issueResumeTicketHandlesNegativeAndOverflowAndClockAdvancesPersistOnPathAndTransportLost() {
        val persisted = mutableListOf<Long>()
        val probeExecutor = Executors.newSingleThreadExecutor()
        try {
            val provider = FakeNetworkPathProvider()
            var nowMs = 1_000L
            lateinit var adapter: RemoteContinuityAdapter
            val ticketStore = ResumeTicketStore(
                persistHighWaterMs = { watermark ->
                    val currentState = probeExecutor.submit<DeviceTrustState> {
                        adapter.trustState
                    }.get(5, TimeUnit.SECONDS)
                    assertEquals(DeviceTrustState.PINNED, currentState)
                    persisted += watermark
                },
            )
            adapter = RemoteContinuityAdapter(
                isEncryptedRemoteEnabled = true,
                ticketStore = ticketStore,
                pathProvider = provider,
                clockMs = { nowMs },
                initialHostId = "h-clk",
                initialDeviceId = "d-clk",
                initialHostKeyEpoch = 1uL,
                initialDeviceEpoch = 1uL,
                initialPermissionEpoch = 1uL,
                cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
            )
            assertTrue(adapter.start())
            val callback = provider.callbacks[0]

            nowMs = 4_000L
            callback.onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 1L))
            assertEquals(4_000L, adapter.currentHighWaterMs)
            assertEquals(4_000L, persisted.last())

            adapter.disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = 7_500L)
            assertEquals(7_500L, adapter.currentHighWaterMs)
            assertEquals(7_500L, persisted.last())

            assertThrows(RemoteContinuityException.ClockRollback::class.java) {
                adapter.issueResumeTicket("t-neg", nowMs = -5L)
            }
            assertEquals(7_500L, persisted.last())

            assertThrows(RemoteContinuityException.TicketExpired::class.java) {
                adapter.issueResumeTicket("t-overflow", ttlMs = 60_000L, nowMs = Long.MAX_VALUE)
            }
            assertEquals(Long.MAX_VALUE, adapter.currentHighWaterMs)
            assertEquals(Long.MAX_VALUE, persisted.last())
        } finally {
            probeExecutor.shutdownNow()
        }
    }

    @Test
    fun resumeAndCutoverUnconditionallyRejectStaleCandidateEpochs() {
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            initialHostId = "host-stale",
            initialDeviceId = "dev-stale",
            initialHostKeyEpoch = 2uL,
            initialDeviceEpoch = 3uL,
            initialPermissionEpoch = 4uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 4uL),
        )
        val ticket = adapter.issueResumeTicket("t-stale-epoch", nowMs = 1_000L)

        assertThrows(RemoteContinuityException.HostEpochDowngrade::class.java) {
            adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 3uL, 4uL), nowMs = 1_050L)
        }
        assertThrows(RemoteContinuityException.HostKeyMismatch::class.java) {
            adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 3uL, 3uL, 4uL), nowMs = 1_060L)
        }
        assertThrows(RemoteContinuityException.TicketBindingMismatch::class.java) {
            adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 2uL, 2uL, 4uL), nowMs = 1_070L)
        }
        assertThrows(RemoteContinuityException.PermissionEpochMismatch::class.java) {
            adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 2uL, 3uL, 3uL), nowMs = 1_080L)
        }

        assertThrows(RemoteContinuityException.HostEpochDowngrade::class.java) {
            adapter.resume(ticket.ticketId, RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 3uL, 4uL), true, nowMs = 1_100L)
        }
        assertThrows(RemoteContinuityException.TicketBindingMismatch::class.java) {
            adapter.resume(ticket.ticketId, RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 2uL, 2uL, 4uL), true, nowMs = 1_110L)
        }
        assertThrows(RemoteContinuityException.PermissionEpochMismatch::class.java) {
            adapter.resume(ticket.ticketId, RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 2uL, 3uL, 3uL), true, nowMs = 1_120L)
        }
        assertEquals(1, adapter.ticketStore.activeCount)
        assertEquals(0, adapter.ticketStore.consumedCount)
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)

        val gen = adapter.resume(ticket.ticketId, RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 2uL, 3uL, 4uL), true, nowMs = 1_200L)
        assertTrue(gen > 0uL)
        assertEquals(LogicalSessionState.ACTIVE, adapter.sessionState)
    }

    @Test
    fun consumeAndResumeFailClosedWhenTicketIsRevokedAndReissuedWithSameIdDuringPersist() {
        val binding = ResumeTicketBinding("h-reissue", "d-reissue", 1uL, 1uL, 1uL)
        val sameTicket = ResumeTicket("t-same", binding, 1_000L, 61_000L)
        val triggerStoreReissue = AtomicBoolean(false)
        lateinit var standaloneStore: ResumeTicketStore
        standaloneStore = ResumeTicketStore(
            persistHighWaterMs = { watermark ->
                if (triggerStoreReissue.getAndSet(false) && watermark == 2_000L) {
                    standaloneStore.revokeActiveTickets()
                    standaloneStore.issue(sameTicket, nowMs = 2_000L)
                }
            },
        )
        standaloneStore.issue(sameTicket, nowMs = 1_000L)
        triggerStoreReissue.set(true)
        assertThrows(RemoteContinuityException.TicketNotFound::class.java) {
            standaloneStore.consume("t-same", binding, newNoiseHandshakeCompleted = true, nowMs = 2_000L)
        }
        assertEquals(1, standaloneStore.activeCount)
        assertEquals(0, standaloneStore.consumedCount)
        val reissuedConsumed = standaloneStore.consume("t-same", binding, newNoiseHandshakeCompleted = true, nowMs = 2_100L)
        assertEquals("t-same", reissuedConsumed.ticketId)
        assertEquals(0, standaloneStore.activeCount)
        assertEquals(1, standaloneStore.consumedCount)

        val triggerAdapterReissue = AtomicBoolean(false)
        lateinit var adapter: RemoteContinuityAdapter
        val adapterStore = ResumeTicketStore(
            persistHighWaterMs = { watermark ->
                if (triggerAdapterReissue.getAndSet(false) && watermark == 6_000L) {
                    adapter.ticketStore.revokeActiveTickets()
                    adapter.ticketStore.issue(
                        ResumeTicket("t-adapter-same", binding, 5_000L, 65_000L),
                        nowMs = 6_000L,
                    )
                }
            },
        )
        adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            ticketStore = adapterStore,
            initialHostId = "h-reissue",
            initialDeviceId = "d-reissue",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        adapter.issueResumeTicket("t-adapter-same", nowMs = 5_000L)
        triggerAdapterReissue.set(true)
        assertThrows(RemoteContinuityException.TicketNotFound::class.java) {
            adapter.resume(
                ticketId = "t-adapter-same",
                candidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
                newNoiseHandshakeCompleted = true,
                nowMs = 6_000L,
            )
        }
        assertEquals(1, adapter.ticketStore.activeCount)
        assertEquals(0, adapter.ticketStore.consumedCount)
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertEquals(0uL, adapter.routeController.currentGeneration)

        val gen = adapter.resume(
            ticketId = "t-adapter-same",
            candidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
            newNoiseHandshakeCompleted = true,
            nowMs = 6_100L,
        )
        assertTrue(gen > 0uL)
        assertEquals(0, adapter.ticketStore.activeCount)
        assertEquals(1, adapter.ticketStore.consumedCount)
        assertEquals(LogicalSessionState.ACTIVE, adapter.sessionState)
        assertEquals(PhysicalSocketState.CONNECTED, adapter.socketState)
    }

    @Test
    fun resumeFailsClosedWhenTransportLostOccursDuringPersistHighWater() {
        val triggerDisconnect = AtomicBoolean(false)
        lateinit var adapter: RemoteContinuityAdapter
        val ticketStore = ResumeTicketStore(
            persistHighWaterMs = { watermark ->
                if (triggerDisconnect.getAndSet(false) && watermark == 6_000L) {
                    adapter.disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = 6_000L)
                }
            },
        )
        adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            ticketStore = ticketStore,
            initialHostId = "h-disc",
            initialDeviceId = "d-disc",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        val ticket = adapter.issueResumeTicket("t-disc", nowMs = 5_000L)
        triggerDisconnect.set(true)
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            adapter.resume(
                ticketId = ticket.ticketId,
                candidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
                newNoiseHandshakeCompleted = true,
                nowMs = 6_000L,
            )
        }
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertEquals(0uL, adapter.routeController.currentGeneration)
        assertEquals(1, adapter.ticketStore.activeCount)
        assertEquals(0, adapter.ticketStore.consumedCount)

        val gen = adapter.resume(
            ticketId = ticket.ticketId,
            candidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
            newNoiseHandshakeCompleted = true,
            nowMs = 6_100L,
        )
        assertTrue(gen > 0uL)
        assertEquals(LogicalSessionState.ACTIVE, adapter.sessionState)
        assertEquals(PhysicalSocketState.CONNECTED, adapter.socketState)
        assertEquals(0, adapter.ticketStore.activeCount)
        assertEquals(1, adapter.ticketStore.consumedCount)
    }

    @Test
    fun attachedRouteControllerBlocksDirectSwitchSyncsTransportLostAndRejectsDesyncedEpochs() {
        val disabledAdapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = false,
            initialHostId = "h-guard",
            initialDeviceId = "d-guard",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        assertThrows(IllegalStateException::class.java) {
            disabledAdapter.routeController.trySwitchToCandidate(
                RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
                nowMs = 1_000L,
            )
        }
        assertEquals(0uL, disabledAdapter.routeController.currentGeneration)
        assertEquals(LogicalSessionState.DISCONNECTED, disabledAdapter.sessionState)

        val persisted = mutableListOf<Long>()
        val triggerDirectLost = AtomicBoolean(false)
        lateinit var adapter: RemoteContinuityAdapter
        val ticketStore = ResumeTicketStore(
            persistHighWaterMs = { watermark ->
                if (triggerDirectLost.getAndSet(false) && watermark == 3_000L) {
                    adapter.routeController.handleTransportLost(3_000L)
                }
                persisted += watermark
            },
        )
        adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            ticketStore = ticketStore,
            initialHostId = "h-guard",
            initialDeviceId = "d-guard",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        val gen1 = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 1_000L)
        assertThrows(IllegalStateException::class.java) {
            adapter.routeController.trySwitchToCandidate(
                RemoteRouteCandidate(RemoteRouteKind.P2P, true, true, 9uL, 9uL, 9uL),
                nowMs = 1_100L,
            )
        }
        assertEquals(gen1, adapter.routeController.currentGeneration)
        assertEquals(RemoteSessionEpochs(1uL, 1uL, 1uL), adapter.routeController.currentActiveEpochs)

        adapter.routeController.handleTransportLost(2_000L)
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertNull(adapter.routeController.currentActiveEpochs)
        assertEquals(2_000L, persisted.last())

        val ticket = adapter.issueResumeTicket("t-direct-lost", nowMs = 2_500L)
        triggerDirectLost.set(true)
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            adapter.resume(
                ticketId = ticket.ticketId,
                candidate = RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
                newNoiseHandshakeCompleted = true,
                nowMs = 3_000L,
            )
        }
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(1, adapter.ticketStore.activeCount)

        val gen2 = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 4_000L)
        assertTrue(gen2 > gen1)
        val nullEpochGen = adapter.routeController.commitSwitchLocked(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
            nowMs = 4_100L,
            epochs = null,
        )
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            adapter.validateWrite(nullEpochGen, txDeltaBytes = 1L, nowMs = 4_200L)
        }
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)

        adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 4_300L)
        val mismatchEpochGen = adapter.routeController.commitSwitchLocked(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
            nowMs = 4_400L,
            epochs = RemoteSessionEpochs(1uL, 9uL, 1uL),
        )
        assertThrows(RemoteContinuityException.TicketBindingMismatch::class.java) {
            adapter.validateWrite(mismatchEpochGen, txDeltaBytes = 1L, nowMs = 4_500L)
        }
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
    }

    @Test
    fun validateWriteRechecksStateAfterPersistAndDoesNotCreditBytesOnFailure() {
        val otherKey = generateP256KeyPair()
        val otherSec1 = HostKeyCrypto.encodeP256PublicKeySec1(otherKey.public as ECPublicKey)
        val otherNoise = noiseKey(77)

        val failPersist = AtomicBoolean(false)
        val hook = java.util.concurrent.atomic.AtomicReference<(() -> Unit)?>(null)
        lateinit var adapter: RemoteContinuityAdapter
        val ticketStore = ResumeTicketStore(
            persistHighWaterMs = {
                hook.getAndSet(null)?.invoke()
                if (failPersist.get()) {
                    throw IllegalStateException("write_persist_failed")
                }
            },
        )
        adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            routeController = RemoteRouteController(rekeyAfterMs = 10_000L, rekeyAfterBytes = 100L),
            ticketStore = ticketStore,
            initialHostId = "h-vw",
            initialDeviceId = "d-vw",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        val gen = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 1_000L)

        failPersist.set(true)
        assertThrows(IllegalStateException::class.java) {
            adapter.validateWrite(gen, txDeltaBytes = 60L, nowMs = 1_100L)
        }
        failPersist.set(false)
        adapter.validateWrite(gen, txDeltaBytes = 60L, nowMs = 1_200L)

        hook.set { adapter.disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = 1_300L) }
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            adapter.validateWrite(gen, txDeltaBytes = 10L, nowMs = 1_300L)
        }
        assertNull(hook.get())

        val gen2 = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL, resetsRekeyWindow = true), nowMs = 2_000L)
        hook.set { adapter.routeController.recordNetworkPath(RemoteNetworkPath(RemoteNetworkPathKind.CELLULAR, true, true, 9L), 12_000L) }
        assertThrows(RemoteContinuityException.RekeyRequired::class.java) {
            adapter.validateWrite(gen2, txDeltaBytes = 10L, nowMs = 2_100L)
        }
        assertNull(hook.get())

        val gen3 = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL, resetsRekeyWindow = true), nowMs = 13_000L)
        hook.set { adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 13_100L) }
        assertThrows(RemoteContinuityException.StaleGeneration::class.java) {
            adapter.validateWrite(gen3, txDeltaBytes = 10L, nowMs = 13_050L)
        }
        assertNull(hook.get())
        val gen4 = adapter.routeController.currentGeneration
        hook.set { adapter.pinStore.pinInitial(HostPin("h-vw", 5uL, otherSec1, otherNoise)) }
        assertThrows(RemoteContinuityException.HostEpochDowngrade::class.java) {
            adapter.validateWrite(gen4, txDeltaBytes = 10L, nowMs = 13_200L)
        }
        assertNull(hook.get())
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)

        val gen5 = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 5uL, 1uL, 1uL, resetsRekeyWindow = true), nowMs = 14_000L)
        hook.set { adapter.updatePermissionEpoch(newPermissionEpoch = 2uL) }
        assertThrows(RemoteContinuityException.PermissionRecheckRequired::class.java) {
            adapter.validateWrite(gen5, txDeltaBytes = 10L, nowMs = 14_100L)
        }
        assertNull(hook.get())
        adapter.completePermissionRecheck(2uL)

        val gen6 = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 5uL, 1uL, 2uL, resetsRekeyWindow = true), nowMs = 15_000L)
        hook.set { adapter.disconnect(RemoteDisconnectReason.DEVICE_REVOKED, nowMs = 15_100L) }
        assertThrows(RemoteContinuityException.DeviceRevoked::class.java) {
            adapter.validateWrite(gen6, txDeltaBytes = 10L, nowMs = 15_100L)
        }
        assertNull(hook.get())
    }

    @Test
    fun persistFailureOrDisconnectLeavesNoZombieTicketOrActiveSessionInIssueAndCutover() {
        val failStandalone = AtomicBoolean(true)
        val standaloneStore = ResumeTicketStore(
            persistHighWaterMs = {
                if (failStandalone.get()) {
                    throw IllegalStateException("disk_full")
                }
            },
        )
        val binding = ResumeTicketBinding("h-ic", "d-ic", 1uL, 1uL, 1uL)
        assertThrows(IllegalStateException::class.java) {
            standaloneStore.issue(ResumeTicket("t-standalone-fail", binding, 1_000L, 61_000L), nowMs = 1_000L)
        }
        assertEquals(0, standaloneStore.activeCount)
        failStandalone.set(false)
        standaloneStore.issue(ResumeTicket("t-standalone-fail", binding, 1_000L, 61_000L), nowMs = 1_000L)
        assertEquals(1, standaloneStore.activeCount)

        val failAdapter = AtomicBoolean(false)
        val hook = java.util.concurrent.atomic.AtomicReference<(() -> Unit)?>(null)
        val probeExecutor = Executors.newSingleThreadExecutor()
        try {
            lateinit var adapter: RemoteContinuityAdapter
            val adapterTicketStore = ResumeTicketStore(
                persistHighWaterMs = {
                    hook.getAndSet(null)?.invoke()
                    if (failAdapter.get()) {
                        val observedState = probeExecutor.submit<LogicalSessionState> {
                            adapter.sessionState
                        }.get(5, TimeUnit.SECONDS)
                        assertEquals(LogicalSessionState.DISCONNECTED, observedState)
                        throw IllegalStateException("adapter_disk_full")
                    }
                },
            )
            adapter = RemoteContinuityAdapter(
                isEncryptedRemoteEnabled = true,
                ticketStore = adapterTicketStore,
                initialHostId = "h-ic",
                initialDeviceId = "d-ic",
                initialHostKeyEpoch = 1uL,
                initialDeviceEpoch = 1uL,
                initialPermissionEpoch = 1uL,
                cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
            )

            failAdapter.set(true)
            assertThrows(IllegalStateException::class.java) {
                adapter.issueResumeTicket("t-zombie", nowMs = 2_000L)
            }
            assertEquals(0, adapter.ticketStore.activeCount)
            assertThrows(IllegalStateException::class.java) {
                adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 2_100L)
            }
            assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
            assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
            assertEquals(0uL, adapter.routeController.currentGeneration)

            failAdapter.set(false)
            hook.set { adapter.disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = 2_200L) }
            assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
                adapter.issueResumeTicket("t-zombie", nowMs = 2_200L)
            }
            assertEquals(0, adapter.ticketStore.activeCount)

            hook.set { adapter.disconnect(RemoteDisconnectReason.TRANSPORT_LOST, nowMs = 2_300L) }
            assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
                adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 2_300L)
            }
            assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
            assertEquals(0uL, adapter.routeController.currentGeneration)

            val issued = adapter.issueResumeTicket("t-zombie", nowMs = 2_400L)
            assertEquals("t-zombie", issued.ticketId)
            assertEquals(1, adapter.ticketStore.activeCount)
            val gen = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 2_500L)
            assertTrue(gen > 0uL)
            assertEquals(LogicalSessionState.ACTIVE, adapter.sessionState)
        } finally {
            probeExecutor.shutdownNow()
        }
    }

    @Test
    fun ticketStoreClearAllPreservesUnexpiredConsumedHistoryAndPrunesExpiredEntries() {
        val store = ResumeTicketStore(maxTtlMs = 60_000L, maxConsumedHistory = 4)
        val binding = ResumeTicketBinding("h-clr", "d-clr", 1uL, 1uL, 1uL)

        store.issue(ResumeTicket("t-exp", binding, 1_000L, 5_000L), nowMs = 1_000L)
        store.consume("t-exp", binding, newNoiseHandshakeCompleted = true, nowMs = 1_100L)
        store.issue(ResumeTicket("t-live", binding, 1_000L, 60_000L), nowMs = 1_200L)
        store.consume("t-live", binding, newNoiseHandshakeCompleted = true, nowMs = 1_300L)
        store.issue(ResumeTicket("t-active", binding, 10_000L, 65_000L), nowMs = 10_000L)

        store.clearAll()
        assertEquals(0, store.activeCount)
        assertEquals(1, store.consumedCount)
        assertThrows(RemoteContinuityException.TicketAlreadyConsumed::class.java) {
            store.issue(ResumeTicket("t-live", binding, 10_000L, 60_000L), nowMs = 10_100L)
        }
        assertThrows(RemoteContinuityException.TicketAlreadyConsumed::class.java) {
            store.consume("t-live", binding, newNoiseHandshakeCompleted = true, nowMs = 10_200L)
        }
    }

    @Test
    fun observerStopResetsLanDwellEvenWhenHandleCloseFails() {
        val failNextClose = AtomicBoolean(false)
        val callbacks = mutableListOf<RemoteNetworkPathCallback>()
        val provider = object : RemoteNetworkPathProvider {
            override fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle {
                callbacks += callback
                return object : RemoteNetworkObserverHandle {
                    override fun close() {
                        if (failNextClose.getAndSet(false)) {
                            throw IllegalStateException("close_failed")
                        }
                    }
                }
            }
        }
        var nowMs = 1_000L
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pathProvider = provider,
            clockMs = { nowMs },
        )
        assertTrue(adapter.start())
        callbacks[0].onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 1L))
        nowMs = 3_500L
        assertEquals(2_500L, adapter.routeController.lanDwellMs(nowMs))

        adapter.stop()
        assertEquals(0L, adapter.routeController.lanDwellMs(nowMs))
        assertTrue(adapter.start())
        assertThrows(RemoteContinuityException.LanDwellIncomplete::class.java) {
            adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.LAN, true, true, 0uL, 0uL, 0uL), nowMs = nowMs)
        }

        callbacks[1].onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 2L))
        nowMs = 6_000L
        assertEquals(2_500L, adapter.routeController.lanDwellMs(nowMs))
        failNextClose.set(true)
        assertThrows(IllegalStateException::class.java) {
            adapter.observer?.stop()
        }
        assertEquals(0L, adapter.routeController.lanDwellMs(nowMs))
    }

    @Test
    fun encodeP256PublicKeySec1ValidatesCurveParamsAndOnCurvePoint() {
        val validKey = generateP256KeyPair().public as ECPublicKey
        val p256Params = validKey.params
        val alteredParams = ECParameterSpec(
            p256Params.curve,
            p256Params.generator,
            p256Params.order,
            p256Params.cofactor + 1,
        )
        val wrongParamsKey = object : ECPublicKey {
            override fun getW(): ECPoint = validKey.w
            override fun getParams(): ECParameterSpec = alteredParams
            override fun getAlgorithm(): String = "EC"
            override fun getFormat(): String = "X.509"
            override fun getEncoded(): ByteArray = ByteArray(0)
        }
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            HostKeyCrypto.encodeP256PublicKeySec1(wrongParamsKey)
        }

        val offCurveKey = object : ECPublicKey {
            override fun getW(): ECPoint = ECPoint(BigInteger.ONE, BigInteger.valueOf(2L))
            override fun getParams(): ECParameterSpec = p256Params
            override fun getAlgorithm(): String = "EC"
            override fun getFormat(): String = "X.509"
            override fun getEncoded(): ByteArray = ByteArray(0)
        }
        assertThrows(RemoteContinuityException.InvalidKey::class.java) {
            HostKeyCrypto.encodeP256PublicKeySec1(offCurveKey)
        }
    }

    @Test
    fun recordReceiveEnforcesLiveAuthoritativeEpochsAndRouteControllerEpochSync() {
        val otherKey = generateP256KeyPair()
        val otherSec1 = HostKeyCrypto.encodeP256PublicKeySec1(otherKey.public as ECPublicKey)
        val otherNoise = noiseKey(88)
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            initialHostId = "h-rx",
            initialDeviceId = "d-rx",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        val gen = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 1_000L)
        assertNull(adapter.recordReceive(gen, rxDeltaBytes = 128L, nowMs = 1_100L))

        val nullEpochGen = adapter.routeController.commitSwitchLocked(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
            nowMs = 1_200L,
            epochs = null,
        )
        assertThrows(RemoteContinuityException.RouteUnavailable::class.java) {
            adapter.recordReceive(nullEpochGen, rxDeltaBytes = 16L, nowMs = 1_300L)
        }
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)

        val gen2 = adapter.cutover(RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL), nowMs = 1_400L)
        adapter.pinStore.pinInitial(HostPin("h-rx", 4uL, otherSec1, otherNoise))
        assertThrows(RemoteContinuityException.HostEpochDowngrade::class.java) {
            adapter.recordReceive(gen2, rxDeltaBytes = 16L, nowMs = 1_500L)
        }
        assertEquals(LogicalSessionState.DISCONNECTED, adapter.sessionState)
        assertEquals(PhysicalSocketState.DOWN, adapter.socketState)
        assertNull(adapter.routeController.currentActiveEpochs)
    }

    @Test
    fun validateWritePostPersistChecksGenerationBeforeEpochInvalidation() {
        val otherKey = generateP256KeyPair()
        val otherSec1 = HostKeyCrypto.encodeP256PublicKeySec1(otherKey.public as ECPublicKey)
        val otherNoise = noiseKey(91)
        val hook = java.util.concurrent.atomic.AtomicReference<(() -> Unit)?>(null)
        lateinit var adapter: RemoteContinuityAdapter
        val ticketStore = ResumeTicketStore(
            persistHighWaterMs = {
                hook.getAndSet(null)?.invoke()
            },
        )
        adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            routeController = RemoteRouteController(rekeyAfterMs = 10_000L, rekeyAfterBytes = 100L),
            ticketStore = ticketStore,
            initialHostId = "h-gen",
            initialDeviceId = "d-gen",
            initialHostKeyEpoch = 1uL,
            initialDeviceEpoch = 1uL,
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        val oldGen = adapter.cutover(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 1uL, 1uL, 1uL),
            nowMs = 1_000L,
        )
        var newGen = 0uL
        hook.set {
            adapter.pinStore.pinInitial(HostPin("h-gen", 2uL, otherSec1, otherNoise))
            newGen = adapter.cutover(
                RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 2uL, 1uL, 1uL, resetsRekeyWindow = true),
                nowMs = 1_100L,
            )
        }
        assertThrows(RemoteContinuityException.StaleGeneration::class.java) {
            adapter.validateWrite(oldGen, txDeltaBytes = 10L, nowMs = 1_050L)
        }
        assertNull(hook.get())
        assertTrue(newGen > oldGen)
        assertEquals(LogicalSessionState.ACTIVE, adapter.sessionState)
        assertEquals(PhysicalSocketState.CONNECTED, adapter.socketState)
        assertEquals(2uL, adapter.routeController.currentActiveEpochs?.hostKeyEpoch)
        adapter.validateWrite(newGen, txDeltaBytes = 10L, nowMs = 1_200L)
    }

    @Test
    fun delayedObserverStopResetsDwellBeforeNewerStartCanAcquire() {
        var nowMs = 1_000L
        val callbacks = mutableListOf<RemoteNetworkPathCallback>()
        val dwellObservedAtClose = java.util.concurrent.atomic.AtomicLong(-1L)
        lateinit var adapter: RemoteContinuityAdapter
        val provider = object : RemoteNetworkPathProvider {
            override fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle {
                callbacks += callback
                val idx = callbacks.size - 1
                return object : RemoteNetworkObserverHandle {
                    override fun close() {
                        if (idx == 0) {
                            dwellObservedAtClose.set(adapter.routeController.lanDwellMs(nowMs))
                        }
                    }
                }
            }
        }
        adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            pathProvider = provider,
            clockMs = { nowMs },
        )
        assertTrue(adapter.start())
        callbacks[0].onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 1L))
        nowMs = 3_500L
        assertEquals(2_500L, adapter.routeController.lanDwellMs(nowMs))

        adapter.stop()
        assertEquals(0L, dwellObservedAtClose.get())

        val onStoppedEntered = CountDownLatch(1)
        val allowOnStoppedExit = CountDownLatch(1)
        val restartAttemptFinished = CountDownLatch(1)
        val restartResult = AtomicBoolean(false)
        val raceCallbacks = mutableListOf<RemoteNetworkPathCallback>()
        val raceController = RemoteRouteController(lanDwellThresholdMs = 2_000L)
        lateinit var raceObserver: EncryptedRemoteNetworkObserver
        val raceProvider = object : RemoteNetworkPathProvider {
            override fun register(callback: RemoteNetworkPathCallback): RemoteNetworkObserverHandle {
                raceCallbacks += callback
                return object : RemoteNetworkObserverHandle {
                    override fun close() {}
                }
            }
        }
        raceObserver = EncryptedRemoteNetworkObserver(
            provider = raceProvider,
            onStopped = {
                raceController.resetLanDwell()
                onStoppedEntered.countDown()
                assertTrue(allowOnStoppedExit.await(5, TimeUnit.SECONDS))
            },
            onPathEvent = { path ->
                raceController.recordNetworkPath(path, nowMs)
            },
        )
        assertTrue(raceObserver.start())
        raceCallbacks[0].onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 10L))
        nowMs = 6_000L
        assertEquals(2_500L, raceController.lanDwellMs(nowMs))

        val executor = Executors.newFixedThreadPool(2)
        try {
            val stopFuture = executor.submit { raceObserver.stop() }
            assertTrue(onStoppedEntered.await(5, TimeUnit.SECONDS))
            val startFuture = executor.submit {
                val started = raceObserver.start()
                restartResult.set(started)
                if (started) {
                    raceCallbacks[1].onPathChanged(RemoteNetworkPath(RemoteNetworkPathKind.WIFI, true, true, 11L))
                }
                restartAttemptFinished.countDown()
            }
            assertFalse(restartAttemptFinished.await(150, TimeUnit.MILLISECONDS))
            allowOnStoppedExit.countDown()
            stopFuture.get(5, TimeUnit.SECONDS)
            startFuture.get(5, TimeUnit.SECONDS)
            assertTrue(restartResult.get())
            nowMs = 8_500L
            assertEquals(2_500L, raceController.lanDwellMs(nowMs))
        } finally {
            executor.shutdownNow()
        }
    }

    @Test
    fun routeControllerValidateWriteGuardsAttachedAndDoesNotPreCreditRejectedBytes() {
        val adapter = RemoteContinuityAdapter(
            isEncryptedRemoteEnabled = true,
            initialHostId = "h-rc",
            initialDeviceId = "d-rc",
            initialPermissionEpoch = 1uL,
            cursorStore = RemoteCursorStore(initialPermissionEpoch = 1uL),
        )
        val attachedGen = adapter.cutover(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 1uL),
            nowMs = 1_000L,
        )
        val attachedError = assertThrows(IllegalStateException::class.java) {
            adapter.routeController.validateWrite(attachedGen, txDeltaBytes = 10L, nowMs = 1_100L)
        }
        assertEquals("route_controller_attached_to_adapter", attachedError.message)

        val standalone = RemoteRouteController(rekeyAfterMs = 10_000L, rekeyAfterBytes = 100L)
        val gen = standalone.trySwitchToCandidate(
            RemoteRouteCandidate(RemoteRouteKind.RELAY, true, true, 0uL, 0uL, 0uL),
            nowMs = 1_000L,
        )
        standalone.validateWrite(gen, txDeltaBytes = 60L, nowMs = 1_100L)
        val rejected = assertThrows(RemoteContinuityException.RekeyRequired::class.java) {
            standalone.validateWrite(gen, txDeltaBytes = 50L, nowMs = 1_200L)
        }
        assertEquals(RemoteRekeyReason.BYTE_LIMIT_REACHED, rejected.reason)
        assertNull(standalone.evaluateRekey(nowMs = 1_250L))
        standalone.validateWrite(gen, txDeltaBytes = 30L, nowMs = 1_300L)
    }
}
