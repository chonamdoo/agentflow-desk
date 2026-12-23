package com.agentflow.mobile.ui.screens

internal data class NamedProject(val id: String, val notice: String?)

internal suspend fun addNamedProject(
    name: String,
    registered: suspend () -> Result<Map<String, String>>,
    add: suspend () -> Result<String>,
    rename: suspend (String, String) -> Result<String>,
): Result<NamedProject> {
    val before = registered().getOrElse {
        return Result.failure(
            IllegalStateException("프로젝트를 추가하지 않았습니다. 등록된 프로젝트 목록을 읽지 못했습니다: ${it.message}", it),
        )
    }
    return add().map { id ->
        val wanted = name.trim()
        val known = before[id]
        val notice = when {
            known == null -> rename(id, wanted).exceptionOrNull()?.let {
                "프로젝트는 추가했습니다. 이름은 저장하지 못했습니다: ${it.message} " +
                    "다시 추가하지 말고 프로젝트 관리의 이름 변경에서 저장하세요."
            }
            known != wanted ->
                "이미 등록된 폴더라서 '$known' 이름을 그대로 둡니다. 바꾸려면 프로젝트 관리의 이름 변경을 쓰세요."
            else -> null
        }
        NamedProject(id, notice)
    }
}
