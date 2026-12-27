package com.agentflow.mobile.ui.components

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

internal sealed interface ComposerDirectoryQuery {
    val prefix: String
    val isSkill: Boolean

    data class Skill(
        override val prefix: String,
        val explicitSkillPrefix: Boolean = false,
    ) : ComposerDirectoryQuery {
        override val isSkill: Boolean = true
    }

    data class File(override val prefix: String) : ComposerDirectoryQuery {
        override val isSkill: Boolean = false
    }

    fun matches(item: ComposerDirectoryItem): Boolean = when (this) {
        is Skill -> {
            if (explicitSkillPrefix) {
                item.isSkill && item.name.contains(prefix, ignoreCase = true)
            } else if (prefix.isEmpty()) {
                true
            } else {
                item.name.contains(prefix, ignoreCase = true) ||
                    (item.isSkill && "skill:".startsWith(prefix, ignoreCase = true))
            }
        }
        is File -> prefix.isEmpty() || item.name.contains(prefix, ignoreCase = true)
    }

    fun inserting(item: ComposerDirectoryItem, text: String): String? {
        val normalizedItem = normalized(item, isSkill = isSkill) ?: return null
        return when (this) {
            is Skill -> {
                if (active(text, allowFiles = false) != this) return null
                if (normalizedItem.isSkill) {
                    "/skill:${normalizedItem.name} "
                } else {
                    "/${normalizedItem.name} "
                }
            }
            is File -> {
                if (active(text, allowFiles = true) != this) return null
                val atIndex = text.lastIndexOf('@')
                if (atIndex < 0) return null
                val token = if (normalizedItem.name.any(Char::isWhitespace)) {
                    "\"${normalizedItem.name}\""
                } else {
                    normalizedItem.name
                }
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
                val explicit = token.startsWith("skill:")
                val prefix = if (explicit) token.removePrefix("skill:") else token
                return Skill(prefix = prefix, explicitSkillPrefix = explicit)
            }
            if (!allowFiles) return null
            val atIndex = text.lastIndexOf('@')
            if (atIndex < 0) return null
            if (atIndex > 0 && !text[atIndex - 1].isWhitespace()) return null
            val tail = text.substring(atIndex + 1)
            if (tail.any(Char::isWhitespace) || tail.contains('"')) return null
            return File(tail)
        }

        fun normalized(item: ComposerDirectoryItem, isSkill: Boolean): ComposerDirectoryItem? {
            val rawKind = item.kind.trim().lowercase().ifEmpty {
                if (isSkill) ComposerDirectoryItem.KIND_SKILL else ComposerDirectoryItem.KIND_FILE
            }
            if (isSkill && rawKind == ComposerDirectoryItem.KIND_FILE) return null
            if (!isSkill && rawKind != ComposerDirectoryItem.KIND_FILE) return null
            val isSkillKind = isSkill && rawKind == ComposerDirectoryItem.KIND_SKILL
            val cleaned = normalizedName(item.name, isSkill = isSkill, isSkillKind = isSkillKind) ?: return null
            return item.copy(
                name = cleaned,
                kind = rawKind,
                description = item.description.trim(),
                provider = ComposerDirectoryTarget.normalizeProviderId(item.provider),
                argumentHint = item.argumentHint?.trim()?.takeIf(String::isNotEmpty),
            )
        }

        private fun normalizedName(raw: String, isSkill: Boolean, isSkillKind: Boolean): String? {
            val cleaned = if (isSkill && isSkillKind && raw.startsWith("skill:")) {
                raw.removePrefix("skill:")
            } else {
                if (isSkill && !isSkillKind && raw.startsWith("skill:")) return null
                raw
            }
            if (cleaned.isEmpty() || cleaned.isBlank()) return null
            if (cleaned.startsWith("/") || cleaned.startsWith("\\")) return null
            if (cleaned.any {
                    it.isISOControl() ||
                        Character.getType(it) == Character.FORMAT.toInt() ||
                        it == '\u0085' ||
                        it == '\u2028' ||
                        it == '\u2029'
                }
            ) {
                return null
            }
            if (cleaned.contains('@') || cleaned.contains('"') || cleaned.contains('\\')) return null
            if (isSkill) {
                val valid = if (isSkillKind) {
                    ComposerDirectoryTarget.isSafeSkillSlug(cleaned)
                } else {
                    ComposerDirectoryTarget.isSafeSlashCommandName(cleaned)
                }
                if (!valid) return null
            } else {
                if (cleaned.first().isWhitespace() || cleaned.last().isWhitespace()) return null
                if (cleaned.split('/').any { it == ".." }) return null
            }
            return cleaned
        }

        fun sanitize(items: List<ComposerDirectoryItem>, isSkill: Boolean): List<ComposerDirectoryItem> {
            val cleaned = items.mapNotNull { normalized(it, isSkill = isSkill) }.distinctBy { it.stableKey }
            if (!isSkill) return cleaned
            return cleaned.sortedBy { if (it.isSkill) 1 else 0 }
        }
    }
}

internal fun ComposerDirectoryTarget.isValidTarget(): Boolean = isValid

internal data class ComposerDirectoryScope(
    val hostId: String,
    val baseUrl: String,
    val pairedAt: Long,
    val target: ComposerDirectoryTarget,
    val skills: Boolean,
    val provider: String? = null,
)

internal class ComposerDirectoryState(
    val scope: ComposerDirectoryScope,
    initialItems: List<ComposerDirectoryItem> = emptyList(),
) {
    private var activeRequest: Any? = null
    var items by mutableStateOf(ComposerDirectoryQuery.sanitize(initialItems, isSkill = scope.skills))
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
            val result = source.read(scope.target, scope.skills, scope.provider)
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
