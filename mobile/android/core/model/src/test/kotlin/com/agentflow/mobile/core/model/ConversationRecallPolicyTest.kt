package com.agentflow.mobile.core.model

import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ConversationRecallPolicyTest {

    private val validShaA = "a".repeat(64)
    private val validShaB = "b".repeat(64)
    private val json = Json { encodeDefaults = true; explicitNulls = false }

    @Test
    fun quoteRefWireJsonContainsOnlyReferenceFieldsAndNoRawText() {
        val ref = QuoteRef(
            sessionId = "sess-1",
            itemId = "item-1",
            contentRevision = 2L,
            contentSha256 = validShaA,
        )
        val encoded = json.encodeToString(ref)
        val keys = json.parseToJsonElement(encoded).jsonObject.keys
        assertEquals(
            setOf("sessionId", "itemId", "contentRevision", "contentSha256"),
            keys,
        )
    }

    @Test
    fun canonicalizeQuoteRefsDeduplicatesDropsInvalidBeforeCapAndCapsAtEight() {
        val refs = listOf(
            QuoteRef("sess-1", "item-1", 1L, validShaA),
            QuoteRef("sess-1", "item-1", 2L, validShaB),
            QuoteRef("sess-bad-rev", "item-bad-rev", 0L, validShaA),
            QuoteRef("sess-bad-sha", "item-bad-sha", 1L, "not-a-sha"),
        ) + (2..10).map { i ->
            QuoteRef("sess-$i", "item-$i", 1L, validShaA)
        }
        val canonical = ConversationRecallPolicy.canonicalizeQuoteRefs(refs)
        assertEquals(ConversationRecallContract.MAX_QUOTE_REFS, canonical.size)
        assertEquals((1..8).map { "sess-$it" }, canonical.map { it.sessionId })
        assertEquals(1L, canonical.first().contentRevision)
        assertEquals(validShaA, canonical.first().contentSha256)
    }

    @Test
    fun validateExcludeMemoryIdsFailsClosedOnInvalidOrOversizedInput() {
        val invalidResult = runCatching {
            ConversationRecallPolicy.validatedSendableExcludeMemoryIds(
                excluded = setOf("mem_1", "bad id with spaces"),
                plannedIds = emptyList(),
            )
        }
        assertTrue(invalidResult.isFailure)

        val tooMany = (1..65).map { "mem_$it" }.toSet()
        val oversizedResult = runCatching {
            ConversationRecallPolicy.validateExcludeMemoryIds(tooMany)
        }
        assertTrue(oversizedResult.isFailure)

        val filtered = ConversationRecallPolicy.validatedSendableExcludeMemoryIds(
            excluded = setOf("mem_2", "mem_1", "mem_99"),
            plannedIds = listOf("mem_1", "mem_2"),
        )
        assertEquals(listOf("mem_1", "mem_2"), filtered)
    }

    @Test
    fun intersectVerifiedQuotesWithConsentDropsRemovedAndRevisionMismatchedQuotes() {
        val refA = QuoteRef("sess-1", "item-1", 1L, validShaA)
        val refB = QuoteRef("sess-2", "item-2", 2L, validShaB)
        val draftB = AttachedQuoteDraft(
            ref = refB,
            previewText = "keep me",
            speakerOrigin = "owner",
            projectId = "proj-1",
            visibilityScope = ConversationRecallContract.VISIBILITY_PRIVATE_SESSION,
            createdAt = "2026-12-16T00:00:00Z",
            hostId = "host-1",
        )
        val intersected = ConversationRecallPolicy.intersectVerifiedQuotesWithConsent(
            verified = listOf(refA, refB),
            currentAttached = listOf(draftB),
        )
        assertEquals(listOf(refB), intersected)

        val staleVerified = listOf(refB.copy(contentRevision = 3L))
        assertTrue(
            ConversationRecallPolicy.intersectVerifiedQuotesWithConsent(
                verified = staleVerified,
                currentAttached = listOf(draftB),
            ).isEmpty(),
        )
    }

    @Test
    fun capabilityGatesEnforceReadonlyOfflineAuthAndOldServer() {
        val readonlyRead = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
            isConnected = true,
            authExpired = false,
            scope = MobileScope.MOBILE_READONLY.wire,
            forWrite = false,
        )
        assertTrue(readonlyRead.isAllowed)

        val readonlyWrite = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
            isConnected = true,
            authExpired = false,
            scope = MobileScope.MOBILE_READONLY.wire,
            forWrite = true,
        )
        assertEquals(ConversationRecallBlockReason.Readonly, readonlyWrite.blockReason)

        val readonlyMemory = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
            isConnected = true,
            authExpired = false,
            scope = MobileScope.MOBILE_READONLY.wire,
        )
        assertEquals(ConversationRecallBlockReason.Readonly, readonlyMemory.blockReason)

        val oldServer = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities = ConversationRecallCapabilities.OLD_SERVER,
            isConnected = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
            forWrite = true,
        )
        assertEquals(ConversationRecallBlockReason.OldServer, oldServer.blockReason)

        val notBuilt = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities = ConversationRecallCapabilities(
                schema = 1,
                conversationQuote = ConversationRecallCapabilityStatus.Available,
                approvedRecall = ConversationRecallCapabilityStatus.Unavailable("not_built"),
            ),
            isConnected = true,
            authExpired = false,
            scope = MobileScope.MOBILE_STANDARD.wire,
        )
        assertEquals(ConversationRecallBlockReason.NotBuilt, notBuilt.blockReason)

        val authExpired = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
            isConnected = true,
            authExpired = true,
            scope = MobileScope.MOBILE_STANDARD.wire,
            forWrite = false,
        )
        assertEquals(ConversationRecallBlockReason.Unauthorized, authExpired.blockReason)
        assertNull(
            ConversationRecallPolicy.evaluateApprovedRecallGate(
                capabilities = ConversationRecallCapabilities.ALL_AVAILABLE,
                isConnected = true,
                authExpired = false,
                scope = MobileScope.MOBILE_STANDARD.wire,
            ).blockReason,
        )
    }

    @Test
    fun scopedRecallErrorClassificationPreservesMaterialRefusals() {
        assertTrue(
            ConversationRecallPolicy.isRecallSpecificErrorCode("source_revision_mismatch", null),
        )
        assertTrue(
            ConversationRecallPolicy.isRecallSpecificErrorCode(
                "capability_unavailable",
                ConversationRecallContract.QUOTE_CAPABILITY_ID,
            ),
        )
        assertFalse(
            ConversationRecallPolicy.isRecallSpecificErrorCode(
                "capability_unavailable",
                "projects.materials",
            ),
        )
        assertFalse(
            ConversationRecallPolicy.isRecallSpecificErrorCode("material_forbidden", null),
        )
        assertFalse(
            ConversationRecallPolicy.isRecallSpecificErrorCode("cross_scope_material_forbidden", null),
        )
        assertFalse(
            ConversationRecallPolicy.isRecallSpecificErrorCode("forbidden", null),
        )

        val recallMismatch = ConversationRecallApiException(
            statusCode = 409,
            code = "source_revision_mismatch",
            serverMessage = "changed",
        )
        assertTrue(ConversationRecallPolicy.isRecallSendError(recallMismatch, sentQuotes = true, sentExcludes = false))
        assertFalse(ConversationRecallPolicy.isRecallSendError(recallMismatch, sentQuotes = false, sentExcludes = false))

        val materialError = IllegalStateException("material_forbidden")
        assertFalse(ConversationRecallPolicy.isRecallSendError(materialError, sentQuotes = true, sentExcludes = true))

        val quoteCapErr = ConversationRecallApiException(
            statusCode = 503,
            code = "capability_unavailable",
            serverMessage = "disabled",
            capability = ConversationRecallContract.QUOTE_CAPABILITY_ID,
            reason = "disabled",
        )
        assertTrue(ConversationRecallPolicy.isRecallSendError(quoteCapErr, sentQuotes = true, sentExcludes = false))
        assertFalse(ConversationRecallPolicy.isRecallSendError(quoteCapErr, sentQuotes = false, sentExcludes = true))
    }
}
