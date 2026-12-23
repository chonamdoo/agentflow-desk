package com.agentflow.mobile

import android.content.Intent
import android.speech.tts.TextToSpeech
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.v2.createComposeRule
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.ReadAloudScope
import com.agentflow.mobile.ui.FinishedAnswers
import com.agentflow.mobile.ui.LocalSpeaker
import com.agentflow.mobile.ui.ReadFinishedAnswers
import com.agentflow.mobile.ui.Speaker
import com.agentflow.mobile.ui.SpokenAnswer
import com.agentflow.mobile.ui.botAnswer
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.VoiceInputController
import com.agentflow.mobile.ui.components.isListening
import com.agentflow.mobile.ui.projectAnswer
import com.agentflow.mobile.ui.speechText
import com.agentflow.mobile.ui.spokenChunks
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowTextToSpeech

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ReadAloudTest {
    @get:Rule
    val compose = createComposeRule()

    private val old = SpokenAnswer("a1", "전에 받은 답")
    private val new = SpokenAnswer("a2", "새 답")

    private fun FinishedAnswers.at(epoch: Int, answer: SpokenAnswer?, active: Boolean = false, stopped: Boolean = false) =
        next(loaded = true, loadEpoch = epoch, active = active, stopped = stopped, answer = answer)

    private fun opened(answer: SpokenAnswer? = old) = FinishedAnswers().apply {
        next(loaded = false, loadEpoch = 0, active = false, stopped = false, answer = null)
        at(1, answer)
    }

    @Test
    fun aNewAnswerIsReadOnce() {
        val answers = opened()
        assertNull(answers.at(1, null, active = true))
        assertNull(answers.at(1, new, active = true))
        assertEquals(new, answers.at(1, new))
        assertNull(answers.at(1, new))
    }

    @Test
    fun answersThatWereAlreadyThereStaySilent() {
        val answers = opened()
        assertNull(answers.at(1, old))
        assertNull(answers.at(2, new))
        assertNull(answers.at(2, new))
    }

    @Test
    fun aScreenShownBeforeItsFreshLoadIgnoresWhatWasKept() {
        val answers = FinishedAnswers()
        assertNull(answers.at(4, old))
        assertNull(answers.at(4, new))
        assertNull(answers.at(5, SpokenAnswer("a3", "자리를 비운 사이")))
    }

    @Test
    fun aTurnStillRunningWhenTheChatComesBackIsReadWhenItEnds() {
        val answers = opened()
        assertNull(answers.at(2, null, active = true))
        assertEquals(new, answers.at(2, new))
    }

    @Test
    fun aStoppedTurnIsNotReadAndTheNextOneIs() {
        val answers = opened()
        assertNull(answers.at(1, null, active = true, stopped = true))
        assertNull(answers.at(1, new))
        assertNull(answers.at(1, null, active = true))
        val next = SpokenAnswer("a3", "다음 답")
        assertEquals(next, answers.at(1, next))
    }

    private fun project(id: String, role: BotChatRole, error: Boolean = false) =
        ProjectSessionMessage(id, role, id, isError = error)

    private fun bot(id: String, role: BotChatRole, phase: BotMessagePhase) =
        BotChatMessage(messageId = id, conversationId = "c", seq = 0, role = role, content = id, phase = phase)

    @Test
    fun failedAnswersAndOpenQuestionsHaveNothingToRead() {
        val asked = project("q", BotChatRole.USER)
        val answer = project("a", BotChatRole.ASSISTANT)
        assertEquals("a", projectAnswer(listOf(asked, answer))?.id)
        assertNull(projectAnswer(listOf(asked, answer, project("q2", BotChatRole.USER))))
        assertNull(projectAnswer(listOf(asked, answer, project("e", BotChatRole.SYSTEM, error = true))))
        assertEquals("a", botAnswer(listOf(bot("a", BotChatRole.ASSISTANT, BotMessagePhase.DONE)))?.id)
        assertNull(botAnswer(listOf(bot("a", BotChatRole.ASSISTANT, BotMessagePhase.FAILED))))
    }

    @Test
    fun codeThinkingTablesAndMarksAreNotSpoken() {
        val markdown = "<think>몰래 따져 봄</think>## 결과\n- **신청 화면**을 [고쳤어요](https://example.com).\n" +
            "```kotlin\nval x = 1\n```\n| 가 | 나 |\n`run`은 그대로예요.\n~~~\nrm -rf\n~~~"
        assertEquals("결과 신청 화면을 고쳤어요. run은 그대로예요.", speechText(markdown))
        assertEquals("앞 설명", speechText("앞 설명\n```sh\n끝나지 않은 코드"))
    }

    @Test
    fun summaryKeepsTheFirstTwoSentencesOfALongAnswer() {
        val long = "첫 문장이에요. 둘째 문장이에요. " + "뒤에 이어지는 설명이에요. ".repeat(400)
        assertEquals("첫 문장이에요. 둘째 문장이에요.", speechText(long, ReadAloudScope.SUMMARY))
        assertEquals(long.trim(), speechText(long, ReadAloudScope.FULL))
    }

    @Test
    fun aVeryLongAnswerIsSpokenInPiecesTheDeviceAccepts() {
        val text = "한 문장이에요. ".repeat(900).trim()
        val chunks = spokenChunks(text, 4_000)
        assertTrue(chunks.size > 1)
        assertTrue(chunks.all { it.length <= 4_000 && it.endsWith(".") })
        assertEquals(text, chunks.joinToString(" "))
    }

    private fun readySpeaker(): Pair<Speaker, ShadowTextToSpeech> {
        val engine = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val speaker = Speaker().apply {
            attach(engine)
            ready()
        }
        return speaker to shadowOf(engine)
    }

    private var epoch by mutableStateOf(0)
    private var answer by mutableStateOf<SpokenAnswer?>(null)
    private var conversation by mutableStateOf("c1")
    private var prefs by mutableStateOf(DevicePrefsState(readAloud = true))

    private fun reader(speaker: Speaker) {
        compose.setContent {
            ReadFinishedAnswers(
                screen = "s", conversation = conversation, loaded = epoch > 0, loadEpoch = epoch, active = false,
                stopped = false, answer = answer, prefs = prefs, speaker = speaker,
            )
        }
        compose.runOnIdle {
            epoch = 1
            answer = old
        }
        compose.waitForIdle()
    }

    @Test
    fun theReaderSpeaksOnceAndStopsWhenTurnedOffOrLeft() {
        val (speaker, engine) = readySpeaker()
        reader(speaker)
        assertNull(engine.lastSpokenText)
        compose.runOnIdle { answer = new }
        compose.waitForIdle()
        assertEquals("새 답", engine.lastSpokenText)

        compose.runOnIdle { conversation = "c2" }
        compose.waitForIdle()
        assertTrue(engine.isStopped)

        compose.runOnIdle { prefs = DevicePrefsState(readAloud = false) }
        compose.runOnIdle { answer = SpokenAnswer("a3", "꺼진 뒤의 답") }
        compose.waitForIdle()
        assertEquals("새 답", engine.lastSpokenText)
    }

    @Test
    fun startingVoiceInputStopsTheReading() {
        val (speaker, engine) = readySpeaker()
        val voice = VoiceInputController(
            context = RuntimeEnvironment.getApplication(),
            readCurrentText = { "" },
            emitText = {},
            launchPermissionRequest = {},
            launchSpeechIntent = {},
            checkRecordPermission = { true },
            readShouldShowRationale = { false },
            createIntent = { Intent() },
            resolveBackend = { AndroidSpeechBackend.INTENT_ACTIVITY },
        )
        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalSpeaker provides speaker) {
                    UnifiedChatComposer(
                        value = "", placeholder = "말하기", canSend = false, isSending = false,
                        onEdit = {}, onSend = {}, voiceController = voice,
                    )
                }
            }
        }
        compose.runOnIdle { speaker.speak("읽는 중") }
        compose.runOnIdle { voice.toggleListening() }
        compose.waitForIdle()
        assertTrue(voice.state.isListening)
        assertTrue(engine.isStopped)
        compose.runOnIdle { speaker.speak("듣는 중에는 읽지 않아요") }
        assertEquals("읽는 중", engine.lastSpokenText)
    }
}
