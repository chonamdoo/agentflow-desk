package com.agentflow.mobile.ui.components

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

internal sealed interface ComposerDirectoryQuery {
    val prefix: String
    val isSkill: Boolean

    data class Skill(override val prefix: String) : ComposerDirectoryQuery {
        override val isSkill: Boolean = true
    }

    data class File(override val prefix: String) : ComposerDirectoryQuery {
        override val isSkill: Boolean = false
    }

    fun matches(name: String): Boolean =
        prefix.isEmpty() || name.contains(prefix, ignoreCase = true)

    fun inserting(raw: String, text: String): String? {
        val value = normalized(raw, isSkill = isSkill) ?: return null
        return when (this) {
            is Skill -> {
                if (active(text, allowFiles = false) != this) return null
                "/skill:$value "
            }
            is File -> {
                if (active(text, allowFiles = true) != this) return null
                val atIndex = text.lastIndexOf('@')
                if (atIndex < 0) return null
                val token = if (value.any(Char::isWhitespace)) "\"$value\"" else value
                text.substring(0, atIndex) + "@$token "
            }
        }
    }

    companion object {
        fun active(text: String, allowFiles: Boolean): ComposerDirectoryQuery? {
            if (text.isEmpty()) return null
            val trimmed = text.trimStart()
            if (trimmed.startsWith("/") && trimmed.none(Char::isWhitespace)) {
                val token = trimmed.drop(1)
                val prefix = if (token.startsWith("skill:")) token.removePrefix("skill:") else token
                return Skill(prefix)
            }
            if (!allowFiles) return null
            val atIndex = text.lastIndexOf('@')
            if (atIndex < 0) return null
            if (atIndex > 0 && !text[atIndex - 1].isWhitespace()) return null
            val tail = text.substring(atIndex + 1)
            if (tail.any(Char::isWhitespace) || tail.contains('"')) return null
            return File(tail)
        }

        fun normalized(raw: String, isSkill: Boolean): String? {
            val cleaned = if (isSkill && raw.startsWith("skill:")) raw.removePrefix("skill:") else raw
            if (cleaned.isEmpty() || cleaned.isBlank()) return null
            if (cleaned.startsWith("/") || cleaned.startsWith("\\")) return null
            if (cleaned.any { it.isISOControl() || it == '\u0085' || it == '\u2028' || it == '\u2029' }) return null
            if (cleaned.contains('@') || cleaned.contains('"') || cleaned.contains('\\')) return null
            if (isSkill) {
                if (cleaned.any { it.isWhitespace() || it == '/' }) return null
            } else {
                if (cleaned.first().isWhitespace() || cleaned.last().isWhitespace()) return null
                if (cleaned.split('/').any { it == ".." }) return null
            }
            return cleaned
        }

        fun sanitize(items: List<String>, isSkill: Boolean): List<String> =
            items.mapNotNull { normalized(it, isSkill = isSkill) }.distinct()
    }
}

internal fun ComposerDirectoryTarget.isValidTarget(): Boolean = when (this) {
    ComposerDirectoryTarget.Home -> true
    is ComposerDirectoryTarget.Project -> projectId.isNotBlank()
    is ComposerDirectoryTarget.Session -> sessionId.isNotBlank()
    is ComposerDirectoryTarget.Bot -> botId.isNotBlank()
}

internal data class ComposerDirectoryScope(
    val hostId: String,
    val baseUrl: String,
    val pairedAt: Long,
    val target: ComposerDirectoryTarget,
    val skills: Boolean,
)

internal class ComposerDirectoryState(val scope: ComposerDirectoryScope) {
    private var activeRequest: Any? = null
    var items by mutableStateOf<List<String>>(emptyList())
        private set
    var isLoading by mutableStateOf(false)
        private set
    var hasLoaded by mutableStateOf(false)
        private set
    var hasError by mutableStateOf(false)
        private set

    fun clear() {
        activeRequest = null
        items = emptyList()
        isLoading = false
        hasLoaded = false
        hasError = false
    }

    suspend fun load(source: ComposerDirectorySource) {
        if (source.hostId != scope.hostId ||
            source.baseUrl != scope.baseUrl ||
            source.pairedAt != scope.pairedAt
        ) {
            clear()
            return
        }
        val token = Any()
        activeRequest = token
        isLoading = true
        hasError = false
        try {
            val result = source.read(scope.target, scope.skills)
            currentCoroutineContext().ensureActive()
            if (activeRequest !== token) return
            activeRequest = null
            isLoading = false
            hasLoaded = true
            result.fold(
                onSuccess = { raw ->
                    items = ComposerDirectoryQuery.sanitize(raw, isSkill = scope.skills)
                    hasError = false
                },
                onFailure = {
                    items = emptyList()
                    hasError = true
                },
            )
        } catch (cancelled: CancellationException) {
            if (activeRequest === token) {
                clear()
            }
            throw cancelled
        } catch (_: Throwable) {
            if (activeRequest === token) {
                activeRequest = null
                isLoading = false
                hasLoaded = true
                items = emptyList()
                hasError = true
            }
        }
    }
}
