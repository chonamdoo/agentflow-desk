package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.AfActionChoice
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.PrimaryUiLabels
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

object WorkActionMapper {
    private const val DECIDE = "decide"
    private const val TEXT_INPUT = "text"
    private val OPS = setOf("approve", "spec_approve", "spec_confirm", DECIDE)
    private val TEXT_ANSWER_ARGV =
        listOf("decision", "answer", "--worktree", null, "--run", null, "--id", null, "--text-stdin")

    fun map(actions: List<JsonElement>): List<AfActionRef> = actions.mapIndexedNotNull { index, element ->
        val action = element as? JsonObject ?: return@mapIndexedNotNull null
        val op = action.filledText("op") ?: return@mapIndexedNotNull null
        val key = actionKey(action) ?: return@mapIndexedNotNull null
        AfActionRef(
            index = index,
            op = op,
            label = label(action) ?: return@mapIndexedNotNull null,
            actionKey = key,
            question = action.filledText("question"),
            choices = (action["choices"] as? JsonArray).orEmpty().mapNotNull(::choice),
            takesText = action.filledText("input") == TEXT_INPUT,
        )
    }

    fun label(element: JsonElement): String? {
        val action = element as? JsonObject ?: return null
        val op = action.filledText("op") ?: return null
        return PrimaryUiLabels.actionOpLabelKo(op, action.filledText("label") ?: action.filledText("decision"))
    }

    fun actionKey(action: JsonObject): String? {
        val op = action.filledText("op")?.takeIf { it in OPS } ?: return null
        val approvalId = action.optional("approval_id", ::isText) ?: return null
        val token = action.optional("token", ::isText) ?: return null
        val rev = action.optional("rev", ::isNumber) ?: return null
        val decision = action.optional("decision", ::isFilledText) ?: return null
        val argv = action.optional("argv", ::isArgv) ?: return null
        val input = action.optional("input") { it == JsonPrimitive(TEXT_INPUT) } ?: return null
        if ((if (op == DECIDE) decision else argv) is JsonNull) return null
        val identity = listOf(JsonPrimitive(op), approvalId, token, rev, decision, argv)
        if (input is JsonNull) return JsonArray(identity).toString()
        if (op != DECIDE || !isTextAnswerArgv(argv)) return null
        return JsonArray(identity + input).toString()
    }

    private fun choice(element: JsonElement): AfActionChoice? {
        val choice = element as? JsonObject ?: return null
        val label = choice.filledText("label") ?: return null
        val value = choice.optional("value", ::isText) ?: return null
        val argv = choice["argv"]?.takeIf(::isArgv) ?: return null
        return AfActionChoice(label, JsonArray(listOf(JsonPrimitive(label), value, argv)).toString())
    }

    private fun JsonObject.optional(name: String, isValid: (JsonElement) -> Boolean): JsonElement? {
        val value = this[name] ?: JsonNull
        return value.takeIf { it is JsonNull || isValid(it) }
    }

    private fun JsonObject.filledText(name: String): String? =
        this[name]?.takeIf(::isFilledText)?.let { (it as JsonPrimitive).content }

    private fun isText(value: JsonElement) = value is JsonPrimitive && value.isString

    private fun isFilledText(value: JsonElement) = value is JsonPrimitive && value.isString && value.content.isNotEmpty()

    private fun isNumber(value: JsonElement) =
        value is JsonPrimitive && !value.isString && value.content.toBigDecimalOrNull() != null

    private fun isArgv(value: JsonElement) = value is JsonArray && value.isNotEmpty() && value.all(::isFilledText)

    private fun isTextAnswerArgv(argv: JsonElement): Boolean {
        val words = (argv as? JsonArray)?.map { (it as JsonPrimitive).content } ?: return false
        return words.size == TEXT_ANSWER_ARGV.size &&
            words.zip(TEXT_ANSWER_ARGV).all { (word, expected) -> expected == null || word == expected }
    }
}
