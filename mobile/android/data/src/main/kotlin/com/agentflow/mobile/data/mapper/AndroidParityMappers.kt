package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.BotChecklistItem
import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.core.model.BotDashboardConfirmReceipt
import com.agentflow.mobile.core.model.BotDashboardConfirmed
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardDeleteReceipt
import com.agentflow.mobile.core.model.BotDashboardEvidence
import com.agentflow.mobile.core.model.BotDashboardFreshness
import com.agentflow.mobile.core.model.BotDashboardLayout
import com.agentflow.mobile.core.model.BotDashboardMetric
import com.agentflow.mobile.core.model.BotDashboardMilestone
import com.agentflow.mobile.core.model.BotDashboardPreview
import com.agentflow.mobile.core.model.BotDashboardPreviewReceipt
import com.agentflow.mobile.core.model.BotDashboardRestoreReceipt
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStarterQuestion
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.core.model.BotMemoryForgetReceipt
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotMemoryReceipt
import com.agentflow.mobile.core.model.BotPageBlock
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.HtmlPreviewNode
import com.agentflow.mobile.core.model.HtmlResultPreview
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneFile
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.ProjectAddReceipt
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.SecurityWarningText
import com.agentflow.mobile.core.model.SessionCompactReceipt
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.core.network.dto.BotPageBundleResponseDto
import com.agentflow.mobile.core.network.dto.BotPageDto
import com.agentflow.mobile.core.network.dto.BotPagesResponseDto
import com.agentflow.mobile.core.network.dto.ChecklistResponseDto
import com.agentflow.mobile.core.network.dto.CompactReceiptDto
import com.agentflow.mobile.core.network.dto.DashboardConfirmReceiptDto
import com.agentflow.mobile.core.network.dto.DashboardConfirmedDto
import com.agentflow.mobile.core.network.dto.DashboardDecisionDto
import com.agentflow.mobile.core.network.dto.DashboardDeleteResponseDto
import com.agentflow.mobile.core.network.dto.DashboardEvidenceDto
import com.agentflow.mobile.core.network.dto.DashboardMetricDto
import com.agentflow.mobile.core.network.dto.DashboardMetricsResponseDto
import com.agentflow.mobile.core.network.dto.DashboardMilestoneDto
import com.agentflow.mobile.core.network.dto.DashboardPreviewDto
import com.agentflow.mobile.core.network.dto.DashboardPreviewResponseDto
import com.agentflow.mobile.core.network.dto.DashboardResponseDto
import com.agentflow.mobile.core.network.dto.DashboardRestoreResponseDto
import com.agentflow.mobile.core.network.dto.DashboardStarterDto
import com.agentflow.mobile.core.network.dto.MemoryForgetReceiptDto
import com.agentflow.mobile.core.network.dto.MemoryListResponseDto
import com.agentflow.mobile.core.network.dto.MemoryNoteDto
import com.agentflow.mobile.core.network.dto.MemoryReceiptDto
import com.agentflow.mobile.core.network.dto.ProjectAddReceiptDto
import com.agentflow.mobile.core.network.dto.SessionToolApprovalDto
import com.agentflow.mobile.core.network.dto.SessionToolApprovalsListDto
import com.agentflow.mobile.core.network.dto.ToneResponseDto
import com.agentflow.mobile.domain.repository.ParityFailureException
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull

object AndroidParityMappers {

    private fun invalid(message: String, code: String = "invalid_response"): Nothing =
        throw ParityFailureException(code = code, message = message)

    private fun requireText(value: String?, field: String): String =
        value?.trim()?.takeIf { it.isNotEmpty() } ?: invalid("응답에 필수 값($field)이 없습니다.")

    private fun requirePresent(value: String?, field: String): String =
        value ?: invalid("응답에 필수 값($field)이 없습니다.")

    private fun <T> requireValue(value: T?, field: String): T =
        value ?: invalid("응답에 필수 값($field)이 없습니다.")

    fun mapTone(dto: ToneResponseDto, expectedBotId: String): BotToneSnapshot {
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        val tone = dto.tone?.let { file ->
            BotToneFile(
                fileName = requireText(file.fileName, "tone.fileName"),
                content = requirePresent(file.content, "tone.content"),
                sha256 = requireText(file.sha256, "tone.sha256"),
                bytes = requireValue(file.bytes, "tone.bytes"),
                updatedAt = requireValue(file.updatedAt, "tone.updatedAt"),
            )
        }
        return BotToneSnapshot(
            botId = botId,
            tone = tone,
            canMutateOnMobile = false,
            mutationBlockedCode = "owner_approval_required",
            mutationBlockedReason = "말투 파일 변경은 데스크톱 소유자 또는 SSH 연결에서만 가능합니다.",
        )
    }

    fun mapPage(dto: BotPageDto, expectedBotId: String): BotPageSummary {
        val botId = requireText(dto.botId, "page.botId")
        if (botId != expectedBotId) invalid("페이지의 봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        return BotPageSummary(
            pageId = requireText(dto.pageId, "page.pageId"),
            botId = botId,
            title = requirePresent(dto.title, "page.title"),
            sourceKind = requireText(dto.sourceKind, "page.sourceKind"),
            currentVersion = requireValue(dto.currentVersion, "page.currentVersion"),
            visibility = requireText(dto.visibility, "page.visibility"),
            expiresAt = dto.expiresAt,
            revokedAt = dto.revokedAt,
            createdAt = requireValue(dto.createdAt, "page.createdAt"),
            updatedAt = requireValue(dto.updatedAt, "page.updatedAt"),
        )
    }

    fun mapPages(dto: BotPagesResponseDto, expectedBotId: String): List<BotPageSummary> {
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        val list = dto.pages ?: dto.items ?: invalid("응답에 필수 값(pages)이 없습니다.")
        return list.map { mapPage(it, expectedBotId) }
    }

    fun mapPageBundle(
        dto: BotPageBundleResponseDto,
        expectedBotId: String,
        expectedPageId: String,
    ): BotPageBundle {
        val pageDto = requireValue(dto.page, "page")
        val page = mapPage(pageDto, expectedBotId)
        if (page.pageId != expectedPageId) invalid("페이지 식별자가 일치하지 않습니다.", "page_id_mismatch")
        val bundle = requireValue(dto.bundle, "bundle")
        val sourceKind = (bundle["sourceKind"] as? JsonPrimitive)?.contentOrNull?.trim()
            ?.takeIf { it.isNotEmpty() } ?: page.sourceKind
        val blocks = (bundle["blocks"] as? JsonArray).orEmpty().map(::mapPageBlock)
        val safeText = (bundle["htmlSource"] as? JsonPrimitive)?.contentOrNull
            ?: (bundle["content"] as? JsonPrimitive)?.contentOrNull
            ?: (bundle["html"] as? JsonPrimitive)?.contentOrNull
        val htmlPreview = if (sourceKind == "html_subset") {
            mapHtmlPreview(dto.htmlPreview)
        } else {
            null
        }
        return BotPageBundle(
            page = page,
            sourceKind = sourceKind,
            blocks = blocks,
            safeTextPreview = safeText,
            htmlPreview = htmlPreview,
        )
    }

    private fun mapHtmlPreview(obj: JsonObject?): HtmlResultPreview? {
        if (obj == null) return null
        val schema = (obj["schema"] as? JsonPrimitive)?.contentOrNull ?: return null
        if (schema != "afdesk.html-preview/1") return null
        val supported = (obj["supported"] as? JsonPrimitive)?.contentOrNull?.toBooleanStrictOrNull()
            ?: return null
        val strippedCount = (obj["strippedCount"] as? JsonPrimitive)?.intOrNull?.coerceAtLeast(0)
            ?: 0
        val truncated = (obj["truncated"] as? JsonPrimitive)?.contentOrNull?.toBooleanStrictOrNull()
            ?: false
        val unsupportedReason = (obj["unsupportedReason"] as? JsonPrimitive)?.contentOrNull
        val nodes = (obj["nodes"] as? JsonArray).orEmpty().mapNotNull(::mapHtmlPreviewNode)
        return HtmlResultPreview(
            schema = schema,
            supported = supported,
            nodes = nodes,
            strippedCount = strippedCount,
            truncated = truncated,
            unsupportedReason = unsupportedReason,
        )
    }

    private fun mapHtmlPreviewNode(element: kotlinx.serialization.json.JsonElement): HtmlPreviewNode? {
        val obj = element as? JsonObject ?: return null
        val kind = (obj["kind"] as? JsonPrimitive)?.contentOrNull ?: return null
        return when (kind) {
            "heading" -> HtmlPreviewNode.Heading(
                level = (obj["level"] as? JsonPrimitive)?.intOrNull ?: 2,
                text = (obj["text"] as? JsonPrimitive)?.contentOrNull ?: return null,
            )
            "paragraph" -> HtmlPreviewNode.Paragraph(
                text = (obj["text"] as? JsonPrimitive)?.contentOrNull ?: return null,
            )
            "quote" -> HtmlPreviewNode.Quote(
                text = (obj["text"] as? JsonPrimitive)?.contentOrNull ?: return null,
            )
            "code" -> HtmlPreviewNode.Code(
                text = (obj["text"] as? JsonPrimitive)?.contentOrNull ?: return null,
            )
            "list" -> HtmlPreviewNode.ListBlock(
                ordered = (obj["ordered"] as? JsonPrimitive)?.contentOrNull?.toBooleanStrictOrNull()
                    ?: false,
                items = (obj["items"] as? JsonArray).orEmpty().mapNotNull {
                    (it as? JsonPrimitive)?.contentOrNull
                },
            )
            "table" -> HtmlPreviewNode.Table(
                caption = (obj["caption"] as? JsonPrimitive)?.contentOrNull,
                headers = (obj["headers"] as? JsonArray).orEmpty().mapNotNull {
                    (it as? JsonPrimitive)?.contentOrNull
                },
                rows = (obj["rows"] as? JsonArray).orEmpty().mapNotNull { rowEl ->
                    (rowEl as? JsonArray)?.mapNotNull { cellEl ->
                        (cellEl as? JsonPrimitive)?.contentOrNull
                    }
                },
            )
            "divider" -> HtmlPreviewNode.Divider
            else -> null
        }
    }

    private fun mapPageBlock(element: kotlinx.serialization.json.JsonElement): BotPageBlock {
        val obj = element as? JsonObject ?: return BotPageBlock.Unsupported("unknown")
        val kind = ((obj["kind"] ?: obj["type"]) as? JsonPrimitive)?.contentOrNull?.trim()?.lowercase()
            ?: return BotPageBlock.Unsupported("unknown")
        return when (kind) {
            "heading", "title" -> BotPageBlock.Heading(
                text = (obj["text"] as? JsonPrimitive)?.contentOrNull.orEmpty(),
                level = (obj["level"] as? JsonPrimitive)?.intOrNull ?: 2,
            )
            "text", "paragraph", "markdown" -> BotPageBlock.Text(
                text = ((obj["text"] ?: obj["body"] ?: obj["content"]) as? JsonPrimitive)?.contentOrNull.orEmpty(),
            )
            "metric", "kpi" -> BotPageBlock.Metric(
                label = (obj["label"] as? JsonPrimitive)?.contentOrNull.orEmpty(),
                value = (obj["value"] as? JsonPrimitive)?.contentOrNull.orEmpty(),
            )
            "list", "bullets" -> {
                val items = (obj["items"] as? JsonArray).orEmpty().mapNotNull {
                    (it as? JsonPrimitive)?.contentOrNull
                }
                BotPageBlock.BulletList(items)
            }
            "code" -> BotPageBlock.Code(
                language = (obj["language"] as? JsonPrimitive)?.contentOrNull,
                content = ((obj["code"] ?: obj["content"] ?: obj["text"]) as? JsonPrimitive)?.contentOrNull.orEmpty(),
            )
            else -> BotPageBlock.Unsupported(kind)
        }
    }

    fun mapChecklist(
        dto: ChecklistResponseDto,
        expectedBotId: String,
        expectedBlockId: String,
    ): BotChecklistSnapshot {
        val botId = requireText(dto.botId, "botId")
        val blockId = requireText(dto.blockId, "blockId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        if (blockId != expectedBlockId) invalid("체크리스트 블록 식별자가 일치하지 않습니다.", "block_id_mismatch")
        val items = requireValue(dto.items, "items").map { item ->
            BotChecklistItem(
                itemId = requireText(item.itemId, "item.itemId"),
                checked = requireValue(item.checked, "item.checked"),
                updatedAt = requireText(item.updatedAt, "item.updatedAt"),
            )
        }
        return BotChecklistSnapshot(
            botId = botId,
            blockId = blockId,
            conversationId = dto.conversationId,
            items = items,
            isRunDoneTruth = requireValue(dto.isRunDoneTruth, "isRunDoneTruth"),
            createsApproval = requireValue(dto.createsApproval, "createsApproval"),
        )
    }

    private fun mapEvidence(dto: DashboardEvidenceDto): BotDashboardEvidence = BotDashboardEvidence(
        kind = requireText(dto.kind, "evidence.kind"),
        targetId = requireText(dto.targetId, "evidence.targetId"),
        label = requirePresent(dto.label, "evidence.label"),
        verified = requireValue(dto.verified, "evidence.verified"),
    )

    private fun mapStarter(dto: DashboardStarterDto): BotDashboardStarterQuestion =
        BotDashboardStarterQuestion(
            questionId = requireText(dto.questionId, "starter.questionId"),
            label = requirePresent(dto.label, "starter.label"),
            prompt = requirePresent(dto.prompt, "starter.prompt"),
            autoSend = requireValue(dto.autoSend, "starter.autoSend"),
        )

    private fun mapMilestone(dto: DashboardMilestoneDto): BotDashboardMilestone =
        BotDashboardMilestone(
            milestoneId = requireText(dto.milestoneId, "milestone.milestoneId"),
            title = requirePresent(dto.title, "milestone.title"),
            status = requireText(dto.status, "milestone.status"),
            evidenceLinks = requireValue(dto.evidenceLinks, "milestone.evidenceLinks").map(::mapEvidence),
            codingComplete = requireValue(dto.codingComplete, "milestone.codingComplete"),
            completionTruth = requireText(dto.completionTruth, "milestone.completionTruth"),
        )

    private fun mapPreview(dto: DashboardPreviewDto): BotDashboardPreview = BotDashboardPreview(
        layout = BotDashboardLayout(
            goal = requirePresent(dto.goal, "preview.goal"),
            milestones = requireValue(dto.milestones, "preview.milestones").map(::mapMilestone),
            widgets = requireValue(dto.widgets, "preview.widgets"),
            staleAfterSec = requireValue(dto.staleAfterSec, "preview.staleAfterSec"),
            starterQuestions = requireValue(dto.starterQuestions, "preview.starterQuestions").map(::mapStarter),
        ),
        previewSha256 = requireText(dto.previewSha256, "preview.previewSha256"),
        generatedAt = requireValue(dto.generatedAt, "preview.generatedAt"),
        previewOnly = requireValue(dto.previewOnly, "preview.previewOnly"),
        confirmed = requireValue(dto.confirmed, "preview.confirmed"),
        countsAsApproval = requireValue(dto.countsAsApproval, "preview.countsAsApproval"),
    )

    private fun mapConfirmed(dto: DashboardConfirmedDto): BotDashboardConfirmed = BotDashboardConfirmed(
        layout = BotDashboardLayout(
            goal = requirePresent(dto.goal, "confirmed.goal"),
            milestones = requireValue(dto.milestones, "confirmed.milestones").map(::mapMilestone),
            widgets = requireValue(dto.widgets, "confirmed.widgets"),
            staleAfterSec = requireValue(dto.staleAfterSec, "confirmed.staleAfterSec"),
            starterQuestions = requireValue(dto.starterQuestions, "confirmed.starterQuestions").map(::mapStarter),
        ),
        layoutSha256 = requireText(dto.layoutSha256, "confirmed.layoutSha256"),
        version = requireValue(dto.version, "confirmed.version"),
        confirmedAt = requireValue(dto.confirmedAt, "confirmed.confirmedAt"),
        confirmedBy = requirePresent(dto.confirmedBy, "confirmed.confirmedBy"),
        requestId = requirePresent(dto.requestId, "confirmed.requestId"),
        codingComplete = requireValue(dto.codingComplete, "confirmed.codingComplete"),
        completionTruth = requireText(dto.completionTruth, "confirmed.completionTruth"),
    )

    private fun mapMetric(dto: DashboardMetricDto): BotDashboardMetric {
        val freshness = BotDashboardFreshness.fromWire(dto.freshness)
            ?: invalid("알 수 없는 지표 최신 상태입니다.")
        return BotDashboardMetric(
            metricId = requireText(dto.metricId, "metric.metricId"),
            label = requirePresent(dto.label, "metric.label"),
            value = dto.value,
            valueState = requireText(dto.valueState, "metric.valueState"),
            isZero = requireValue(dto.isZero, "metric.isZero"),
            unit = requirePresent(dto.unit, "metric.unit"),
            updatedAt = dto.updatedAt,
            staleAfterSec = requireValue(dto.staleAfterSec, "metric.staleAfterSec"),
            diagnostic = dto.diagnostic,
            freshness = freshness,
            stale = requireValue(dto.stale, "metric.stale"),
        )
    }

    fun mapDecision(dto: DashboardDecisionDto): BotDashboardDecisionItem =
        BotDashboardDecisionItem(
            itemId = requireText(dto.itemId, "decision.itemId"),
            title = requirePresent(dto.title, "decision.title"),
            reason = requirePresent(dto.reason, "decision.reason"),
            status = requireText(dto.status, "decision.status"),
            evidenceLinks = requireValue(dto.evidenceLinks, "decision.evidenceLinks").map(::mapEvidence),
            updatedAt = requireValue(dto.updatedAt, "decision.updatedAt"),
        )

    fun mapDashboard(dto: DashboardResponseDto, expectedBotId: String): BotDashboardSnapshot {
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        val state = BotDashboardStateKind.fromWire(dto.state)
            ?: invalid("알 수 없는 대시보드 상태입니다.")
        val starterQuestions = requireValue(dto.starterQuestions, "starterQuestions").map(::mapStarter)
        val confirmedVersion = requireValue(dto.confirmedVersion, "confirmedVersion")
        val codingComplete = requireValue(dto.codingComplete, "codingComplete")
        val decisionsVersion = dto.decisionsVersion?.trim()?.takeIf { it.isNotEmpty() }
        if (state == BotDashboardStateKind.DELETED) {
            val canRestore = requireValue(dto.canRestore, "canRestore")
            return BotDashboardSnapshot.Deleted(
                botId = botId,
                starterQuestions = starterQuestions,
                confirmedVersion = confirmedVersion,
                codingComplete = codingComplete,
                deletedAt = requireValue(dto.deletedAt, "deletedAt"),
                canRestore = canRestore,
                decisionsVersion = decisionsVersion,
            )
        }
        val freshness = BotDashboardFreshness.fromWire(dto.freshness)
            ?: invalid("알 수 없는 대시보드 최신 상태입니다.")
        return BotDashboardSnapshot.Active(
            botId = botId,
            starterQuestions = starterQuestions,
            confirmedVersion = confirmedVersion,
            codingComplete = codingComplete,
            state = state,
            goal = requirePresent(dto.goal, "goal"),
            milestones = requireValue(dto.milestones, "milestones").map(::mapMilestone),
            preview = dto.preview?.let(::mapPreview),
            confirmed = dto.confirmed?.let(::mapConfirmed),
            confirmedAt = dto.confirmedAt,
            confirmedBy = dto.confirmedBy,
            metrics = requireValue(dto.metrics, "metrics").map(::mapMetric),
            decisionItems = requireValue(dto.decisionItems, "decisionItems").map(::mapDecision),
            pendingApprovalsCount = requireValue(dto.pendingApprovalsCount, "pendingApprovalsCount"),
            staleAfterSec = requireValue(dto.staleAfterSec, "staleAfterSec"),
            lastDataUpdatedAt = dto.lastDataUpdatedAt,
            freshness = freshness,
            stale = requireValue(dto.stale, "stale"),
            completionTruth = requireText(dto.completionTruth, "completionTruth"),
            decisionsVersion = dto.decisionsVersion,
        )
    }

    fun mapDashboardPreviewReceipt(
        dto: DashboardPreviewResponseDto,
        expectedBotId: String,
    ): BotDashboardPreviewReceipt {
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        val requiresExplicitConfirm = requireValue(dto.requiresExplicitConfirm, "requiresExplicitConfirm")
        val runCreated = requireValue(dto.runCreated, "runCreated")
        if (!requiresExplicitConfirm) {
            invalid("미리보기가 명시적 확정 요구 계약과 다릅니다.", "dashboard_preview_contract_invalid")
        }
        if (runCreated) {
            invalid("미리보기 단계에서 실행이 생성될 수 없습니다.", "dashboard_preview_contract_invalid")
        }
        return BotDashboardPreviewReceipt(
            botId = botId,
            preview = mapPreview(requireValue(dto.preview, "preview")),
            confirmedVersion = requireValue(dto.confirmedVersion, "confirmedVersion"),
            requiresExplicitConfirm = requiresExplicitConfirm,
            runCreated = runCreated,
        )
    }

    fun mapDashboardConfirmReceipt(
        dto: DashboardConfirmReceiptDto,
        expectedBotId: String,
    ): BotDashboardConfirmReceipt {
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        val confirmed = mapConfirmed(requireValue(dto.confirmed, "confirmed"))
        return BotDashboardConfirmReceipt(
            botId = botId,
            confirmed = confirmed,
            confirmedVersion = requireValue(dto.confirmedVersion, "confirmedVersion"),
            confirmedAt = requireValue(dto.confirmedAt, "confirmedAt"),
            requestId = requirePresent(dto.requestId, "requestId"),
            idempotentReplay = requireValue(dto.idempotentReplay, "idempotentReplay"),
            codingComplete = requireValue(dto.codingComplete, "codingComplete"),
            completionTruth = requireText(dto.completionTruth, "completionTruth"),
        )
    }

    fun mapDashboardMetrics(
        dto: DashboardMetricsResponseDto,
        expectedBotId: String,
    ): List<BotDashboardMetric> {
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        return requireValue(dto.metrics, "metrics").map(::mapMetric)
    }

    fun mapDashboardDeleteReceipt(
        dto: DashboardDeleteResponseDto,
        expectedBotId: String,
    ): BotDashboardDeleteReceipt {
        val ok = requireValue(dto.ok, "ok")
        if (!ok) invalid("대시보드 삭제가 서버에서 확인되지 않았습니다.", "dashboard_delete_failed")
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        val state = requireText(dto.state, "state")
        if (state != "deleted") invalid("대시보드 삭제 상태가 올바르지 않습니다.", "dashboard_delete_invalid")
        return BotDashboardDeleteReceipt(
            ok = ok,
            botId = botId,
            deletedAt = requireValue(dto.deletedAt, "deletedAt"),
            canRestore = requireValue(dto.canRestore, "canRestore"),
        )
    }

    fun mapDashboardRestoreReceipt(
        dto: DashboardRestoreResponseDto,
        expectedBotId: String,
    ): BotDashboardRestoreReceipt {
        val ok = requireValue(dto.ok, "ok")
        val restored = requireValue(dto.restored, "restored")
        if (!ok || !restored) invalid("대시보드 복구가 서버에서 확인되지 않았습니다.", "dashboard_restore_failed")
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        return BotDashboardRestoreReceipt(
            ok = ok,
            botId = botId,
            restored = restored,
            confirmedVersion = requireValue(dto.confirmedVersion, "confirmedVersion"),
        )
    }

    fun mapMemoryNote(dto: MemoryNoteDto, expectedBotId: String): BotMemoryNote {
        val botId = requireText(dto.botId, "note.botId")
        if (botId != expectedBotId) invalid("메모리의 봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        return BotMemoryNote(
            botId = botId,
            noteId = requireText(dto.noteId, "note.noteId"),
            rev = requireValue(dto.rev, "note.rev"),
            title = requirePresent(dto.title, "note.title"),
            body = requirePresent(dto.body, "note.body"),
            bodySha256 = requireText(dto.bodySha256, "note.bodySha256"),
            provenance = requireText(dto.provenance, "note.provenance"),
            status = requireText(dto.status, "note.status"),
            sourceRunId = dto.sourceRunId,
            sourceTaint = requireValue(dto.sourceTaint, "note.sourceTaint"),
            sourceRef = dto.sourceRef,
            scopeRef = dto.scopeRef,
            pinned = requireValue(dto.pinned, "note.pinned"),
            priority = requireValue(dto.priority, "note.priority"),
            expiresAt = dto.expiresAt,
            createdAt = requireValue(dto.createdAt, "note.createdAt"),
            updatedAt = requireValue(dto.updatedAt, "note.updatedAt"),
            expiryNoticeEmitted = requireValue(dto.expiryNoticeEmitted, "note.expiryNoticeEmitted"),
        )
    }

    fun mapMemoryList(dto: MemoryListResponseDto, expectedBotId: String): List<BotMemoryNote> {
        val botId = requireText(dto.botId, "botId")
        if (botId != expectedBotId) invalid("봇 식별자가 일치하지 않습니다.", "bot_id_mismatch")
        val raw = dto.notes ?: dto.items ?: invalid("응답에 필수 값(notes)이 없습니다.")
        return raw.map { mapMemoryNote(it, expectedBotId) }
    }

    fun mapMemoryReceipt(dto: MemoryReceiptDto, expectedBotId: String): BotMemoryReceipt =
        BotMemoryReceipt(
            note = mapMemoryNote(requireValue(dto.note, "note"), expectedBotId),
            memoryGeneration = requireValue(dto.memoryGeneration, "memoryGeneration"),
        )

    fun mapMemoryForgetReceipt(
        dto: MemoryForgetReceiptDto,
        expectedBotId: String,
        expectedNoteId: String,
    ): BotMemoryForgetReceipt {
        val ok = requireValue(dto.ok, "ok")
        if (!ok) invalid("기억 삭제가 서버에서 확인되지 않았습니다.", "memory_forget_failed")
        val botId = requireText(dto.botId, "botId")
        val noteId = requireText(dto.noteId, "noteId")
        if (botId != expectedBotId || noteId != expectedNoteId) {
            invalid("삭제 대상 식별자가 일치하지 않습니다.", "memory_target_mismatch")
        }
        return BotMemoryForgetReceipt(
            ok = ok,
            botId = botId,
            noteId = noteId,
            tombstoneRev = requireValue(dto.tombstoneRev, "tombstoneRev"),
            forgottenAt = requireValue(dto.forgottenAt, "forgottenAt"),
            memoryGeneration = requireValue(dto.memoryGeneration, "memoryGeneration"),
        )
    }

    fun mapCompactReceipt(
        dto: CompactReceiptDto,
        expectedSessionId: String,
    ): SessionCompactReceipt {
        val ok = requireValue(dto.ok, "ok")
        if (!ok) invalid("세션 압축이 서버에서 확인되지 않았습니다.", "compact_failed")
        val sessionId = requireText(dto.sessionId, "sessionId")
        if (sessionId != expectedSessionId) invalid("세션 식별자가 일치하지 않습니다.", "session_id_mismatch")
        return SessionCompactReceipt(
            ok = ok,
            seq = requireValue(dto.seq, "seq"),
            sessionId = sessionId,
            threadId = requireText(dto.threadId, "threadId"),
            turnId = dto.turnId,
            itemId = dto.itemId,
            status = requireText(dto.status, "status"),
        )
    }

    fun mapToolApproval(
        dto: SessionToolApprovalDto,
        expectedSessionId: String?,
    ): SessionToolApproval {
        val sessionId = requireText(dto.sessionId, "approval.sessionId")
        if (expectedSessionId != null && sessionId != expectedSessionId) {
            invalid("도구 승인의 세션 식별자가 일치하지 않습니다.", "session_id_mismatch")
        }
        return SessionToolApproval(
            approvalId = requireText(dto.approvalId, "approval.approvalId"),
            sessionId = sessionId,
            turnId = requireText(dto.turnId, "approval.turnId"),
            provider = requireText(dto.provider, "approval.provider"),
            requestId = requireText(dto.requestId, "approval.requestId"),
            toolName = requireText(dto.toolName, "approval.toolName"),
            toolInput = dto.toolInput,
            riskLevel = ToolApprovalRiskLevel.fromWire(dto.riskLevel),
            mobileApprovable = requireValue(dto.mobileApprovable, "approval.mobileApprovable"),
            actionHash = requireText(dto.actionHash, "approval.actionHash"),
            status = requireText(dto.status, "approval.status"),
            decision = dto.decision,
            decisionReason = dto.decisionReason,
            decidedBy = dto.decidedBy,
            createdAt = requireText(dto.createdAt, "approval.createdAt"),
            expiresAt = requireText(dto.expiresAt, "approval.expiresAt"),
            decidedAt = dto.decidedAt,
            consumedAt = dto.consumedAt,
            securityWarning = SecurityWarningText.normalizePlainText(dto.securityWarning),
            toolKind = dto.toolKind?.trim()?.takeIf { it.isNotEmpty() },
        )
    }

    fun mapToolApprovals(
        dto: SessionToolApprovalsListDto,
        expectedSessionId: String?,
    ): List<SessionToolApproval> {
        val raw = dto.approvals ?: dto.items ?: invalid("응답에 필수 값(approvals)이 없습니다.")
        return raw.map { mapToolApproval(it, expectedSessionId) }
    }

    fun mapProjectAddReceipt(
        dto: ProjectAddReceiptDto,
        requestedPath: String? = null,
    ): ProjectAddReceipt {
        val timedOut = requireValue(dto.timedOut, "timedOut")
        val code = requireValue(dto.code, "code")
        val stdout = requirePresent(dto.stdout, "stdout")
        val stderr = requirePresent(dto.stderr, "stderr")
        if (timedOut) {
            throw ParityFailureException("project_add_timed_out", "프로젝트 등록 시간이 초과됐습니다.")
        }
        if (code != 0) {
            val detail = stderr.trim().ifBlank { stdout.trim() }.ifBlank { "종료 코드 $code" }
            throw ParityFailureException("project_add_failed", "프로젝트를 등록하지 못했습니다: $detail")
        }
        val registration = requireValue(dto.registration, "registration")
        val project = registration["project"] as? JsonObject
            ?: invalid("등록된 프로젝트 정보가 응답에 없습니다.", "registration_missing")
        val projectId = (project["id"] as? JsonPrimitive)?.contentOrNull?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: invalid("등록된 프로젝트 ID가 응답에 없습니다.", "registration_missing_id")
        val projectPath = (project["path"] as? JsonPrimitive)?.contentOrNull?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?: invalid("등록된 프로젝트 경로가 응답에 없습니다.", "registration_missing_path")
        if (requestedPath != null) {
            val normalizedReq = requestedPath.trim().trimEnd('/').ifEmpty { "/" }
            val normalizedResp = projectPath.trimEnd('/').ifEmpty { "/" }
            if (normalizedResp != normalizedReq) {
                invalid("서버에 등록된 경로($projectPath)가 요청 경로($requestedPath)와 다릅니다.", "registration_path_mismatch")
            }
        }
        val name = (project["name"] as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
        return ProjectAddReceipt(
            code = code,
            stdout = stdout,
            stderr = stderr,
            timedOut = timedOut,
            projectId = projectId,
            projectPath = projectPath,
            projectName = name,
            verifiedInSnapshot = false,
        )
    }

    fun mapGeneralEmptyProjectReceipt(
        dto: ProjectAddReceiptDto,
    ): ProjectAddReceipt {
        if (dto.registration != null) {
            invalid("일반 프로젝트 응답에 registration이 포함될 수 없습니다.", "unexpected_registration")
        }
        if (dto.created != true) {
            invalid("일반 프로젝트 생성 여부를 확인할 수 없습니다.", "project_not_created")
        }
        val project = requireValue(dto.project, "project")
        val projectId = project.id.trim().takeIf { it.isNotEmpty() }
            ?: invalid("등록된 프로젝트 ID가 응답에 없습니다.", "registration_missing_id")
        val projectPath = project.path.trim().takeIf { it.isNotEmpty() }
            ?: invalid("등록된 프로젝트 경로가 응답에 없습니다.", "registration_missing_path")
        if (ProjectMode.fromWire(project.projectMode) != ProjectMode.GENERAL) {
            invalid("일반 프로젝트 용도가 응답과 일치하지 않습니다.", "project_mode_mismatch")
        }
        val name = project.name?.trim()?.takeIf { it.isNotEmpty() }
        return ProjectAddReceipt(
            code = 0,
            stdout = "",
            stderr = "",
            timedOut = false,
            projectId = projectId,
            projectPath = projectPath,
            projectName = name,
            verifiedInSnapshot = false,
            projectMode = ProjectMode.GENERAL,
        )
    }
}
