package com.agentflow.mobile.core.model

data class AfActionRef(
    val index: Int,
    val op: String,
    val label: String,
    val actionKey: String,
    val question: String? = null,
    val choices: List<AfActionChoice> = emptyList(),
    val takesText: Boolean = false,
)

data class AfActionChoice(
    val label: String,
    val choiceKey: String,
)

data class AfActionAnswer(
    val choice: AfActionChoice? = null,
    val text: String? = null,
)
