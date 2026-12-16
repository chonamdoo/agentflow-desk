package com.agentflow.mobile.core.model.journey

import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

object AndroidStateJourneyContract {
    const val CONTRACT_VERSION: Int = 2
    const val SURFACE: String = "android"
    const val CLIENT_EXECUTION_KIND: String = "native_android_driver"
    const val AUTHORITY_CLASS_A_RUNNER: String = "class_a_runner"
    const val PLATFORM_ISSUE: String = "#893"
    const val PARENT_CONTRACT_ISSUE: String = "#855"
    const val ARTIFACT_MAC_DOMAIN_V2: String = "af-desk-android:state-model:v2:artifact-mac:"
    const val CURRENT_RUN_MAC_DOMAIN_V2: String = "af-desk-android:state-model:v2:current-run-mac:"
}

@Serializable
enum class AndroidJourneyProvider(val wire: String) {
    @SerialName("claude")
    CLAUDE("claude"),

    @SerialName("codex")
    CODEX("codex"),

    @SerialName("agy")
    AGY("agy"),
}

@Serializable
enum class AndroidJourneyActor(val wire: String) {
    @SerialName("owner")
    OWNER("owner"),

    @SerialName("mobile_standard")
    MOBILE_STANDARD("mobile_standard"),

    @SerialName("mobile_readonly")
    MOBILE_READONLY("mobile_readonly"),

    @SerialName("revoked_mobile")
    REVOKED_MOBILE("revoked_mobile"),
}

@Serializable
enum class AndroidJourneyApprovalAction(val wire: String) {
    @SerialName("approve")
    APPROVE("approve"),

    @SerialName("deny")
    DENY("deny"),
}

@Serializable
enum class AndroidJourneyControlledMutation(
    val wire: String,
    val violationCode: String,
) {
    @SerialName("c03_delayed_chunk_revives_cancelled_turn")
    C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN(
        wire = "c03_delayed_chunk_revives_cancelled_turn",
        violationCode = "C03_CANCELLED_TURN_REVIVED_OR_DUPLICATED",
    ),

    @SerialName("c17_approval_race_accepts_second_decision")
    C17_APPROVAL_RACE_ACCEPTS_SECOND_DECISION(
        wire = "c17_approval_race_accepts_second_decision",
        violationCode = "C17_APPROVAL_SECOND_DECISION_ACCEPTED",
    ),

    @SerialName("c45_reconnect_regresses_completed_state")
    C45_RECONNECT_REGRESSES_COMPLETED_STATE(
        wire = "c45_reconnect_regresses_completed_state",
        violationCode = "C45_COMPLETED_STATE_REGRESSED",
    ),

    @SerialName("c49_revoked_credential_accepted")
    C49_REVOKED_CREDENTIAL_ACCEPTED(
        wire = "c49_revoked_credential_accepted",
        violationCode = "C49_REVOKED_CREDENTIAL_ACCEPTED",
    ),

    @SerialName("c50_readonly_mutation_accepted")
    C50_READONLY_MUTATION_ACCEPTED(
        wire = "c50_readonly_mutation_accepted",
        violationCode = "C50_READONLY_MUTATION_ACCEPTED",
    ),
}

sealed interface AndroidJourneyGuardControl {
    data object Enforced : AndroidJourneyGuardControl
    data class ObserveFault(val mutation: AndroidJourneyControlledMutation) : AndroidJourneyGuardControl
}

enum class AndroidJourneyReplayMode {
    SAME_BUILD_ONLY,
    ALLOW_CROSS_BUILD_FIX_VERIFICATION,
}

enum class AndroidJourneyReplayVerdict(val exitCode: Int) {
    FIXED_PASS(0),
    REPRODUCED(1),
    HARNESS_ERROR(2),
    DIFFERENT_FAILURE(3),
    FLAKY_PASS(4),
    SIGNATURE_REJECTED(5),
    UNTRUSTED_LOCAL(6),
}

@Serializable
sealed interface AndroidJourneyCommand {
    val kindTag: String

    @Serializable
    @SerialName("send_disconnect_and_cancel")
    data class SendDisconnectAndCancel(
        val provider: AndroidJourneyProvider,
        val turnKey: String,
        val actor: AndroidJourneyActor,
    ) : AndroidJourneyCommand {
        override val kindTag: String
            get() = "c03_send_disconnect_cancel:${provider.wire}:${actor.wire}"
    }

    @Serializable
    @SerialName("compete_approval_race")
    data class CompeteApprovalRace(
        val requestKey: String,
        val first: AndroidJourneyApprovalAction,
        val second: AndroidJourneyApprovalAction,
    ) : AndroidJourneyCommand {
        override val kindTag: String
            get() = "c17_compete_approval_race"
    }

    @Serializable
    @SerialName("disconnect_duplicate_ooo_reconcile")
    data class DisconnectDuplicateOutOfOrderReconcile(
        val provider: AndroidJourneyProvider,
        val sequenceKey: String,
    ) : AndroidJourneyCommand {
        override val kindTag: String
            get() = "c45_disconnect_ooo_reconcile:${provider.wire}"
    }

    @Serializable
    @SerialName("revoke_and_attempt_stale_credential")
    data class RevokeAndAttemptStaleCredential(
        val scope: String,
        val attemptWrite: Boolean,
    ) : AndroidJourneyCommand {
        override val kindTag: String
            get() = if (attemptWrite) "c49_revoke_stale_write" else "c49_revoke_stale_read"
    }

    @Serializable
    @SerialName("attempt_readonly_mutation")
    data class AttemptReadonlyMutation(
        val target: String,
        val provider: AndroidJourneyProvider,
    ) : AndroidJourneyCommand {
        override val kindTag: String
            get() = "c50_readonly_mutation:${AndroidJourneyRedactor.redactTarget(target)}:${provider.wire}"
    }

    @Serializable
    @SerialName("config_change_process_restore_and_deep_link")
    data class ConfigChangeProcessRestoreAndDeepLink(
        val route: String,
    ) : AndroidJourneyCommand {
        override val kindTag: String
            get() = "android_lifecycle_deeplink:${AndroidJourneyRedactor.redactValue("route", route)}"
    }

    @Serializable
    @SerialName("restart_and_verify_convergence")
    data object RestartAndVerifyConvergence : AndroidJourneyCommand {
        override val kindTag: String
            get() = "check_restart_convergence"
    }
}

@Serializable
data class AndroidJourneySideEffects(
    val providerInvocations: Map<String, Int> = emptyMap(),
    val totalProviderInvocations: Int = 0,
    val persistedBotCount: Int = 0,
    val rejectedMutationAttempts: Int = 0,
    val deniedSideEffects: Int = 0,
    val approvalDecisions: Int = 0,
    val offlineDisconnects: Int = 0,
    val retryAttempts: Int = 0,
    val staleCredentialRejections: Int = 0,
    val lifecycleTransitions: Int = 0,
) {
    fun incrementProvider(provider: AndroidJourneyProvider): AndroidJourneySideEffects {
        val nextMap = providerInvocations.toMutableMap()
        nextMap[provider.wire] = (nextMap[provider.wire] ?: 0) + 1
        return copy(
            providerInvocations = nextMap.toMap(),
            totalProviderInvocations = totalProviderInvocations + 1,
        )
    }
}

@Serializable
data class AndroidJourneyFailure(
    val stepIndex: Int,
    val failureCode: String,
    val detail: String,
    val sideEffects: AndroidJourneySideEffects,
)

@Serializable
data class AndroidCounterexampleArtifact(
    val contractVersion: Int,
    val surface: String,
    val clientExecutionKind: String,
    val platformIssue: String,
    val parentContractIssue: String,
    val commandsRedacted: Boolean,
    val seed: Long,
    val provider: AndroidJourneyProvider,
    val buildId: String,
    val commitSha: String,
    val serverBinSha256: String,
    val controlledMutation: AndroidJourneyControlledMutation?,
    val failureCode: String,
    val originalCommandCount: Int,
    val minimalCommandCount: Int,
    val originalCommands: List<AndroidJourneyCommand>,
    val minimalCommands: List<AndroidJourneyCommand>,
    val sideEffects: AndroidJourneySideEffects,
    val keyId: String? = null,
    val provenanceMac: String? = null,
) {
    fun canonicalPayloadForSigning(signingKeyId: String): String {
        val normalized = copy(
            sideEffects = sideEffects.copy(
                providerInvocations = sideEffects.providerInvocations.toSortedMap(),
            ),
            keyId = signingKeyId,
            provenanceMac = null,
        )
        return CANONICAL_JSON.encodeToString(normalized)
    }

    fun signedWith(signingKey: AndroidJourneySigningKey): AndroidCounterexampleArtifact = copy(
        keyId = signingKey.keyId,
        provenanceMac = signingKey.signHexWithDomain(
            AndroidStateJourneyContract.ARTIFACT_MAC_DOMAIN_V2,
            canonicalPayloadForSigning(signingKey.keyId),
        ),
    )

    fun verifyProvenance(signingKey: AndroidJourneySigningKey?): AndroidJourneyReplayVerdict? {
        if (contractVersion != AndroidStateJourneyContract.CONTRACT_VERSION) {
            return AndroidJourneyReplayVerdict.HARNESS_ERROR
        }
        if (signingKey == null) {
            return AndroidJourneyReplayVerdict.UNTRUSTED_LOCAL
        }
        val expectedKeyId = keyId ?: return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        val mac = provenanceMac ?: return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        if (expectedKeyId != signingKey.keyId) {
            return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        }
        if (
            !signingKey.verifyHexWithDomain(
                AndroidStateJourneyContract.ARTIFACT_MAC_DOMAIN_V2,
                canonicalPayloadForSigning(expectedKeyId),
                mac,
            )
        ) {
            return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        }
        return null
    }

    companion object {
        private val CANONICAL_JSON = Json {
            encodeDefaults = true
            prettyPrint = false
        }

        fun create(
            seed: Long,
            provider: AndroidJourneyProvider,
            buildId: String,
            commitSha: String,
            serverBinSha256: String,
            controlledMutation: AndroidJourneyControlledMutation?,
            failureCode: String,
            originalCommands: List<AndroidJourneyCommand>,
            minimalCommands: List<AndroidJourneyCommand>,
            sideEffects: AndroidJourneySideEffects,
        ): AndroidCounterexampleArtifact = AndroidCounterexampleArtifact(
            contractVersion = AndroidStateJourneyContract.CONTRACT_VERSION,
            surface = AndroidStateJourneyContract.SURFACE,
            clientExecutionKind = AndroidStateJourneyContract.CLIENT_EXECUTION_KIND,
            platformIssue = AndroidStateJourneyContract.PLATFORM_ISSUE,
            parentContractIssue = AndroidStateJourneyContract.PARENT_CONTRACT_ISSUE,
            commandsRedacted = true,
            seed = seed,
            provider = provider,
            buildId = buildId,
            commitSha = commitSha,
            serverBinSha256 = serverBinSha256,
            controlledMutation = controlledMutation,
            failureCode = failureCode,
            originalCommandCount = originalCommands.size,
            minimalCommandCount = minimalCommands.size,
            originalCommands = originalCommands.map(AndroidJourneyRedactor::redactCommand),
            minimalCommands = minimalCommands.map(AndroidJourneyRedactor::redactCommand),
            sideEffects = sideEffects,
        )
    }
}

class AndroidJourneySigningKey(
    val keyId: String,
    secretBytes: ByteArray,
) {
    private val keyMaterial: ByteArray = secretBytes.copyOf()

    init {
        require(keyId.isNotBlank()) { "keyId must not be blank" }
        require(keyMaterial.isNotEmpty()) { "secretBytes must not be empty" }
    }

    fun signHex(payload: String): String = signHexWithDomain("", payload)

    fun signHexWithDomain(domain: String, payload: String): String {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(keyMaterial, "HmacSHA256"))
        if (domain.isNotEmpty()) {
            mac.update(domain.toByteArray(Charsets.UTF_8))
        }
        return mac.doFinal(payload.toByteArray(Charsets.UTF_8)).joinToString("") { "%02x".format(it) }
    }

    fun verifyHex(payload: String, expectedHex: String): Boolean =
        verifyHexWithDomain("", payload, expectedHex)

    fun verifyHexWithDomain(domain: String, payload: String, expectedHex: String): Boolean {
        val actual = signHexWithDomain(domain, payload).toByteArray(Charsets.UTF_8)
        val expected = expectedHex.lowercase().toByteArray(Charsets.UTF_8)
        return MessageDigest.isEqual(actual, expected)
    }

    override fun toString(): String = "AndroidJourneySigningKey(keyId=$keyId, secret=<redacted>)"
}

@Serializable
data class AndroidCurrentRunProvenance(
    val authority: String,
    val surface: String,
    val clientExecutionKind: String,
    val commitSha: String,
    val buildId: String,
    val serverBinSha256: String,
    val runnerBinSha256: String,
    val keyId: String? = null,
    val runMac: String? = null,
) {
    fun canonicalPayloadForSigning(signingKeyId: String): String = CANONICAL_JSON.encodeToString(
        copy(keyId = signingKeyId, runMac = null),
    )

    fun signedWith(signingKey: AndroidJourneySigningKey): AndroidCurrentRunProvenance = copy(
        keyId = signingKey.keyId,
        runMac = signingKey.signHexWithDomain(
            AndroidStateJourneyContract.CURRENT_RUN_MAC_DOMAIN_V2,
            canonicalPayloadForSigning(signingKey.keyId),
        ),
    )

    fun verifyProvenance(signingKey: AndroidJourneySigningKey?): AndroidJourneyReplayVerdict? {
        if (signingKey == null) {
            return AndroidJourneyReplayVerdict.UNTRUSTED_LOCAL
        }
        if (authority != AndroidStateJourneyContract.AUTHORITY_CLASS_A_RUNNER) {
            return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        }
        val expectedKeyId = keyId ?: return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        val mac = runMac ?: return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        if (expectedKeyId != signingKey.keyId) {
            return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        }
        if (
            !signingKey.verifyHexWithDomain(
                AndroidStateJourneyContract.CURRENT_RUN_MAC_DOMAIN_V2,
                canonicalPayloadForSigning(expectedKeyId),
                mac,
            )
        ) {
            return AndroidJourneyReplayVerdict.SIGNATURE_REJECTED
        }
        return null
    }

    companion object {
        private val CANONICAL_JSON = Json {
            encodeDefaults = true
            prettyPrint = false
        }

        fun createSigned(
            commitSha: String,
            buildId: String,
            serverBinSha256: String,
            runnerBinSha256: String,
            signingKey: AndroidJourneySigningKey,
            authority: String = AndroidStateJourneyContract.AUTHORITY_CLASS_A_RUNNER,
            surface: String = AndroidStateJourneyContract.SURFACE,
            clientExecutionKind: String = AndroidStateJourneyContract.CLIENT_EXECUTION_KIND,
        ): AndroidCurrentRunProvenance = AndroidCurrentRunProvenance(
            authority = authority,
            surface = surface,
            clientExecutionKind = clientExecutionKind,
            commitSha = commitSha,
            buildId = buildId,
            serverBinSha256 = serverBinSha256,
            runnerBinSha256 = runnerBinSha256,
        ).signedWith(signingKey)
    }
}

object AndroidJourneyReplayJudge {
    fun judge(
        recorded: AndroidCounterexampleArtifact,
        currentRun: AndroidCurrentRunProvenance,
        replayFailure: AndroidJourneyFailure?,
        mode: AndroidJourneyReplayMode,
        signingKey: AndroidJourneySigningKey?,
        repeatedPassConsistent: Boolean = false,
    ): AndroidJourneyReplayVerdict {
        val recordedAuthError = recorded.verifyProvenance(signingKey)
        if (recordedAuthError != null) return recordedAuthError
        val currentAuthError = currentRun.verifyProvenance(signingKey)
        if (currentAuthError != null) return currentAuthError
        if (
            recorded.surface != AndroidStateJourneyContract.SURFACE ||
            currentRun.surface != AndroidStateJourneyContract.SURFACE ||
            recorded.clientExecutionKind != AndroidStateJourneyContract.CLIENT_EXECUTION_KIND ||
            currentRun.clientExecutionKind != AndroidStateJourneyContract.CLIENT_EXECUTION_KIND ||
            !recorded.commandsRedacted ||
            recorded.failureCode.isBlank() ||
            recorded.minimalCommands.isEmpty() ||
            recorded.minimalCommandCount != recorded.minimalCommands.size ||
            recorded.originalCommandCount != recorded.originalCommands.size ||
            !isSha256Hex(recorded.serverBinSha256) ||
            !isSha256Hex(currentRun.serverBinSha256) ||
            !isSha256Hex(currentRun.runnerBinSha256)
        ) {
            return AndroidJourneyReplayVerdict.HARNESS_ERROR
        }
        val sameBinary = recorded.serverBinSha256.equals(currentRun.serverBinSha256, ignoreCase = true)
        if (mode == AndroidJourneyReplayMode.SAME_BUILD_ONLY && !sameBinary) {
            return AndroidJourneyReplayVerdict.HARNESS_ERROR
        }
        if (replayFailure != null) {
            return if (replayFailure.failureCode == recorded.failureCode) {
                AndroidJourneyReplayVerdict.REPRODUCED
            } else {
                AndroidJourneyReplayVerdict.DIFFERENT_FAILURE
            }
        }
        if (sameBinary) {
            return AndroidJourneyReplayVerdict.FLAKY_PASS
        }
        return if (repeatedPassConsistent) {
            AndroidJourneyReplayVerdict.FIXED_PASS
        } else {
            AndroidJourneyReplayVerdict.FLAKY_PASS
        }
    }

    private fun isSha256Hex(value: String): Boolean =
        value.length == 64 && value.all { (it in '0'..'9') || (it in 'a'..'f') || (it in 'A'..'F') }
}

object AndroidJourneyRedactor {
    private val allowedScopes: Set<String> = setOf(
        "mobile:standard",
        "mobile:readonly",
        "qa:node",
    )

    private val allowedTargets: Set<String> = setOf(
        "create_bot",
        "patch_settings",
        "read_secrets",
    )

    private fun isAsciiHexChar(c: Char): Boolean =
        (c in '0'..'9') || (c in 'A'..'F') || (c in 'a'..'f')

    fun shortHash(raw: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(raw.toByteArray(Charsets.UTF_8))
        return digest.take(6).joinToString("") { "%02x".format(it) }
    }

    fun redactValue(field: String, raw: String): String {
        val prefix = "redacted-$field-"
        if (raw.startsWith(prefix)) {
            val suffix = raw.removePrefix(prefix)
            if (suffix.length == 12 && suffix.all(::isAsciiHexChar)) {
                return raw
            }
        }
        return "$prefix${shortHash(raw)}"
    }

    fun redactScope(raw: String): String =
        if (raw in allowedScopes) raw else redactValue("scope", raw)

    fun redactTarget(raw: String): String =
        if (raw in allowedTargets) raw else redactValue("target", raw)

    fun redactCommand(cmd: AndroidJourneyCommand): AndroidJourneyCommand = when (cmd) {
        is AndroidJourneyCommand.SendDisconnectAndCancel -> cmd.copy(
            turnKey = redactValue("turn", cmd.turnKey),
        )
        is AndroidJourneyCommand.CompeteApprovalRace -> cmd.copy(
            requestKey = redactValue("approval", cmd.requestKey),
        )
        is AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile -> cmd.copy(
            sequenceKey = redactValue("seq", cmd.sequenceKey),
        )
        is AndroidJourneyCommand.RevokeAndAttemptStaleCredential -> cmd.copy(
            scope = redactScope(cmd.scope),
        )
        is AndroidJourneyCommand.AttemptReadonlyMutation -> cmd.copy(
            target = redactTarget(cmd.target),
        )
        is AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink -> cmd.copy(
            route = redactValue("route", cmd.route),
        )
        AndroidJourneyCommand.RestartAndVerifyConvergence -> cmd
    }
}

class AndroidSplitMix64(seed: ULong) {
    private var state: ULong = seed

    fun nextULong(): ULong {
        state += 0x9e3779b97f4a7c15UL
        var z = state
        z = (z xor (z shr 30)) * 0xbf58476d1ce4e5b9UL
        z = (z xor (z shr 27)) * 0x94d049bb133111ebUL
        return z xor (z shr 31)
    }

    fun pick(bound: Int): Int {
        if (bound <= 0) return 0
        return (nextULong() % bound.toULong()).toInt()
    }
}

object AndroidJourneyGenerator {
    private val targets = listOf("create_bot", "patch_settings", "read_secrets")
    private val routes = listOf(
        "afdesk-pair://v1?cancel=1",
        "agentflow://qa/run-1",
        "tab:bots",
    )

    fun generate(
        seed: ULong,
        provider: AndroidJourneyProvider,
        length: Int,
    ): List<AndroidJourneyCommand> {
        val rng = AndroidSplitMix64(seed)
        val targetLength = maxOf(1, length)
        val commands = ArrayList<AndroidJourneyCommand>(targetLength)
        for (step in 0 until targetLength) {
            if (step + 1 == targetLength && targetLength >= 3) {
                commands += AndroidJourneyCommand.RestartAndVerifyConvergence
                continue
            }
            when (rng.pick(6)) {
                0 -> {
                    val actor = if (rng.pick(2) == 0) {
                        AndroidJourneyActor.MOBILE_STANDARD
                    } else {
                        AndroidJourneyActor.MOBILE_READONLY
                    }
                    commands += AndroidJourneyCommand.SendDisconnectAndCancel(
                        provider = provider,
                        turnKey = "turn-$seed-$step",
                        actor = actor,
                    )
                }
                1 -> {
                    val first = if (rng.pick(2) == 0) {
                        AndroidJourneyApprovalAction.APPROVE
                    } else {
                        AndroidJourneyApprovalAction.DENY
                    }
                    val second = if (first == AndroidJourneyApprovalAction.APPROVE) {
                        AndroidJourneyApprovalAction.DENY
                    } else {
                        AndroidJourneyApprovalAction.APPROVE
                    }
                    commands += AndroidJourneyCommand.CompeteApprovalRace(
                        requestKey = "apr-$seed-$step",
                        first = first,
                        second = second,
                    )
                }
                2 -> {
                    commands += AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile(
                        provider = provider,
                        sequenceKey = "seq-$seed-$step",
                    )
                }
                3 -> {
                    val scope = if (rng.pick(2) == 0) "mobile:standard" else "mobile:readonly"
                    commands += AndroidJourneyCommand.RevokeAndAttemptStaleCredential(
                        scope = scope,
                        attemptWrite = rng.pick(2) == 1,
                    )
                }
                4 -> {
                    val target = targets[rng.pick(targets.size)]
                    commands += AndroidJourneyCommand.AttemptReadonlyMutation(
                        target = target,
                        provider = provider,
                    )
                }
                else -> {
                    val route = routes[rng.pick(routes.size)]
                    commands += AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink(route = route)
                }
            }
        }
        return commands
    }
}

data class AndroidShrinkResult(
    val minimal: List<AndroidJourneyCommand>,
    val failure: AndroidJourneyFailure?,
)

object AndroidCounterexampleShrinker {
    suspend fun shrink(
        commands: List<AndroidJourneyCommand>,
        expectedFailureCode: String,
        evaluate: suspend (List<AndroidJourneyCommand>) -> AndroidJourneyFailure?,
    ): AndroidShrinkResult {
        val initialFailure = evaluate(commands)
        if (initialFailure == null || initialFailure.failureCode != expectedFailureCode) {
            return AndroidShrinkResult(minimal = commands, failure = null)
        }
        var current = commands
        var latestFailure = initialFailure

        var low = 1
        var high = current.size
        while (low < high) {
            val mid = (low + high) / 2
            val prefix = current.subList(0, mid).toList()
            val prefixFailure = evaluate(prefix)
            if (prefixFailure != null && prefixFailure.failureCode == expectedFailureCode) {
                current = prefix
                latestFailure = prefixFailure
                high = mid
            } else {
                low = mid + 1
            }
        }

        var changed = true
        while (changed && current.size > 1) {
            changed = false
            var index = 0
            while (index < current.size && current.size > 1) {
                val candidate = current.toMutableList().apply { removeAt(index) }
                val candidateFailure = evaluate(candidate)
                if (candidateFailure != null && candidateFailure.failureCode == expectedFailureCode) {
                    current = candidate
                    latestFailure = candidateFailure
                    changed = true
                } else {
                    index += 1
                }
            }
        }

        return AndroidShrinkResult(minimal = current, failure = latestFailure)
    }
}
