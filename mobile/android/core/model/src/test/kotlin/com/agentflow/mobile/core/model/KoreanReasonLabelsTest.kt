package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class KoreanReasonLabelsTest {

    @Test
    fun serverErrorsNeverReachTheScreenInEnglish() {
        assertEquals(
            "이 질문을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
            serverErrorMessageKo("request_not_found", "No pending request"),
        )
        assertEquals("이미 끝난 작업이에요.", serverErrorMessageKo("task_already_done", "The work task is already complete"))
        assertEquals("처리하지 못했습니다 (brand_new_code)", serverErrorMessageKo("brand_new_code", "Something broke"))
        assertEquals("이 프로젝트에 답할 권한이 없습니다", serverErrorMessageKo("project_forbidden", "이 프로젝트에 답할 권한이 없습니다"))
        assertNull(serverErrorMessageKo(null, "Something broke"))
        assertNull(serverErrorMessageKo("brand_new_code", " "))
    }

    @Test
    fun aBrowserWallThatIsNoLongerWaitingSaysWhyInKorean() {
        listOf(
            "No run is waiting on a human wall for bot bot-1",
            "Bot run run-1 is in state CANCELLED, not WAITING_HUMAN_WALL",
        ).forEach { sent ->
            assertEquals(
                "이미 끝났거나 기다리는 작업이 없어서 처리하지 못했어요.",
                serverErrorMessageKo("run_state_not_waiting_human_wall", sent),
            )
        }
    }

    @Test
    fun aManualRoomStopIsNotCalledARepetitionStop() {
        fun room(reason: String) = RoomSummary(
            roomId = "r", name = "방", mode = "coordinator", memberCount = 1, turnSeq = 1, maxHops = 4,
            chainStatus = "halted", state = "HALTED_LOOP", haltReason = reason,
        )
        fun card(reason: String) = RoomOwnerCard("c", RoomOwnerCardKind.HALTED_LOOP, reason = reason)

        assertEquals("직접 멈춤", room("manual_halt").stateLabelKo)
        assertEquals("반복 중단", room("duplicate_edge:a->b").stateLabelKo)
        assertEquals("직접 멈춤", card("manual_halt").titleKo)
        assertEquals(RoomOwnerCardKind.HALTED_LOOP.labelKo, card("duplicate_edge:a->b").titleKo)
        listOf(
            "manual_halt",
            "duplicate_edge:bot-a->bot-b",
            "max_hops_exceeded:4",
            "max_bot_visits_exceeded:bot-a",
            "token_budget_exceeded:100",
            "estop_active",
        ).forEach { raw ->
            val shown = card(raw).reasonKo
            assertTrue(shown, shown.endsWith("멈췄습니다."))
            assertFalse(shown, Regex("[a-z_]{4,}").containsMatchIn(shown))
        }
        assertEquals("처리하지 못했습니다 (brand_new_halt)", card("brand_new_halt:bot-a").reasonKo)
        assertEquals("질문 내용", RoomOwnerCard("c", RoomOwnerCardKind.ASK_OWNER, reason = "질문 내용").reasonKo)
    }

    @Test
    fun outcomeCodesBecomeReasonsAndUnknownOnesKeepOnlyTheCode() {
        assertEquals("외부 서비스에 보냈지만 응답을 받지 못했습니다.", PersonalActionReasons.outcomeKo("response_lost"))
        assertEquals("외부 서비스가 오류로 답했습니다 (HTTP 503).", PersonalActionReasons.outcomeKo("provider_http_503"))
        assertEquals("사용자가 거절했습니다.", PersonalActionReasons.outcomeKo("owner_rejected"))
        assertEquals("승인 시간이 지났습니다.", PersonalActionReasons.outcomeKo("approval_expired"))
        assertEquals("작업 내용이 바뀌어 기존 승인이 무효가 되었습니다.", PersonalActionReasons.outcomeKo("approval_invalidated_by_edit"))
        assertEquals("연결 계정이 바뀌어 기존 승인이 무효가 되었습니다.", PersonalActionReasons.outcomeKo("approval_invalidated_by_account_switch"))
        assertEquals("컴퓨터 복원 과정에서 승인이 무효가 되었습니다.", PersonalActionReasons.outcomeKo("restore_voided"))
        assertEquals("컴퓨터 복원 과정에서 실행 결과를 확인하지 못했습니다.", PersonalActionReasons.outcomeKo("restore_uncertain"))
        assertEquals("처리하지 못했습니다 (brand_new_outcome)", PersonalActionReasons.outcomeKo("brand_new_outcome"))
        assertNull(PersonalActionReasons.outcomeKo("ok"))
        assertNull(PersonalActionReasons.outcomeKo(null))
        assertFalse(PersonalActionReasons.refusalKo("source_unavailable").orEmpty().contains("다시"))
    }

    @Test
    fun aRefusedLinkPathSaysWhyInKorean() {
        assertEquals(
            "보안을 위해 심볼릭 링크 경로는 허용되지 않습니다.",
            serverErrorMessageKo("symlink_rejected", "Refusing symlink in vision path: VISION.md"),
        )
    }
}
