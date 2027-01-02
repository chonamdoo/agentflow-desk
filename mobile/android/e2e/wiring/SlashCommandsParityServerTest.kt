package com.agentflow.mobile.e2e

import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.MobileScope
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import okhttp3.OkHttpClient
import okhttp3.Request
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class SlashCommandsParityServerTest : WiringServerCase() {
    @Before
    override fun startServer() {
        startDesk()
        listOf("claude", "codex", "agy").forEach { cli ->
            File(root, "bin/$cli").apply {
                writeText(
                    listOf(
                        "#!/bin/sh",
                        "if [ \"\$1\" = \"--version\" ]; then printf '1.0.0\\n'; exit 0; fi",
                        "exit 0",
                    ).joinToString("\n", postfix = "\n"),
                )
                setExecutable(true)
            }
        }
    }

    private fun writeSkill(base: File, relDir: String, name: String, description: String, body: String) {
        val dir = File(base, "$relDir/$name")
        dir.mkdirs()
        File(dir, "SKILL.md").writeText("---\nname: $name\ndescription: $description\n---\n\n$body\n")
    }

    private fun writeCommand(base: File, relDir: String, relName: String, description: String, body: String) {
        val file = File(base, "$relDir/$relName.md")
        file.parentFile?.mkdirs()
        file.writeText("---\ndescription: $description\nargument-hint: <target>\n---\n\n$body\n")
    }

    private fun scopedToken(scope: MobileScope, projectId: String? = null): String {
        val body = if (projectId != null) {
            """{"scope":"${scope.wire}","allowLoopback":true,"projectIds":["$projectId"]}"""
        } else {
            """{"scope":"${scope.wire}","allowLoopback":true}"""
        }
        val issued = call("POST", "/api/network/mobile-pair", body)
        return call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${issued.text("code")}","deviceName":"slash-parity","platform":"android","scope":"${scope.wire}","env":"${issued.text("environmentId")}"}""",
            token = null,
        ).text("sessionToken")
    }

    @Test
    fun slashCommandsHonorProviderFilterNestedCommandsSkillsAndReadOnlyBoundary() {
        val workDir = File(root, "work")
        val homeDir = File(root, "home")
        val dataDir = File(root, "data")
        writeSkill(dataDir, "skills", "shared-desk-skill", "Shared desk skill", "Shared body")
        writeSkill(homeDir, ".claude/skills", "claude-user-skill", "Claude user skill", "Claude skill body")
        writeSkill(homeDir, ".codex/skills", "codex-user-skill", "Codex user skill", "Codex skill body")
        writeSkill(homeDir, ".gemini/antigravity-cli/skills", "agy-user-skill", "Agy user skill", "Agy skill body")
        writeCommand(homeDir, ".claude/commands", "home-cmd", "Claude home cmd", "Home cmd body")
        val subDir = File(workDir, "packages/sub").apply { mkdirs() }
        writeCommand(workDir, ".claude/commands", "root-check", "Root check cmd", "Root cmd body")
        writeCommand(subDir, ".claude/commands", "sub-check", "Sub check cmd", "Sub cmd body")
        writeCommand(workDir, ".claude/commands", "ops/project-check", "Project check cmd", "Project cmd body")
        writeSkill(workDir, ".claude/skills", "claude-repo-skill", "Claude repo skill", "Claude repo body")
        writeSkill(workDir, ".agents/skills", "repo-agent-skill", "Repo agent skill", "Repo agent body")
        writeSkill(workDir, ".agent-flow/skills", "shared-repo-skill", "Shared repo skill", "Shared repo body")

        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"slash-parity-repo","source":{"type":"local","path":"${workDir.absolutePath}"},"provider":"claude"}""",
        ).getValue("project").jsonObject.text("id")

        val claudeSessionId = call(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","role":"worker","provider":"claude","cwd":"${workDir.absolutePath}","title":"claude-slash"}""",
        ).text("sessionId")
        val codexSessionId = call(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","role":"worker","provider":"codex","cwd":"${workDir.absolutePath}","title":"codex-slash"}""",
        ).text("sessionId")
        val subSessionId = call(
            "POST",
            "/api/sessions",
            """{"projectId":"$projectId","role":"worker","provider":"codex","cwd":"${subDir.absolutePath}","title":"sub-slash"}""",
        ).text("sessionId")

        val owner = Device(scopedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val homeClaude = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Home, skills = true, provider = "claude").getOrThrow()
        }
        assertTrue(homeClaude.any { it.name == "shared-desk-skill" && it.isSkill })
        assertTrue(homeClaude.any { it.name == "claude-user-skill" && it.isSkill })
        assertTrue(homeClaude.any { it.name == "home-cmd" && it.kind == ComposerDirectoryItem.KIND_COMMAND && it.argumentHint == "<target>" })
        assertFalse(homeClaude.any { it.name == "codex-user-skill" })

        val homeCodex = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Home, skills = true, provider = "codex").getOrThrow()
        }
        assertTrue(homeCodex.any { it.name == "shared-desk-skill" && it.isSkill })
        assertTrue(homeCodex.any { it.name == "codex-user-skill" && it.isSkill })
        assertFalse(homeCodex.any { it.name == "claude-user-skill" })
        assertFalse(homeCodex.any { it.name == "home-cmd" })

        val homeAgy = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Home, skills = true, provider = "agy").getOrThrow()
        }
        assertTrue(homeAgy.any { it.name == "shared-desk-skill" && it.isSkill })
        assertTrue(homeAgy.any { it.name == "agy-user-skill" && it.isSkill })
        assertFalse(homeAgy.any { it.name == "claude-user-skill" })
        assertFalse(homeAgy.any { it.name == "codex-user-skill" })
        assertFalse(homeAgy.any { it.name == "home-cmd" })

        val before = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Project(projectId), skills = true, provider = "claude").getOrThrow()
        }
        val repoSkills = setOf("claude-repo-skill", "repo-agent-skill", "shared-repo-skill")
        assertTrue(before.any { it.name == "ops:project-check" })
        assertFalse(before.any { it.name in repoSkills })
        val trust = call("GET", "/api/agent-config/skills?projectId=$projectId").getValue("projectTrust").jsonObject
        val approvals = trust.getValue("candidates").jsonArray.map { it.jsonObject.getValue("approval").jsonObject }
            .filter { it.text("slug") in repoSkills }
        assertEquals(repoSkills.size, approvals.size)
        call(
            "PATCH",
            "/api/settings",
            """{"projects":{"$projectId":{"approvedSkills":${JsonArray(approvals)},"approvedSkillsVersion":${trust.getValue("version")}}}}""",
        )
        val projectClaude = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Project(projectId), skills = true, provider = "claude").getOrThrow()
        }
        assertTrue(projectClaude.any { it.name == "ops:project-check" && it.kind == ComposerDirectoryItem.KIND_COMMAND })
        assertTrue(projectClaude.any { it.name == "claude-repo-skill" && it.isSkill })
        assertTrue(projectClaude.any { it.name == "shared-repo-skill" && it.isSkill })
        assertTrue(projectClaude.any { it.name == "shared-desk-skill" && it.isSkill })
        assertTrue(projectClaude.any { it.name == "repo-agent-skill" && it.isSkill })
        assertFalse(projectClaude.any { it.name == "codex-user-skill" })

        val projectCodex = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Project(projectId), skills = true, provider = "codex").getOrThrow()
        }
        assertFalse(projectCodex.any { it.name == "ops:project-check" })
        assertTrue(projectCodex.any { it.name == "claude-repo-skill" && it.isSkill })
        assertTrue(projectCodex.any { it.name == "repo-agent-skill" && it.isSkill })
        assertTrue(projectCodex.any { it.name == "shared-repo-skill" && it.isSkill })
        assertTrue(projectCodex.any { it.name == "codex-user-skill" && it.isSkill })

        val projectAgy = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Project(projectId), skills = true, provider = "agy").getOrThrow()
        }
        assertFalse(projectAgy.any { it.name == "ops:project-check" })
        assertTrue(projectAgy.any { it.name == "claude-repo-skill" && it.isSkill })
        assertTrue(projectAgy.any { it.name == "repo-agent-skill" && it.isSkill })
        assertTrue(projectAgy.any { it.name == "shared-repo-skill" && it.isSkill })
        assertTrue(projectAgy.any { it.name == "agy-user-skill" && it.isSkill })

        val sessionClaude = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Session(claudeSessionId), skills = true).getOrThrow()
        }
        assertTrue(sessionClaude.any { it.name == "ops:project-check" && it.kind == ComposerDirectoryItem.KIND_COMMAND })
        assertFalse(sessionClaude.any { it.name == "codex-user-skill" })

        val sessionCodex = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Session(codexSessionId), skills = true).getOrThrow()
        }
        assertTrue(sessionCodex.any { it.name == "codex-user-skill" && it.isSkill })
        assertFalse(sessionCodex.any { it.name == "ops:project-check" })

        val subSessionCodex = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Session(subSessionId), skills = true, provider = "codex").getOrThrow()
        }
        assertFalse(subSessionCodex.any { it.name == "sub-check" })
        assertTrue(subSessionCodex.any { it.name == "codex-user-skill" && it.isSkill })

        val subSessionClaudeOverride = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Session(subSessionId), skills = true, provider = "claude").getOrThrow()
        }
        assertTrue(subSessionClaudeOverride.any { it.name == "sub-check" && it.kind == ComposerDirectoryItem.KIND_COMMAND })
        assertFalse(subSessionClaudeOverride.any { it.name == "root-check" })
        assertFalse(subSessionClaudeOverride.any { it.name == "codex-user-skill" })

        val claudeSessionCodexOverride = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Session(claudeSessionId), skills = true, provider = "codex").getOrThrow()
        }
        assertTrue(claudeSessionCodexOverride.any { it.name == "codex-user-skill" && it.isSkill })
        assertFalse(claudeSessionCodexOverride.any { it.name == "ops:project-check" })
        assertFalse(claudeSessionCodexOverride.any { it.name == "root-check" })

        val unsupported = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Home, skills = true, provider = "unregistered-provider")
        }
        assertTrue(unsupported.isFailure)

        val unsupportedSession = runBlocking {
            owner.usage.composerDirectoryItems(owner.host, ComposerDirectoryTarget.Session(subSessionId), skills = true, provider = "unregistered-provider")
        }
        assertTrue(unsupportedSession.isFailure)

        val ownerToken = scopedToken(MobileScope.MOBILE_STANDARD)
        val rawHttp = OkHttpClient()
        val unsupportedStatus = rawHttp.newCall(
            Request.Builder()
                .url("${desks.first().baseUrl.trimEnd('/')}/api/sessions/$subSessionId/commands?provider=unregistered-provider")
                .header("Authorization", "Bearer $ownerToken")
                .get()
                .build(),
        ).execute().use { it.code }
        assertEquals(400, unsupportedStatus)

        val restricted = Device(scopedToken(MobileScope.MOBILE_STANDARD, projectId), MobileScope.MOBILE_STANDARD.wire)
        val restrictedProject = runBlocking {
            restricted.usage.composerDirectoryItems(restricted.host, ComposerDirectoryTarget.Project(projectId), skills = true, provider = "claude").getOrThrow()
        }
        assertTrue(restrictedProject.any { it.name == "ops:project-check" && it.kind == ComposerDirectoryItem.KIND_COMMAND })
        assertFalse(restrictedProject.any { it.name == "claude-user-skill" })
        assertFalse(restrictedProject.any { it.name == "home-cmd" })

        val readonlyToken = scopedToken(MobileScope.MOBILE_READONLY, projectId)
        val readonlyDirectStatus = rawHttp.newCall(
            Request.Builder()
                .url("${desks.first().baseUrl.trimEnd('/')}/api/projects/$projectId/commands?provider=claude")
                .header("Authorization", "Bearer $readonlyToken")
                .get()
                .build(),
        ).execute().use { it.code }
        assertEquals(200, readonlyDirectStatus)

        val readonly = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val readonlyResult = runBlocking {
            readonly.usage.composerDirectoryItems(readonly.host, ComposerDirectoryTarget.Project(projectId), skills = true, provider = "claude")
        }
        assertTrue(readonlyResult.isFailure)
        assertEquals(null, readonly.usage.cachedComposerDirectoryItems(readonly.host, ComposerDirectoryTarget.Project(projectId), skills = true, provider = "claude"))
    }
}
