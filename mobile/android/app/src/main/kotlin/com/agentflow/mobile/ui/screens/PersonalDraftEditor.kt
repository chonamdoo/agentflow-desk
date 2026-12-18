package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.domain.repository.PersonalDraftNotice
import com.agentflow.mobile.domain.repository.PersonalDraftPhase
import com.agentflow.mobile.domain.repository.PersonalDraftState
import com.agentflow.mobile.viewmodel.PersonalAuthority
import com.agentflow.mobile.viewmodel.PersonalGrant

private fun PersonalDraftNotice.text(): String = when (this) {
    PersonalDraftNotice.NO_EXAMPLES -> "저장한 예문이 없어요. 예문을 저장한 뒤 적용해 주세요."
    PersonalDraftNotice.EXAMPLES_CHANGED -> "예문이 바뀌어 적용하지 않았어요. 초안을 유지해요."
    PersonalDraftNotice.UNCONFIRMED -> "적용 결과를 확인하지 못했어요. 다시 적용해 주세요."
    PersonalDraftNotice.EXPIRED -> "이 초안에는 더 이상 말투를 적용할 수 없어요."
    PersonalDraftNotice.UNVERIFIED -> "내용이 그대로인지 확인하지 못해 적용하지 않았어요. 원래 초안을 유지해요."
    PersonalDraftNotice.CANCELLED -> "적용을 취소했어요. 원래 초안을 유지해요."
    PersonalDraftNotice.FAILED, PersonalDraftNotice.RECHECK_FAILED -> "말투를 적용하지 못했어요. 원래 초안을 유지해요."
}

@Composable
private fun DraftStatus(text: String) {
    Text(text, Modifier.semantics { liveRegion = LiveRegionMode.Polite })
}

@Composable
internal fun PersonalDraftSection(authority: PersonalAuthority, grant: PersonalGrant) {
    val draft = authority.state
    DsCard {
        SectionLabel(if (draft == null) "개인 답장 작성" else "개인 답장 초안")
        when {
            draft != null -> DraftFields(authority, grant, draft)
            !authority.opened -> {
                Text("초안을 만들어도 답장은 발송하지 않아요.")
                SecondaryActionButton("답장 초안 작성", { authority.reopen(grant, true) })
            }
            else -> {
                Text("초안 만들기를 누르면 여기에 입력한 내용만 AI 모델에 보내요. 1000자까지 쓸 수 있어요. 답장은 발송하지 않아요.")
                OutlinedTextField(
                    value = authority.input,
                    onValueChange = { authority.type(grant, it) },
                    label = { Text("답장에 담을 내용을 입력하세요") },
                    enabled = !authority.creating,
                    modifier = Modifier.fillMaxWidth(),
                )
                PrimaryActionButton(
                    "초안 만들기",
                    { authority.create(grant) },
                    enabled = authority.idle && grant.session.canRequestDraft(authority.input),
                )
                SecondaryActionButton("작성 닫기", { authority.reopen(grant, false) })
                if (authority.creating) DraftStatus("초안을 만들고 있어요.")
                authority.requestNotice?.let { DraftStatus(it) }
            }
        }
    }
}

@Composable
private fun DraftFields(authority: PersonalAuthority, grant: PersonalGrant, draft: PersonalDraftState) {
    Text("이번만 적용을 누르면 저장한 예문과 이 초안을 AI 모델에 보내요. 답장은 발송하지 않아요. 초안을 직접 고치면 말투를 적용할 수 없어요.")
    OutlinedTextField(
        value = draft.body,
        onValueChange = { authority.edit(grant, draft.version, it) },
        label = { Text("개인 답장 초안") },
        modifier = Modifier.fillMaxWidth(),
    )
    PrimaryActionButton(
        "이번만 적용",
        { authority.apply(grant, draft.version) },
        enabled = authority.idle && draft.phase == PersonalDraftPhase.READY,
    )
    when (draft.phase) {
        PersonalDraftPhase.PENDING -> {
            authority.pendingApply?.let { pending ->
                SecondaryActionButton("적용 취소", { authority.cancelApply(pending) })
            }
            DraftStatus("말투를 적용하고 있어요.")
        }
        PersonalDraftPhase.APPLIED -> {
            SecondaryActionButton("되돌리기", { authority.undo(grant, draft.version) })
            DraftStatus("이 초안에 말투를 적용했어요.")
        }
        else -> draft.notice?.let { DraftStatus(it.text()) }
    }
    SecondaryActionButton("초안 버리고 새로 작성", { authority.reopen(grant, true) })
}
