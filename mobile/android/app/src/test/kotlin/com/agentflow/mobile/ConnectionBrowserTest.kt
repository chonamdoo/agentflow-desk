package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.InstalledTool
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ConnectionBrowserTest {
    private val tool = CatalogTool("sample", "Sample", "test", "Publisher", "stdio", "read_only")
    private val installed = InstalledTool("1", "sample", "Sample", false, false, 0)

    @Test
    fun installedToolsCannotBecomeDisconnectedAndEmptyErrorsStayVisible() {
        val states = listOf(installed, installed.copy(enabled = true, tested = null), installed.copy(tested = true))
        states.forEach {
            val all = serviceEntries(listOf(tool), listOf(it), null)
            assertTrue(DirectoryFilter(state = "미연결").apply(all).isEmpty())
            assertEquals(it, DirectoryFilter(state = "설치됨").apply(all).single().install)
        }
        assertEquals("불러오지 못했습니다.", connectionFailure(Exception()))
        assertEquals("불러오지 못했습니다.", connectionFailure(Exception(" ")))
    }

    @Test
    fun failedInventoryDoesNotImplyNotInstalled() {
        assertTrue(serviceEntries(listOf(tool), null, null).isEmpty())
        assertEquals("미설치", serviceEntries(listOf(tool), emptyList(), null).single().status)
    }

    @Test
    fun failedTestsStayDiscoverableWithoutDuplicatingCatalogOrAssumingEnabled() {
        val all = serviceEntries(listOf(tool), listOf(installed), emptyList())
        assertTrue(DirectoryFilter(group = ServiceGroup.MCP, state = "사용 중").apply(all).isEmpty())
        assertEquals(installed, DirectoryFilter(query = "publisher", state = "조치 필요").apply(all).single().install)
        assertEquals(1, DirectoryFilter(group = ServiceGroup.MCP).apply(all).size)
        assertEquals(3, DirectoryFilter(group = ServiceGroup.SOCIAL).apply(all).size)
        assertTrue(DirectoryFilter(query = "unknown-service").apply(all).isEmpty())
    }

    @Test
    fun managementKeepsDisconnectedAccountsAndDisabledToolsButExcludesUnregisteredEntries() {
        val gmail = ConnectorHealthSummary("g", ExternalConnectorKind.GMAIL, "Inbox", "oauth_polling", ExternalConnectorState.DISCONNECTED, false)
        val entries = serviceEntries(listOf(tool.copy(id = "extra")), listOf(installed), listOf(gmail))
        assertEquals(listOf("account:g", "install:1"), DirectoryFilter(source = "등록됨").apply(entries).map { it.key })
        assertTrue(DirectoryFilter(state = "사용 중").apply(entries).isEmpty())
    }
}
