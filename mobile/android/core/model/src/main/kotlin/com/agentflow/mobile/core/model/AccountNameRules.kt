package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.text.Normalizer
import java.util.Locale
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

sealed interface AccountNameValidation {
    data class Valid(val name: String) : AccountNameValidation
    data class Invalid(val reason: String, val message: String) : AccountNameValidation
}

@Immutable
data class AccountBadgeInput(
    val id: String,
    val alias: String?,
)

@Immutable
data class AccountDisplayEntry(
    val id: String,
    val providerKey: String,
    val alias: String?,
    val displayName: String,
    val badge: String,
)

@Immutable
data class ProviderAccountDirectory(
    val accounts: ImmutableList<ProviderAccountItem> = persistentListOf(),
    val isLoaded: Boolean = false,
) {
    fun accountsFor(provider: String, providers: ProviderDirectory): List<ProviderAccountItem> {
        val targetKey = providers.keyOf(provider)
        if (targetKey.isEmpty()) return emptyList()
        return accounts
            .filter { providers.keyOf(it.provider.wire) == targetKey }
            .sortedWith(
                compareBy<ProviderAccountItem>(
                    { it.priority },
                    { it.defaultDisplayNumber ?: Int.MAX_VALUE },
                    { it.id },
                ),
            )
    }

    fun isHostDefaultAccount(provider: String, accountId: String, providers: ProviderDirectory): Boolean {
        val targetKey = providers.keyOf(provider)
        val cleanId = accountId.trim()
        if (targetKey.isEmpty() || cleanId.isEmpty()) return false
        if (cleanId.equals("default", ignoreCase = true) || cleanId.equals("host", ignoreCase = true)) {
            return true
        }
        val lower = cleanId.lowercase(Locale.ROOT)
        val prefix = when {
            lower.startsWith("host:") -> "host:"
            lower.startsWith("default:") -> "default:"
            lower.startsWith("legacy:") -> "legacy:"
            else -> return false
        }
        val suffix = cleanId.substring(prefix.length).trim()
        if (suffix.isEmpty()) return false
        return providers.keyOf(suffix) == targetKey
    }

    companion object {
        val EMPTY = ProviderAccountDirectory()
    }
}

object AccountNameRules {
    const val LIMIT = 14
    const val FIELD_LABEL = "계정 이름 (필수)"
    const val FIELD_PLACEHOLDER = "예) 업무용"
    const val EMPTY_HINT = "이 계정을 구분할 이름을 14자 이내로 입력해 주세요."
    const val UNKNOWN_LABEL = "계정 미확인"
    const val UNKNOWN_NOTICE = "계정을 확인할 수 없어요. 사용할 계정을 골라 주세요."

    private val spaceRunsRegex = Regex(" +")
    private val latinPrefixRegex = Regex("^[A-Za-z]{2}")
    private val hasLetterOrDigitRegex = Regex("[\\p{L}\\p{N}]")
    private val allowedCharsRegex = Regex("^[\\p{L}\\p{N} _.-]+$")
    private val reservedNameRegex = Regex("^(계정|account) *[0-9]+$", RegexOption.IGNORE_CASE)
    private val sensitivePrefixRegex = Regex("^(sk-|bearer\\s)", RegexOption.IGNORE_CASE)

    fun normalize(raw: String?): String =
        Normalizer.normalize(raw.orEmpty(), Normalizer.Form.NFC)
            .trim()
            .replace(spaceRunsRegex, " ")

    fun mark(raw: String?): String {
        val name = normalize(raw)
        if (name.isEmpty()) return ""
        val prefix = latinPrefixRegex.find(name)?.value
        if (prefix != null) return prefix.uppercase(Locale.ROOT)
        return String(Character.toChars(name.codePointAt(0)))
    }

    fun isReservedName(raw: String?): Boolean {
        val name = normalize(raw)
        return name.isNotEmpty() && reservedNameRegex.matches(name)
    }

    fun isSensitive(raw: String?): Boolean {
        val text = raw?.trim().orEmpty()
        if (text.isEmpty()) return false
        return text.contains('@') ||
            text.contains('/') ||
            text.contains('\\') ||
            text.startsWith("~") ||
            text.contains(":\\") ||
            sensitivePrefixRegex.containsMatchIn(text)
    }

    fun validate(raw: String?, existingNames: Iterable<String>): AccountNameValidation {
        val name = normalize(raw)
        if (name.isEmpty()) {
            return AccountNameValidation.Invalid(
                reason = if (!raw.isNullOrEmpty()) "blank" else "empty",
                message = "계정 이름을 입력해 주세요.",
            )
        }
        if (name.codePointCount(0, name.length) > LIMIT ||
            !hasLetterOrDigitRegex.containsMatchIn(name) ||
            !allowedCharsRegex.matches(name)
        ) {
            return AccountNameValidation.Invalid(
                reason = "invalid",
                message = "글자, 숫자, 공백, 점, 밑줄, 붙임표로 14자까지 입력해 주세요.",
            )
        }
        if (reservedNameRegex.matches(name)) {
            return AccountNameValidation.Invalid(
                reason = "reserved",
                message = "자동으로 붙는 번호 대신 직접 정한 이름을 입력해 주세요.",
            )
        }
        if (isSensitive(name)) {
            return AccountNameValidation.Invalid(
                reason = "sensitive",
                message = "이메일, 경로, 비밀 키처럼 보이는 값은 이름으로 쓸 수 없어요.",
            )
        }
        val lowered = name.lowercase(Locale.ROOT)
        if (existingNames.any { normalize(it).lowercase(Locale.ROOT) == lowered }) {
            return AccountNameValidation.Invalid(
                reason = "duplicate",
                message = "이 서비스에서 이미 쓰는 이름이에요. 다른 이름을 입력해 주세요.",
            )
        }
        return AccountNameValidation.Valid(name)
    }

    fun badges(accounts: List<AccountBadgeInput>): Map<String, String> {
        if (accounts.size < 2) {
            return accounts.associate { it.id to "" }
        }
        val groups = LinkedHashMap<String, MutableList<String>>()
        for (account in accounts) {
            val key = mark(account.alias)
            groups.getOrPut(key) { mutableListOf() }.add(account.id)
        }
        for (ids in groups.values) {
            ids.sort()
        }
        val result = LinkedHashMap<String, String>(accounts.size)
        for (account in accounts) {
            val key = mark(account.alias)
            val ids = groups.getValue(key)
            val index = ids.indexOf(account.id) + 1
            result[account.id] = when {
                key.isEmpty() -> "#$index"
                ids.size == 1 -> key
                else -> "$key$index"
            }
        }
        return result
    }

    fun previewBadge(existing: List<AccountBadgeInput>, candidateName: String): String {
        val candidateId = "\uFFFF__preview__"
        val all = existing + AccountBadgeInput(id = candidateId, alias = candidateName)
        return badges(all)[candidateId].orEmpty()
    }

    fun badgeAlias(item: ProviderAccountItem): String? {
        val alias = item.displayAlias?.let(::normalize)?.takeIf { it.isNotEmpty() && !isSensitive(it) }
        if (alias != null) return alias
        val label = normalize(item.label)
        if (label.isNotEmpty() && !isSensitive(label) && !isReservedName(label)) {
            return label
        }
        return null
    }

    fun aliasForValidation(item: ProviderAccountItem): String? = badgeAlias(item)

    fun displayName(item: ProviderAccountItem, fallbackIndex: Int? = null): String {
        badgeAlias(item)?.let { return it }
        item.defaultDisplayNumber?.let { return "계정 $it" }
        val label = normalize(item.label)
        if (label.isNotEmpty() && !isSensitive(label) && !isReservedName(label)) return label
        return fallbackIndex?.let { "#$it" } ?: "계정"
    }

    fun hintForInput(
        raw: String,
        isComposing: Boolean,
        existingNames: List<String>,
        existingBadgeAccounts: List<AccountBadgeInput>,
    ): Pair<String, Boolean> {
        if (raw.isEmpty()) return EMPTY_HINT to false
        return when (val result = validate(raw, existingNames)) {
            is AccountNameValidation.Invalid -> result.message to true
            is AccountNameValidation.Valid -> {
                val preview = previewBadge(existingBadgeAccounts, result.name)
                if (preview.isNotEmpty()) {
                    "아이콘에 표시할 글자 · $preview" to false
                } else {
                    "이 이름으로 계정을 추가해요." to false
                }
            }
        }
    }
}
