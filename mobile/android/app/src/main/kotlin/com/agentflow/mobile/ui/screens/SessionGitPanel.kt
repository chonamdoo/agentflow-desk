package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsCheckbox
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.GitChange
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.PullRequest
import com.agentflow.mobile.domain.repository.SessionPull
import com.agentflow.mobile.domain.repository.checkedOutBranch
import com.agentflow.mobile.viewmodel.GitPart
import com.agentflow.mobile.viewmodel.GitStep
import com.agentflow.mobile.viewmodel.GitWorkState
import com.agentflow.mobile.viewmodel.SessionGitWork

private const val FILES_PER_PAGE = 20
private const val MAX_DIFF_LINES = 400
private const val READ_ONLY_NOTICE = "보기만 권한으로 연결돼 있어 커밋, 푸시, 병합을 할 수 없어요. 컴퓨터에서 권한을 바꿔 주세요."
private const val READ_ONLY_REASON = "보기만 권한이라 할 수 없어요."
private const val OFFLINE_REASON = "연결이 끊겨 지금은 할 수 없어요."
private const val STATUS_REASON = "Git 상태를 불러온 뒤 할 수 있어요."

@Composable
internal fun SessionGitPanel(work: SessionGitWork, writable: Boolean, online: Boolean, defaultBranch: String?) {
    val state by work.state.collectAsStateWithLifecycle()
    val blocked: String? = when {
        !online -> OFFLINE_REASON
        !writable -> READ_ONLY_REASON
        else -> null
    }
    LaunchedEffect(work, online) { if (online) work.open() }
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("Git 상태", modifier = Modifier.weight(1f))
            TextButton({ work.refresh(syncPulls = writable) }, enabled = online && state.running == null && state.loading.isEmpty()) { Text("새로 고침") }
        }
        if (online && !writable) NoticeBox("보기만 할 수 있어요", READ_ONLY_NOTICE)
        when (val status = state.status) {
            Loadable.Idle, Loadable.Loading, is Loadable.Failed -> {
                if (status is Loadable.Failed) NoticeBox("조회 실패", status.message) else if (online) Text("불러오는 중")
                Unavailable("커밋", "git-commit", blocked ?: STATUS_REASON)
                Outcome(state, GitStep.COMMIT)
                Unavailable("작업 브랜치에 푸시", "git-push", blocked ?: STATUS_REASON)
                Outcome(state, GitStep.PUSH)
            }
            is Loadable.Loaded -> {
                val record = status.value
                SettingsRow(record.branch ?: "브랜치 미확인", subtitle = "앞섬 ${record.ahead} · 뒤처짐 ${record.behind}")
                DiffCard(record, state)
                CommitCard(record, state, blocked, work)
                Outcome(state, GitStep.COMMIT)
                PushCard(record, state, blocked, defaultBranch, work::push)
                Outcome(state, GitStep.PUSH)
            }
        }
        state.syncNotice?.let {
            NoticeBox("새 PR을 확인하지 못했어요", it, Modifier.testTag("git-sync-notice"), emphasized = false)
        }
        PullCard(state, blocked, online, work::merge)
        Outcome(state, GitStep.MERGE)
    }
}

@Composable
private fun Outcome(state: GitWorkState, step: GitStep) {
    val outcome = state.outcome?.takeIf { it.step == step } ?: return
    NoticeBox(
        title = outcome.title,
        body = outcome.detail,
        modifier = Modifier.testTag("git-outcome-${step.name.lowercase()}").semantics { liveRegion = LiveRegionMode.Polite },
        tone = if (outcome.succeeded) NoticeTone.INFO else NoticeTone.DANGER,
        icon = if (outcome.succeeded) DsIcons.Check else null,
    )
}

@Composable
private fun Reason(text: String?) {
    if (text != null) Text(text, style = MaterialTheme.typography.bodyMedium, color = AgentFlowTokens.colors.fg3)
}

@Composable
private fun Unavailable(label: String, tag: String, reason: String) {
    PrimaryActionButton(
        label = label,
        onClick = {},
        modifier = Modifier.fillMaxWidth().testTag(tag),
        enabled = false,
        wrapLabel = true,
    )
    Reason(reason)
}

@Composable
private fun LineCounts(additions: Int, deletions: Int) {
    val tokens = AgentFlowTokens.colors
    Text("+$additions", style = MaterialTheme.typography.labelMedium, color = tokens.diffAdd)
    Text("−$deletions", style = MaterialTheme.typography.labelMedium, color = tokens.diffDel)
}

@Composable
private fun PathText(path: String, modifier: Modifier = Modifier) {
    Text(
        path,
        modifier = modifier,
        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
        color = AgentFlowTokens.colors.fg,
    )
}

@Composable
private fun DiffCard(record: ProjectRecord.Git, state: GitWorkState) {
    var open by rememberSaveable { mutableStateOf(false) }
    var visible by rememberSaveable { mutableIntStateOf(FILES_PER_PAGE) }
    DsCard {
        val files = (state.diff as? Loadable.Loaded)?.value.orEmpty()
        Text("바뀐 파일 ${record.files.size}개${if (record.truncated) " 이상" else ""}", style = MaterialTheme.typography.titleMedium)
        when (val diff = state.diff) {
            Loadable.Idle, Loadable.Loading -> Text("바뀐 내용을 불러오는 중")
            is Loadable.Failed -> NoticeBox("바뀐 내용을 볼 수 없어요", diff.message)
            is Loadable.Loaded -> if (files.isNotEmpty()) {
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    LineCounts(files.sumOf { it.additions }, files.sumOf { it.deletions })
                }
                SecondaryActionButton(
                    label = if (open) "변경 접기" else "변경 보기",
                    onClick = { open = !open },
                    modifier = Modifier.fillMaxWidth().testTag("git-diff-toggle"),
                )
            }
        }
        if (open) {
            files.take(visible).forEachIndexed { index, file -> DiffFile(file, index == 0) }
            MoreButton(visible, files.size) { visible += FILES_PER_PAGE }
        }
    }
}

@Composable
private fun DiffFile(file: RunDiffFile, initiallyOpen: Boolean) {
    var open by rememberSaveable(file.path) { mutableStateOf(initiallyOpen) }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button) { open = !open }
            .heightIn(min = AgentFlowSpacing.s8u)
            .semantics { stateDescription = if (open) "펼침" else "접힘" },
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        PathText(file.path, Modifier.weight(1f))
        LineCounts(file.additions, file.deletions)
        Icon(if (open) DsIcons.ChevronUp else DsIcons.ChevronDown, null)
    }
    if (!open) return
    if (file.lines.isEmpty()) {
        Reason("보여 줄 수 있는 내용이 없는 파일이에요.")
        return
    }
    Column(Modifier.horizontalScroll(rememberScrollState())) {
        file.lines.take(MAX_DIFF_LINES).forEach { DiffLineRow(it) }
    }
    if (file.lines.size > MAX_DIFF_LINES) Reason("… ${file.lines.size - MAX_DIFF_LINES}줄 더 있습니다")
}

@Composable
private fun MoreButton(visible: Int, count: Int, onMore: () -> Unit) {
    if (visible < count) TextButton(onMore) { Text("더 보기 ($visible/$count)") }
}

@Composable
private fun CommitCard(record: ProjectRecord.Git, state: GitWorkState, blocked: String?, work: SessionGitWork) {
    var visible by rememberSaveable { mutableIntStateOf(FILES_PER_PAGE) }
    val included = state.included
    val editable = blocked == null && state.running == null
    val counts = (state.diff as? Loadable.Loaded)?.value.orEmpty().associateBy { it.path }
    DsCard {
        Text("커밋할 파일 ${included.size}/${record.files.size}", style = MaterialTheme.typography.titleMedium)
        if (record.files.isEmpty() && !record.truncated) Text("변경한 파일이 없습니다")
        if (record.truncated) {
            Text("서버에서 일부 변경만 받았습니다.")
            Reason("보이는 파일만 골라 커밋할 수 있어요. 이미 담긴 파일은 여기 안 보여도 함께 커밋돼요.")
        }
        record.files.take(visible).forEach { change ->
            CommitFile(change, state.includes(change), editable && !change.isStaged, counts[change.path]) { work.toggle(change) }
        }
        MoreButton(visible, record.files.size) { visible += FILES_PER_PAGE }
        OutlinedTextField(
            value = state.message,
            onValueChange = work::write,
            label = { Text("무엇을 바꿨나요") },
            placeholder = { Text("예: 신청 마감일 표시") },
            modifier = Modifier.fillMaxWidth().testTag("git-message"),
            readOnly = !editable,
            minLines = 2,
            maxLines = 6,
        )
        PrimaryActionButton(
            label = if (state.running == GitStep.COMMIT) "커밋 중" else "커밋",
            onClick = work::commit,
            modifier = Modifier.fillMaxWidth().testTag("git-commit"),
            enabled = blocked == null && state.canCommit,
        )
        Reason(
            when {
                blocked != null -> blocked
                state.running != null || GitPart.STATUS in state.loading -> null
                included.isEmpty() -> "커밋할 파일이 없어요."
                state.cannotNameFiles -> "하위 폴더에서 시작한 대화라 이미 담긴 파일만 커밋할 수 있어요."
                included.any { it.isConflicted } -> "충돌이 남은 파일도 그대로 커밋돼요. 충돌을 풀었는지 먼저 확인해 주세요."
                state.message.isBlank() -> "무엇을 바꿨는지 써 주세요."
                else -> "${record.checkedOutBranch() ?: "브랜치가 없는 상태"}에 파일 ${included.size}개를 커밋해요."
            },
        )
    }
}

@Composable
private fun CommitFile(change: GitChange, checked: Boolean, enabled: Boolean, counts: RunDiffFile?, onToggle: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .toggleable(checked, enabled = enabled, role = Role.Checkbox) { onToggle() }
            .heightIn(min = AgentFlowSpacing.s8u)
            .testTag("git-file-${change.path}"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        DsCheckbox(checked = checked, enabled = enabled)
        Column(Modifier.weight(1f)) {
            PathText(change.path)
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                Text(
                    changeLabel(change),
                    style = MaterialTheme.typography.labelMedium,
                    color = AgentFlowTokens.colors.fg3,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (counts != null) LineCounts(counts.additions, counts.deletions)
            }
        }
    }
}

private fun changeLabel(change: GitChange): String {
    if (change.isConflicted) return "충돌이 남아 있어요"
    val label = when {
        '?' in change.status || 'A' in change.status -> "새 파일"
        'D' in change.status -> "지운 파일"
        'R' in change.status -> "이름을 바꾼 파일"
        else -> "바뀐 파일"
    }
    return when {
        change.isPartlyStaged -> "$label · 담은 부분만 커밋돼요. 담지 않은 변경은 남아요."
        change.isStaged -> "$label · 이미 담겨 있어 함께 커밋돼요"
        else -> label
    }
}

@Composable
private fun PushCard(
    record: ProjectRecord.Git,
    state: GitWorkState,
    blocked: String?,
    defaultBranch: String?,
    onPush: (String) -> Unit,
) {
    val branch = record.checkedOutBranch()
    val base = (record.baseBranch ?: defaultBranch)?.removePrefix("origin/")?.takeIf { it.isNotBlank() }
    val enabled = blocked == null && state.canPush
    DsCard {
        Text("푸시", style = MaterialTheme.typography.titleMedium)
        KeyValueRow("보낼 브랜치", branch ?: "없음", wrapValue = true)
        KeyValueRow(
            "받는 곳",
            if (branch == null) "없음" else listOfNotNull(branch, base).distinct().joinToString(" 또는 ") { "origin/$it" },
            wrapValue = true,
        )
        KeyValueRow("보낼 커밋", if (record.ahead > 0) "${record.ahead}개" else "앞선 커밋 없음", wrapValue = true)
        KeyValueRow("커밋 안 한 파일", "${record.files.size}개", wrapValue = true)
        if (record.ahead == 0) Reason("한 번도 올리지 않은 브랜치는 보낼 커밋 수가 보이지 않아요.")
        if (record.files.isNotEmpty()) Reason("커밋하지 않은 파일은 푸시되지 않아요.")
        PrimaryActionButton(
            label = when {
                state.running == GitStep.PUSH -> "푸시 중"
                branch != null && branch == base -> "$branch 브랜치에 푸시"
                else -> "작업 브랜치에 푸시"
            },
            onClick = { branch?.let(onPush) },
            modifier = Modifier.fillMaxWidth().testTag("git-push"),
            enabled = enabled,
            wrapLabel = true,
        )
        if (branch == null || branch != base) {
            SecondaryActionButton(
                label = if (base == null) "기준 브랜치에 푸시" else "${base}에 바로 푸시",
                onClick = { base?.let(onPush) },
                modifier = Modifier.fillMaxWidth().testTag("git-push-base"),
                enabled = enabled && base != null,
                wrapLabel = true,
            )
        }
        Reason(
            when {
                blocked != null -> blocked
                branch == null -> "브랜치가 없는 상태라 푸시할 수 없어요."
                base == null -> "기준 브랜치를 몰라 작업 브랜치에만 푸시할 수 있어요."
                else -> null
            },
        )
    }
}

@Composable
private fun PullCard(state: GitWorkState, blocked: String?, online: Boolean, onMerge: () -> Unit) {
    when (val loaded = state.pull) {
        Loadable.Idle, Loadable.Loading, is Loadable.Failed -> {
            if (loaded is Loadable.Failed) NoticeBox("PR을 볼 수 없어요", loaded.message) else if (online) Text("PR을 불러오는 중")
            Unavailable("병합하기", "git-merge", blocked ?: "PR을 불러온 뒤 할 수 있어요.")
        }
        is Loadable.Loaded -> PullContent(loaded.value, state, blocked, onMerge)
    }
}

@Composable
private fun PullContent(linked: SessionPull, state: GitWorkState, blocked: String?, onMerge: () -> Unit) {
    val pull = linked.pull
    if (pull == null) {
        NoticeBox("연결된 PR이 없어요", linked.notice ?: "이 대화에서 PR을 만들면 여기에 보여요.", emphasized = false)
        Unavailable("병합하기", "git-merge", blocked ?: "병합할 PR이 없어요.")
        return
    }
    var open by rememberSaveable(pull.id) { mutableStateOf(false) }
    var visible by rememberSaveable(pull.id) { mutableIntStateOf(FILES_PER_PAGE) }
    val block = linked.mergeBlock()
    DsCard {
        StatusPill(pullStateLabel(pull, block), pullStateTone(pull, block))
        Text(pull.title, style = MaterialTheme.typography.titleMedium)
        PathText("PR #${pull.number} · ${pull.headBranch} → ${pull.baseBranch}")
        KeyValueRow("검사", checksLabel(pull), wrapValue = true)
        KeyValueRow("리뷰", reviewLabel(pull), wrapValue = true)
        if (pull.linkedIssues.isNotEmpty()) {
            KeyValueRow("닫는 이슈", pull.linkedIssues.joinToString { "#$it" }, wrapValue = true)
        }
        pull.headSha?.let { KeyValueRow("마지막 커밋", it.take(7), wrapValue = true) }
        KeyValueRow(
            "바뀐 파일",
            if (pull.changedFiles > 0) "${pull.changedFiles}개 · +${pull.additions} −${pull.deletions}" else "GitHub에서 읽지 못했어요",
            wrapValue = true,
        )
        PrimaryActionButton(
            label = if (state.running == GitStep.MERGE) "병합 중" else "병합하기",
            onClick = onMerge,
            modifier = Modifier.fillMaxWidth().testTag("git-merge"),
            enabled = blocked == null && state.canMerge,
        )
        Reason(
            when {
                block != null -> block
                blocked != null -> blocked
                else -> "누르면 PR #${pull.number}의 변경을 커밋 하나로 모아(squash) ${pull.baseBranch}에 병합해요."
            },
        )
        if (pull.files.isNotEmpty()) {
            SecondaryActionButton(
                label = if (open) "변경 접기" else "바뀐 파일 ${pull.changedFiles}개 보기",
                onClick = { open = !open },
                modifier = Modifier.fillMaxWidth().testTag("git-pull-files"),
                wrapLabel = true,
            )
        }
        if (open) {
            pull.files.take(visible).forEach { file ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    PathText(file.path, Modifier.weight(1f))
                    LineCounts(file.additions, file.deletions)
                }
            }
            MoreButton(visible, pull.files.size) { visible += FILES_PER_PAGE }
        }
    }
}

private fun pullStateLabel(pull: PullRequest, block: String?): String = when (pull.state) {
    "merged" -> "병합됨"
    "closed" -> "닫힘"
    "draft" -> "초안"
    else -> if (block == null) "병합할 수 있음" else "병합할 수 없음"
}

private fun pullStateTone(pull: PullRequest, block: String?): StatusTone = when {
    pull.state == "merged" -> StatusTone.MERGED
    pull.state == "closed" || pull.state == "draft" -> StatusTone.IDLE
    block == null -> StatusTone.DONE
    else -> StatusTone.NEEDS
}

private fun checksLabel(pull: PullRequest): String {
    val checks = pull.checks
    return when {
        checks.total == 0 -> "검사 없음"
        checks.failed > 0 -> "${checks.total}개 중 ${checks.failed}개 실패"
        checks.pending > 0 -> "${checks.total}개 중 ${checks.pending}개 진행 중"
        checks.state == "success" -> "${checks.total}개 모두 통과"
        else -> "${checks.total}개 중 ${checks.passed}개 통과"
    }
}

private fun reviewLabel(pull: PullRequest): String {
    val decision = when (pull.reviewDecision) {
        "approved" -> "승인됨"
        "changes_requested" -> "고칠 점이 있음"
        "review_required" -> "리뷰 필요"
        else -> if (pull.approvals > 0) "승인 있음" else "리뷰 없음"
    }
    return if (pull.approvals > 0) "$decision · ${pull.approvals}명 승인" else decision
}
