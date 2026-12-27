package com.agentflow.mobile.core.model

import java.text.Normalizer

object A2UiPolicyText {
    private val approvalSubstrings = listOf(
        "approve", "allow", "grant permission", "install now",
        "승인", "허용", "권한 부여", "권한 허용", "설치 승인", "자동 설치",
    )
    private val approvalExact = setOf("확인", "confirm", "확인하기", "확인했어요", "확인함", "confirmed")
    private val titlePhrases = listOf("nara 검증 요약", "agentflow 검증 요약", "actiondescriptor")
    private val secretSubstrings = listOf(
        "password", "passcode", "passwd", "비밀번호", "비밀 번호", "암호", "패스워드", "card number", "card no",
        "카드번호", "카드 번호", "cvv", "cvc", "secret", "api key", "api_key", "api-key", "token",
        "private key", "private_key", "seed phrase", "주민등록", "인증번호", "보안코드", "인증 번호", "보안 코드",
    )
    private val secretWords = setOf("otp", "pin", "ssn")
    private const val EDGE_PUNCTUATION = ".!?,:;…()[]\"'"

    fun normalize(text: String): String =
        visible(Normalizer.normalize(visible(text), Normalizer.Form.NFKC))
            .lowercase()
            .split(Regex("[\\s\\u00A0\\u1680\\u2000-\\u200A\\u202F\\u205F\\u3000]+"))
            .filter { it.isNotEmpty() }
            .joinToString(" ")

    fun isApprovalLabel(label: String): Boolean {
        val normalized = normalize(label)
        if (approvalSubstrings.any { normalized.contains(it) }) return true
        return normalized.trim { it.isWhitespace() || it in EDGE_PUNCTUATION } in approvalExact
    }

    fun isAuthorityTitle(title: String): Boolean {
        val normalized = normalize(title)
        return titlePhrases.any { normalized.contains(it) }
    }

    fun isSecretHint(text: String): Boolean {
        val normalized = normalize(text)
        return secretSubstrings.any { normalized.contains(it) } ||
            normalized.split(Regex("[^a-z0-9]+")).any { it in secretWords }
    }

    private fun visible(text: String): String {
        val out = StringBuilder(text.length)
        var index = 0
        while (index < text.length) {
            val code = text.codePointAt(index)
            index += Character.charCount(code)
            val control = Character.isISOControl(code) && !Character.isWhitespace(code)
            if (!control && !isInvisible(code)) out.appendCodePoint(code)
        }
        return out.toString()
    }

    private fun isInvisible(code: Int): Boolean =
        code == 0x00AD || code == 0x034F || code == 0x061C || code == 0x070F || code == 0x115F || code == 0x1160 ||
            code in 0x180B..0x180F || code in 0x200B..0x200F || code in 0x2028..0x202E || code in 0x2060..0x206F ||
            code == 0x3164 || code in 0xFE00..0xFE0F || code == 0xFEFF || code == 0xFFA0 ||
            code in 0xE0000..0xE007F || code in 0xE0100..0xE01EF
}
