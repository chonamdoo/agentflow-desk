package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.domain.repository.CodingFlow
import com.agentflow.mobile.domain.repository.ProjectPullRequest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

internal object DeliveryMapper {
    private val startRefusals = mapOf(
        "managed_required" to "이 작업 흐름은 관리 모드로만 시작할 수 있습니다. 관리 모드를 쓸 수 없으면 다른 흐름을 골라 주세요.",
        "unknown_composition" to "고른 작업 흐름을 찾지 못했습니다. 작업 흐름을 다시 골라 주세요.",
        "dirty_leader" to "프로젝트에 커밋하지 않은 변경이 있어 시작하지 않았습니다. 커밋한 뒤 다시 시작해 주세요.",
        "detached_head" to "프로젝트가 브랜치를 쓰고 있지 않습니다. 브랜치로 바꾼 뒤 다시 시작해 주세요.",
        "on_hold" to "작업이 멈춰 있어 새로 시작할 수 없습니다. 멈춤을 푼 뒤 다시 시작해 주세요.",
        "at_capacity" to "동시에 실행할 수 있는 작업 수를 모두 쓰고 있습니다. 실행 중인 작업이 끝난 뒤 다시 시작해 주세요.",
        "composition_conflicts_team_pin" to
            "이 프로젝트는 팀이 쓸 흐름을 정해 두었습니다. .agent-flow/team.yaml의 composition을 확인해 주세요.",
    )

    fun codingFlows(body: JsonObject): List<CodingFlow> {
        val kit = body["kit"] as? JsonObject
        val supportsCustom = kit?.text("supportsCustomWorkflows")
        val supportsCustomReport = kit?.text("supportsCustomReportWorkflows")
        return listOf("builtins", "customs").flatMap { key ->
            body.objects(key).mapNotNull { item ->
                val id = item.text("id").ifEmpty { return@mapNotNull null }
                val isCustom = key == "customs"
                val disposition = item.text("disposition")
                val kitBlockedReason = when {
                    isCustom && supportsCustom == "false" ->
                        "이 프로젝트 엔진 버전에서는 사용자 정의 작업 흐름을 시작할 수 없습니다. 프로젝트 엔진을 업데이트해 주세요."
                    isCustom && disposition == "report" && supportsCustomReport == "false" ->
                        "이 프로젝트 엔진 버전에서는 사용자 정의 보고서 작업 흐름을 시작할 수 없습니다(afdesk/12 필요). 프로젝트 엔진을 업데이트해 주세요."
                    else -> ""
                }
                val rawSelectable = item.text("selectable") != "false"
                val rawBlockedReason = item.text("blockedReason")
                CodingFlow(
                    id = id,
                    selector = item.text("selector").ifEmpty { id },
                    label = item.text("label").ifEmpty { id },
                    summary = item.text("summary").ifEmpty { item.text("nodesSummary") },
                    readOnly = item.text("readOnly") == "true",
                    cloneable = item.text("cloneable") == "true",
                    yaml = (item["yaml"] as? JsonPrimitive)?.takeIf { it.isString }?.content.orEmpty(),
                    cloneYaml = (item["cloneYaml"] as? JsonPrimitive)?.takeIf { it.isString }?.content.orEmpty(),
                    sha256 = item.text("sha256"),
                    valid = item.text("valid") != "false",
                    selectable = rawSelectable && kitBlockedReason.isEmpty(),
                    blockedReason = rawBlockedReason.ifEmpty { kitBlockedReason },
                )
            }
        }
    }

    fun pullRequests(body: JsonObject): List<ProjectPullRequest> = body.objects("prs").mapNotNull(::pullRequest)

    fun pullRequest(item: JsonObject): ProjectPullRequest? {
        val id = item.text("id").ifEmpty { return null }
        val checks = item["checks"]
        return ProjectPullRequest(
            id = id,
            number = item.text("number").toIntOrNull() ?: return null,
            title = item.text("title"),
            state = item.text("state"),
            headBranch = item.text("headBranch"),
            baseBranch = item.text("baseBranch"),
            headSha = item.text("headSha"),
            checks = when (checks) {
                is JsonObject -> listOf("state", "status", "conclusion").map { checks.text(it) }.firstOrNull { it.isNotEmpty() }.orEmpty()
                is JsonPrimitive -> checks.takeIf { it !is JsonNull }?.content.orEmpty()
                else -> ""
            },
            mergeable = item.text("mergeable"),
        )
    }

    fun startRefusal(body: JsonObject): String? {
        val code = body.text("code")
        if (code.isEmpty() || code == "0") return null
        return explainStart(body) ?: "작업을 시작하지 못했습니다 (종료 코드 $code)."
    }

    fun refusalMessage(status: Int, raw: String?): String {
        val body = raw?.let { runSuspendCatching { Json.parseToJsonElement(it) as? JsonObject }.getOrNull() }
        if (body != null) {
            explainStart(body)?.let { return it }
            val error = body["error"] as? JsonObject
            if (error?.text("code") == "composition_invalid") {
                return "작업 흐름 내용이 올바르지 않습니다: ${error.text("message")}"
            }
            val message = serverErrorMessageKo(error?.text("code"), error?.text("message").orEmpty()).orEmpty()
            if (message.isNotBlank()) return message
        }
        return if (status == 403) "이 기기에는 권한이 없습니다." else "요청을 처리하지 못했습니다 (HTTP $status)."
    }

    private fun explainStart(body: JsonObject): String? {
        val refused = body.text("stdout").lines().asReversed().firstNotNullOfOrNull { line ->
            runSuspendCatching { Json.parseToJsonElement(line) as? JsonObject }.getOrNull()?.text("refused")?.ifEmpty { null }
        }
        startRefusals[refused]?.let { return it }
        val diagnostic = body["diagnostic"] as? JsonObject ?: return null
        startRefusals[diagnostic.text("code")]?.let { return it }
        val finding = diagnostic.objects("errors").firstOrNull()?.text("message").orEmpty()
        return finding.ifEmpty { diagnostic.text("message") }.ifEmpty { null }
    }

    private fun JsonObject.objects(key: String): List<JsonObject> =
        (this[key] as? JsonArray).orEmpty().mapNotNull { it as? JsonObject }

    private fun JsonObject.text(key: String): String =
        (this[key] as? JsonPrimitive)?.takeIf { it !is JsonNull }?.contentOrNull?.trim().orEmpty()
}
