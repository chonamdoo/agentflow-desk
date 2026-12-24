package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.AfActionChoice
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkActionMapperTest {
    private fun key(raw: String) = WorkActionMapper.actionKey(Json.parseToJsonElement(raw).jsonObject)

    private fun map(raw: String) = WorkActionMapper.map(Json.parseToJsonElement(raw).jsonArray)

    @Test
    fun theKeyIsTheServersIdentityOfTheAction() {
        assertEquals(
            """["approve","tok-1",null,null,null,["continue","--run","r1","--approve","tok-1"]]""",
            key("""{"op":"approve","label":"승인","approval_id":"tok-1","argv":["continue","--run","r1","--approve","tok-1"]}"""),
        )
        assertEquals(
            """["spec_approve",null,"t",3,null,["spec","approve","--worktree","/작업/a \"b\"\\c"]]""",
            key("""{"op":"spec_approve","token":"t","rev":3,"argv":["spec","approve","--worktree","/작업/a \"b\"\\c"]}"""),
        )
        assertEquals("""["decide",null,null,null,"d1",null]""", key("""{"op":"decide","decision":"d1","choices":[]}"""))
        assertEquals(
            """["decide",null,null,null,"d1",["decision","answer","--worktree","w","--run","r1","--id","d1","--text-stdin"],"text"]""",
            key("""{"op":"decide","decision":"d1","input":"text","argv":["decision","answer","--worktree","w","--run","r1","--id","d1","--text-stdin"]}"""),
        )
    }

    @Test
    fun actionsTheServerWouldRefuseHaveNoKey() {
        listOf(
            """{"op":"merge","argv":["merge"]}""",
            """{"op":"approve"}""",
            """{"op":"approve","argv":[]}""",
            """{"op":"approve","argv":["continue",""]}""",
            """{"op":"approve","argv":["continue"],"approval_id":7}""",
            """{"op":"approve","argv":["continue"],"rev":"3"}""",
            """{"op":"decide"}""",
            """{"op":"decide","decision":""}""",
            """{"op":"decide","decision":"d1","input":"file"}""",
            """{"op":"decide","decision":"d1","input":"text","argv":["decision","answer"]}""",
            """{"op":"approve","input":"text","argv":["continue"]}""",
        ).forEach { assertNull(it, key(it)) }
    }

    @Test
    fun anActionThisAppCannotSendStaysInTheListWithoutAKey() {
        val actions = map(
            """[
              7,
              {"op":"merge","argv":["merge"]},
              {"op":"decide","label":"고르기","decision":"d1","question":"어느 쪽?","choices":[
                {"label":"안전하게","argv":["decision","answer"]},
                {"label":"빠르게","value":"fast","argv":["decision","answer"]},
                {"label":"","argv":["x"]},
                {"label":"argv 없음"}
              ]}
            ]""",
        )
        assertEquals(listOf(1, 2), actions.map { it.index })
        assertEquals("머지", actions.first().label)
        assertNull(actions.first().actionKey)
        assertTrue(!actions.first().isSendable)
        val decide = actions.last()
        assertTrue(decide.isSendable)
        assertEquals(2, decide.index)
        assertEquals("고르기", decide.label)
        assertEquals("어느 쪽?", decide.question)
        assertEquals(
            listOf(
                AfActionChoice("안전하게", """["안전하게",null,["decision","answer"]]"""),
                AfActionChoice("빠르게", """["빠르게","fast",["decision","answer"]]"""),
            ),
            decide.choices,
        )
        assertTrue(!decide.takesText)
    }
}
