package com.agentflow.mobile.core.model

import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SessionQuestionModelsTest {
    private val single = SessionQuestion(
        id = "q0",
        question = "어디에 배포할까요?",
        options = persistentListOf(SessionQuestionOption("q0_o0", "개발"), SessionQuestionOption("q0_o1", "운영")),
        allowFreeText = true,
    )

    @Test
    fun singleSelectSendsExactlyOneValueAndPrefersTypedText() {
        assertNull(single.answerValues(emptyList(), "  "))
        assertEquals(listOf("q0_o1"), single.answerValues(listOf("q0_o1"), ""))
        assertEquals(listOf("스테이징"), single.answerValues(listOf("q0_o1"), " 스테이징 "))
    }

    @Test
    fun multiSelectKeepsOptionOrderAndDropsDuplicatesAndDisallowedText() {
        val multi = single.copy(multiSelect = true)
        assertEquals(listOf("q0_o0", "q0_o1", "추가"), multi.answerValues(listOf("q0_o1", "q0_o0"), "추가"))
        assertEquals(listOf("q0_o0"), multi.answerValues(listOf("q0_o0"), "q0_o0"))
        assertNull(multi.copy(allowFreeText = false).answerValues(listOf("없는 선택지"), "추가"))
    }

    @Test
    fun storedOptionIdsAreShownAsLabels() {
        assertEquals("운영, 직접 쓴 답", single.displayAnswer(listOf("q0_o1", "직접 쓴 답")))
    }
}
