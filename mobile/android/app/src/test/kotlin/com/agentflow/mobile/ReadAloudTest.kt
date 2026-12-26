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
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.ReadAloudScope
import com.agentflow.mobile.ui.FinishedAnswers
import com.agentflow.mobile.ui.LocalSpeaker
import com.agentflow.mobile.ui.ReadFinishedAnswers
import com.agentflow.mobile.ui.Speaker
import com.agentflow.mobile.ui.SpokenAnswer
import com.agentflow.mobile.ui.botAnswers
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.VoiceInputController
import com.agentflow.mobile.ui.components.isListening
import com.agentflow.mobile.ui.projectAnswers
import com.agentflow.mobile.ui.speechText
import com.agentflow.mobile.ui.spokenChunks
import kotlinx.collections.immutable.persistentListOf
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

    private fun FinishedAnswers.at(epoch: Int, vararg answers: SpokenAnswer, stopped: Boolean = false) =
        next(loaded = true, loadEpoch = epoch, stopped = stopped, answers = answers.toList())

    private fun opened() = FinishedAnswers().apply {
        next(loaded = false, loadEpoch = 0, stopped = false, answers = emptyList())
        at(1, old)
    }

    private val none = emptyList<SpokenAnswer>()

    @Test
    fun aNewAnswerIsReadOnce() {
        val answers = opened()
        assertEquals(none, answers.at(1, old))
        assertEquals(listOf(new), answers.at(1, old, new))
        assertEquals(none, answers.at(1, old, new))
    }

    @Test
    fun answersThatWereAlreadyThereStaySilent() {
        val answers = opened()
        assertEquals(none, answers.at(1, old))
        assertEquals(none, answers.at(2, old, new))
        assertEquals(none, answers.at(2, old, new))
    }

    @Test
    fun aScreenShownBeforeItsFreshLoadIgnoresWhatWasKept() {
        val answers = FinishedAnswers()
        assertEquals(none, answers.at(4, old))
        assertEquals(none, answers.at(4, old, new))
        assertEquals(none, answers.at(5, old, new, SpokenAnswer("a3", "자리를 비운 사이")))
    }

    @Test
    fun aTurnStillRunningWhenTheChatComesBackIsReadWhenItEnds() {
        val answers = opened()
        assertEquals(none, answers.at(2, old))
        assertEquals(listOf(new), answers.at(2, old, new))
    }

    @Test
    fun aStoppedTurnIsNotReadAndTheNextOneIs() {
        val answers = opened()
        assertEquals(none, answers.at(1, old, stopped = true))
        assertEquals(none, answers.at(1, old, new))
        val next = SpokenAnswer("a3", "다음 답")
        assertEquals(listOf(next), answers.at(1, old, new, next))
    }

    @Test
    fun aDelayedAnswerAfterStoppingIsSilencedByTheBumpedEpoch() {
        val answers = opened()
        assertEquals(none, answers.at(1, old, stopped = true))
        assertEquals(none, answers.at(1, old, stopped = false))
        assertEquals(none, answers.at(2, old, new, stopped = false))
        val next = SpokenAnswer("a3", "다음 답")
        assertEquals(listOf(next), answers.at(2, old, new, next, stopped = false))
    }

    @Test
    fun answersThatFinishWhileTheNextMessageWaitsAreReadInOrder() {
        val screen = FinishedAnswers()
        fun read(epoch: Int, vararg messages: ProjectSessionMessage) =
            screen.next(true, epoch, false, projectAnswers(messages.toList())).map { it.id }
        val q1 = project("q1", BotChatRole.USER)
        val q2 = project("q2", BotChatRole.USER)
        val a1 = project("a1", BotChatRole.ASSISTANT)
        val a2 = project("a2", BotChatRole.ASSISTANT)
        read(0)
        read(1, q1)
        assertEquals(emptyList<String>(), read(1, q1, q2))
        assertEquals(listOf("a1"), read(1, q1, q2, a1))
        assertEquals(listOf("a2"), read(1, q1, q2, a1, a2))
        val a3 = project("a3", BotChatRole.ASSISTANT)
        val a4 = project("a4", BotChatRole.ASSISTANT)
        assertEquals(listOf("a3", "a4"), read(1, q1, q2, a1, a2, a3, a4))
    }

    @Test
    fun aBotAnswerIsReadWhileTheNextOneIsStillBeingWritten() {
        val q1 = bot("q1", BotChatRole.USER, BotMessagePhase.DONE)
        val q2 = bot("q2", BotChatRole.USER, BotMessagePhase.DONE)
        val writing = bot("a2", BotChatRole.ASSISTANT, BotMessagePhase.PENDING)
        val first = bot("a1", BotChatRole.ASSISTANT, BotMessagePhase.PASS1)
        assertEquals(emptyList<String>(), botAnswers(listOf(q1, first, q2, writing)).map { it.id })
        val done = first.copy(phase = BotMessagePhase.DONE)
        assertEquals(listOf("a1"), botAnswers(listOf(q1, done, q2, writing)).map { it.id })
        val unfinished = first.copy(phase = BotMessagePhase.UNKNOWN, isFinal = false)
        assertEquals(emptyList<String>(), botAnswers(listOf(q1, unfinished)).map { it.id })
    }

    @Test
    fun twoNewAnswersAreQueuedOneAfterTheOther() {
        val (speaker, engine) = readySpeaker()
        reader(speaker)
        compose.runOnIdle { answers = listOf(old, new, SpokenAnswer("a3", "그다음 답")) }
        compose.waitForIdle()
        assertEquals(listOf("새 답", "그다음 답"), engine.spokenTextList)
        assertEquals(TextToSpeech.QUEUE_ADD, engine.queueMode)
    }

    @Test
    fun comparisonsSurviveWhileTagsAreDropped() {
        assertEquals(
            "지연이 < 100ms예요. 둘째 문장이에요. 처리량은 > 50이에요.",
            speechText("지연이 < 100ms예요.\n둘째 문장이에요. 처리량은 > 50이에요."),
        )
        assertEquals("a < b이고 c -> d예요. a <b && c> d", speechText("`a < b`이고 `c -> d`예요. a <b && c> d"))
        assertEquals("목록은 List<String>이에요.", speechText("목록은 `List<String>`이에요."))
        assertEquals("줄 바꿈 링크", speechText("<!-- 메모 -->줄<br/>바꿈 <a href=\"https://example.com\">링크</a>"))
    }

    @Test
    fun thinkingWithoutAnOpeningTagOrWithAnOpenFenceIsNotSpoken() {
        assertEquals("답이에요.", speechText("따져 봄. 더 따져 봄.</think>답이에요."))
        assertEquals("답이에요.", speechText("<think>\n```\nrm x\n</think>\n답이에요."))
        assertEquals("답이에요.", speechText("```\nrm x\n</thinking>답이에요."))
        assertEquals("앞 답이에요.", speechText("앞 <think>따져 봄</think> 답이에요."))
        assertEquals("예시예요. 끝이에요.", speechText("예시예요.\n```\n</think>\n```\n끝이에요."))
        assertEquals(
            "앞이에요. 뒤예요.",
            speechText("앞이에요.\n````markdown\n```xml\n</think>\n```\n````\n뒤예요."),
        )
        assertEquals(
            "앞이에요. 뒤예요.",
            speechText("앞이에요.\n~~~~~\n~~~\n</thinking>\n~~~\n~~~~~\n뒤예요."),
        )
        assertEquals(
            "앞이에요. 뒤예요.",
            speechText("앞이에요.\n````markdown\n```xml\n    ````\n</think>\nsecret\n```\n````\n뒤예요."),
        )
        assertEquals(
            "앞이에요. 뒤예요.",
            speechText("앞이에요.\n~~~~~\n    ~~~~~\n</thinking>\nsecret\n~~~~~\n뒤예요."),
        )
    }

    @Test
    fun fencedThinkingTagsInBlockquotesAndListsAreIgnoredWhileNormalThinkingIsStripped() {
        val quotedFence = "> 앞\n> ```\n> </think>\n> secret\n> ```\n> 뒤"
        assertEquals("앞 뒤", speechText(quotedFence, ReadAloudScope.FULL))
        assertEquals("앞 뒤", speechText(quotedFence, ReadAloudScope.SUMMARY))

        val listBacktickFence = "- 앞\n  ```\n  </think>\n  secret\n  ```\n- 뒤"
        assertEquals("앞 뒤", speechText(listBacktickFence, ReadAloudScope.FULL))
        assertEquals("앞 뒤", speechText(listBacktickFence, ReadAloudScope.SUMMARY))

        val listTildeFence = "- 앞\n  ~~~\n  </think>\n  secret\n  ~~~\n- 뒤"
        assertEquals("앞 뒤", speechText(listTildeFence, ReadAloudScope.FULL))
        assertEquals("앞 뒤", speechText(listTildeFence, ReadAloudScope.SUMMARY))

        val orderedListIndentedFence = "1. 앞\n    ```\n    </think>\n    secret\n    ```\n2. 뒤"
        assertEquals("앞 뒤", speechText(orderedListIndentedFence, ReadAloudScope.FULL))

        assertEquals(
            "앞 뒤",
            speechText("앞 <THINK>\n여러 줄 생각\n</THINK> 뒤"),
        )
        assertEquals(
            "답이에요.",
            speechText("열리지 않은 생각\n</THINKING>답이에요."),
        )
        assertEquals(
            "앞 </think> 뒤",
            speechText("앞 `</think>` 뒤"),
        )
        val sameLineListFence = "앞\n- ```\n  </THINK>\n  secret\n    ```\n뒤"
        assertEquals("앞 뒤", speechText(sameLineListFence, ReadAloudScope.FULL))
        assertEquals("앞 뒤", speechText(sameLineListFence, ReadAloudScope.SUMMARY))
        assertEquals(
            "앞",
            speechText("앞\n<think>\n`</THINK>`\nsecret", ReadAloudScope.FULL),
        )
    }

    private fun project(id: String, role: BotChatRole, error: Boolean = false) =
        ProjectSessionMessage(id, role, id, isError = error)

    private fun bot(id: String, role: BotChatRole, phase: BotMessagePhase) =
        BotChatMessage(messageId = id, conversationId = "c", seq = 0, role = role, content = id, phase = phase)

    @Test
    fun failedAnswersAndOpenQuestionsHaveNothingToRead() {
        val asked = project("q", BotChatRole.USER)
        val error = project("e", BotChatRole.SYSTEM, error = true)
        val question = project("uq", BotChatRole.ASSISTANT)
            .copy(userQuestion = SessionUserQuestion("r1", "in_progress", persistentListOf()))
        assertEquals(emptyList<String>(), projectAnswers(listOf(asked, error)).map { it.id })
        assertEquals(emptyList<String>(), projectAnswers(listOf(asked, question)).map { it.id })
        assertEquals(listOf("a"), projectAnswers(listOf(asked, project("a", BotChatRole.ASSISTANT), question)).map { it.id })
        assertEquals(emptyList<String>(), botAnswers(listOf(bot("a", BotChatRole.ASSISTANT, BotMessagePhase.FAILED))).map { it.id })
    }

    @Test
    fun codeThinkingTablesAndMarksAreNotSpoken() {
        val markdown = "<think>몰래 따져 봄</think>## 결과\n- **신청 화면**을 [고쳤어요](https://example.com).\n" +
            "```kotlin\nval x = 1\n```\n| 가 | 나 |\n`run`은 그대로예요.\n~~~\nrm -rf\n~~~"
        assertEquals("결과 신청 화면을 고쳤어요. run은 그대로예요.", speechText(markdown))
        assertEquals("앞 설명", speechText("앞 설명\n```sh\n끝나지 않은 코드"))
    }

    @Test
    fun aVeryLongAnswerIsSpokenInPiecesTheDeviceAccepts() {
        val text = "한 문장이에요. ".repeat(900).trim()
        val chunks = spokenChunks(text, 4_000)
        assertTrue(chunks.size > 1)
        assertTrue(chunks.all { it.length <= 4_000 && it.endsWith(".") })
        assertEquals(text, chunks.joinToString(" "))
    }

    @Test
    fun aPieceBreaksAtASentenceEndThenAtASpaceThenByLength() {
        assertEquals(
            listOf("처음 문장이에요.", "파일은 notes.backup.json이에요"),
            spokenChunks("처음 문장이에요. 파일은 notes.backup.json이에요", 24),
        )
        assertEquals(listOf("가나 다라", "마바"), spokenChunks("가나 다라 마바", 5))
        assertEquals(listOf("abc", "def", "gh"), spokenChunks("abcdefgh", 3))
        assertEquals(emptyList<String>(), spokenChunks("   ", 10))
        assertEquals(emptyList<String>(), spokenChunks("abc", 0))
    }

    @Test
    fun nestedFencedIndentedAndPreCodeBlocksAreNotSpoken() {
        val nested = "앞이에요.\n````markdown\n```kotlin\nval secret = 1\n```\n````\n뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(nested))

        val nestedTilde = "앞이에요.\n~~~~~\n~~~\nsecret\n~~~\n~~~~~\n뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(nestedTilde))

        val indented = "앞이에요.\n    val secret = 1\n\tval secret2 = 2\n뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(indented))

        val nestedList = "앞이에요.\n- 항목\n    - 하위 항목"
        assertEquals("앞이에요. 항목 하위 항목", speechText(nestedList))

        val preCode = "앞이에요.\n<pre><code class=\"kotlin\">\nval secret = 1\n</code></pre>\n뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(preCode))

        val unclosedPre = "앞이에요.\n<pre><code>val secret = 1"
        assertEquals("앞이에요.", speechText(unclosedPre))

        val inlineFence = "앞이에요. ```val secret = 1``` 뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(inlineFence))

        val numberedIndentedFence = "1. 예시예요.\n    ```kotlin\n    val secret = 1\n    ```\n뒤예요."
        assertEquals("예시예요. 뒤예요.", speechText(numberedIndentedFence))

        val blockquoteFence = "> 앞이에요.\n> ```\n> rm -rf /\n> ```\n> 뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(blockquoteFence))

        val quotedLineInsidePlainFence = "앞이에요.\n```\n> ```\nval secret = 1\n```\n뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(quotedLineInsidePlainFence))

        val indentedLineInsidePlainFence = "앞이에요.\n```\n    ```\nval secret = 1\n```\n뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(indentedLineInsidePlainFence))

        val indentedTwoSpaceOpeningFence = "앞이에요.\n  ```\n    ```\nval secret = 1\n  ```\n뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(indentedTwoSpaceOpeningFence))

        val blockquoteIndentedCode = "> 앞이에요.\n>     val secret = 1\n> 뒤예요."
        assertEquals("앞이에요. 뒤예요.", speechText(blockquoteIndentedCode))

        val standaloneIndentedListLikeCode = "앞\n\n    - secret: 123\n    - token: 456\n\n뒤"
        assertEquals("앞 뒤", speechText(standaloneIndentedListLikeCode))

        val preWithIndentedClose = "앞\n<pre>\n    </pre>\n뒤"
        assertEquals("앞 뒤", speechText(preWithIndentedClose))

        val indentedLiteralPre = "앞\n    <pre>\n뒤"
        assertEquals("앞 뒤", speechText(indentedLiteralPre))

        val inlineCodePreTag = "앞 `<pre>` 뒤"
        assertEquals("앞 뒤", speechText(inlineCodePreTag))

        val preClosedAndReopenedOnSameLine = "앞\n<pre>\none</pre> 사이 <pre>two\nsecret\n</pre>\n뒤"
        assertEquals("앞 사이 뒤", speechText(preClosedAndReopenedOnSameLine))
    }

    @Test
    fun summaryScopeShortensLongAnswersAndFullKeepsThem() {
        val long = "첫 문장이에요. 둘째 문장이에요. " + "셋째 문장이 이어져요. ".repeat(30)
        assertEquals("첫 문장이에요. 둘째 문장이에요.", speechText(long, ReadAloudScope.SUMMARY))
        assertEquals(long.trim(), speechText(long, ReadAloudScope.FULL))

        val shortThreeSentences = "첫 문장이에요. 둘째 문장이에요. 셋째 문장이에요."
        assertEquals("첫 문장이에요. 둘째 문장이에요.", speechText(shortThreeSentences, ReadAloudScope.SUMMARY))

        val secondSentenceOverLimit = "첫 문장이에요. " + "둘째 문장이 아주 길게 이어집니다 ".repeat(15).trim() + "."
        assertEquals("첫 문장이에요.", speechText(secondSentenceOverLimit, ReadAloudScope.SUMMARY))

        val longFirstSentence = ("가나다라마바사아자차, ".repeat(22)).trim()
        val excerpt = speechText(longFirstSentence, ReadAloudScope.SUMMARY)
        assertTrue(excerpt.length <= ReadAloudScope.SUMMARY.maxChars)
        assertTrue(excerpt.endsWith("..."))
        assertTrue(!excerpt.removeSuffix("...").endsWith(","))
    }

    @Test
    fun pendingSpeechBeforeInitFlushesOnReadyAndCancelsOnStopVoiceFailCloseSwitchAndToggle() {
        val engine1 = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val shadow1 = shadowOf(engine1)
        val speaker1 = Speaker()
        speaker1.attach(engine1)
        speaker1.speak("초기화 전 첫 답")
        speaker1.speak("초기화 전 둘째 답")
        assertEquals(emptyList<String>(), shadow1.spokenTextList)
        speaker1.ready(engine1)
        assertEquals(listOf("초기화 전 첫 답", "초기화 전 둘째 답"), shadow1.spokenTextList)

        val engine2 = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val shadow2 = shadowOf(engine2)
        val speaker2 = Speaker()
        speaker2.attach(engine2)
        speaker2.speak("멈춤으로 취소될 답")
        speaker2.stop()
        speaker2.ready(engine2)
        assertEquals(emptyList<String>(), shadow2.spokenTextList)

        val engine3 = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val shadow3 = shadowOf(engine3)
        val speaker3 = Speaker()
        speaker3.attach(engine3)
        speaker3.speak("음성 입력으로 취소될 답")
        speaker3.listen(true)
        speaker3.ready(engine3)
        assertEquals(emptyList<String>(), shadow3.spokenTextList)

        val engine4 = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val shadow4 = shadowOf(engine4)
        val speaker4 = Speaker()
        speaker4.attach(engine4)
        speaker4.speak("초기화 실패로 취소될 답")
        speaker4.fail(engine4)
        speaker4.ready(engine4)
        assertEquals(emptyList<String>(), shadow4.spokenTextList)

        val engine5 = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val shadow5 = shadowOf(engine5)
        val speaker5 = Speaker()
        speaker5.attach(engine5)
        speaker5.speak("닫힘으로 취소될 답")
        speaker5.close()
        speaker5.ready(engine5)
        assertEquals(emptyList<String>(), shadow5.spokenTextList)

        val engine6 = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val shadow6 = shadowOf(engine6)
        val speaker6 = Speaker()
        speaker6.attach(engine6)
        reader(speaker6)
        compose.runOnIdle { answers = listOf(old, new) }
        compose.waitForIdle()
        compose.runOnIdle { conversation = "c2" }
        compose.waitForIdle()
        speaker6.ready(engine6)
        assertEquals(emptyList<String>(), shadow6.spokenTextList)
    }

    @Test
    fun disablingReadAloudBeforeInitCancelsPendingSpeech() {
        val engine = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val shadow = shadowOf(engine)
        val speaker = Speaker()
        speaker.attach(engine)
        reader(speaker)
        compose.runOnIdle { answers = listOf(old, new) }
        compose.waitForIdle()
        compose.runOnIdle { prefs = DevicePrefsState(readAloud = false) }
        compose.waitForIdle()
        speaker.ready(engine)
        assertEquals(emptyList<String>(), shadow.spokenTextList)
    }

    @Test
    fun blankOrCodeOnlyAnswersSpeakNothingAndClosedSpeakerIgnoresLateInit() {
        assertEquals("", speechText(""))
        assertEquals("", speechText("   \n\t  "))
        assertEquals("", speechText("```kotlin\nval x = 1\n```"))

        val engine = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val shadow = shadowOf(engine)
        val speaker = Speaker()
        speaker.attach(engine)
        speaker.close()
        speaker.ready(engine)
        speaker.speak("닫힌 뒤에는 읽지 않아요")
        assertNull(shadow.lastSpokenText)
    }

    @Test
    fun failingTtsReleasesEngineAndDoesNotQueueLaterSpeech() {
        val failedEngine = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val failedShadow = shadowOf(failedEngine)
        val speaker = Speaker()
        speaker.attach(failedEngine)
        speaker.speak("실패 전 대기")
        speaker.fail(failedEngine)
        assertTrue(failedShadow.isShutdown)

        speaker.speak("실패 뒤 첫 답")
        speaker.speak("실패 뒤 둘째 답")
        speaker.ready(failedEngine)
        assertEquals(emptyList<String>(), failedShadow.spokenTextList)

        val replacementEngine = TextToSpeech(RuntimeEnvironment.getApplication()) {}
        val replacementShadow = shadowOf(replacementEngine)
        speaker.attach(replacementEngine)
        speaker.ready(replacementEngine)
        assertEquals(emptyList<String>(), replacementShadow.spokenTextList)

        speaker.speak("새 엔진 뒤 답")
        assertEquals(listOf("새 엔진 뒤 답"), replacementShadow.spokenTextList)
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
    private var answers by mutableStateOf(emptyList<SpokenAnswer>())
    private var conversation by mutableStateOf("c1")
    private var prefs by mutableStateOf(DevicePrefsState(readAloud = true))

    private fun reader(speaker: Speaker) {
        compose.setContent {
            ReadFinishedAnswers(
                screen = "s", conversation = conversation, loaded = epoch > 0, loadEpoch = epoch,
                stopped = false, answers = answers, prefs = prefs, speaker = speaker,
            )
        }
        compose.runOnIdle {
            epoch = 1
            answers = listOf(old)
        }
        compose.waitForIdle()
    }

    @Test
    fun theReaderSpeaksOnceAndStopsWhenTurnedOffOrLeft() {
        val (speaker, engine) = readySpeaker()
        reader(speaker)
        assertNull(engine.lastSpokenText)
        compose.runOnIdle { answers = listOf(old, new) }
        compose.waitForIdle()
        assertEquals("새 답", engine.lastSpokenText)

        compose.runOnIdle { conversation = "c2" }
        compose.waitForIdle()
        assertTrue(engine.isStopped)

        compose.runOnIdle { prefs = DevicePrefsState(readAloud = false) }
        compose.runOnIdle { answers = listOf(old, new, SpokenAnswer("a3", "꺼진 뒤의 답")) }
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
