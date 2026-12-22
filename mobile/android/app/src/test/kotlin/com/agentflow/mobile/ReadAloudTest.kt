package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.prefs.ReadAloudScope
import com.agentflow.mobile.ui.FinishedAnswers
import com.agentflow.mobile.ui.SpokenAnswer
import com.agentflow.mobile.ui.latestAnswer
import com.agentflow.mobile.ui.speechText
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ReadAloudTest {
    private val old = SpokenAnswer("a1", "전에 받은 답")
    private val new = SpokenAnswer("a2", "새 답")

    @Test
    fun anAnswerThatWasAlreadyThereStaysSilent() {
        val answers = FinishedAnswers()
        assertNull(answers.next(active = false, answer = old))
        assertNull(answers.next(active = false, answer = old))
    }

    @Test
    fun aNewAnswerIsReadOnceAfterTheTurnEnds() {
        val answers = FinishedAnswers()
        answers.next(active = false, answer = old)
        assertNull(answers.next(active = true, answer = null))
        assertNull(answers.next(active = true, answer = new))
        assertEquals(new, answers.next(active = false, answer = new))
        assertNull(answers.next(active = false, answer = new))
    }

    @Test
    fun openingAChatThatIsStillAnsweringReadsThatAnswer() {
        val answers = FinishedAnswers()
        assertNull(answers.next(active = true, answer = new))
        assertEquals(new, answers.next(active = false, answer = new))
    }

    @Test
    fun aStoppedTurnWithoutAnAnswerDoesNotRepeatTheOldOne() {
        val messages = listOf(BotChatRole.USER to "q1", BotChatRole.ASSISTANT to "a1", BotChatRole.USER to "q2")
        assertNull(latestAnswer(messages, { it.first }) { SpokenAnswer(it.second, it.second) })
        assertEquals("a1", latestAnswer(messages.dropLast(1), { it.first }) { SpokenAnswer(it.second, it.second) }?.id)
    }

    @Test
    fun codeTablesAndMarksAreNotSpoken() {
        val markdown = "## 결과\n- **신청 화면**을 [고쳤어요](https://example.com).\n```kotlin\nval x = 1\n```\n| 가 | 나 |\n`run`은 그대로예요."
        assertEquals("결과 신청 화면을 고쳤어요. run은 그대로예요.", speechText(markdown, ReadAloudScope.FULL))
    }

    @Test
    fun summaryKeepsTheFirstTwoSentencesOfALongAnswer() {
        val long = "첫 문장이에요. 둘째 문장이에요. " + "뒤에 이어지는 설명이에요. ".repeat(30)
        assertEquals("첫 문장이에요. 둘째 문장이에요.", speechText(long, ReadAloudScope.SUMMARY))
        assertEquals(long.trim(), speechText(long, ReadAloudScope.FULL))
    }
}
