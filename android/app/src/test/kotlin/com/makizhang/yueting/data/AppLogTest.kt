package com.makizhang.yueting.data

import java.io.File
import java.nio.file.Files
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class AppLogTest {
    private val roots = mutableListOf<File>()

    private fun tempDir(): File =
        Files.createTempDirectory("yueting-log-").toFile().also { roots += it }

    @AfterTest
    fun cleanup() {
        AppLog.resetForTest()
        roots.forEach { it.deleteRecursively() }
        roots.clear()
    }

    @Test
    fun `entries are kept oldest first and readable`() {
        AppLog.init(tempDir(), mirror = false)
        AppLog.i("player", "started track 1")
        AppLog.w("player", "failed track 2")
        AppLog.e("player", "boom", IllegalStateException("bad"))
        val entries = AppLog.recent()
        assertEquals(3, entries.size)
        assertEquals("started track 1", entries[0].message)
        assertEquals(AppLog.Level.Warn, entries[1].level)
        assertTrue(entries[2].message.contains("boom"))
        assertTrue(entries[2].message.contains("IllegalStateException"))
        val tail = AppLog.recent(2)
        assertEquals(listOf("failed track 2", entries[2].message), tail.map { it.message })
    }

    @Test
    fun `memory tail is bounded and counts dropped entries`() {
        AppLog.init(tempDir(), mirror = false)
        for (index in 0 until 1600) AppLog.d("test", "line $index")
        assertEquals(1500, AppLog.count())
        assertEquals(100, AppLog.droppedCount())
        val recent = AppLog.recent(1)
        assertEquals("line 1599", recent.single().message)
    }

    @Test
    fun `sanitize removes cookies tokens and signatures`() {
        val raw = "1&_token=abc123&x; 1&_device=android&dev&3.4.10; signature=deadbeef&x-tk=TACxyz token=secret"
        val clean = AppLog.sanitize(raw)
        assertFalse(clean.contains("abc123"))
        assertFalse(clean.contains("deadbeef"))
        assertFalse(clean.contains("TACxyz"))
        assertFalse(clean.contains("secret"))
        assertFalse(clean.contains("dev&3.4.10"))
        assertTrue(clean.contains("1&_token=***"))
        assertTrue(clean.contains("signature=***"))
    }

    @Test
    fun `writes to file and exports the same text`() {
        val dir = tempDir()
        AppLog.init(dir, mirror = false)
        AppLog.i("http", "GET /x -> 200")
        val exported = AppLog.exportText()
        assertTrue(exported.contains("GET /x -> 200"))
        assertEquals(1, AppLog.fileCount())
        assertTrue(AppLog.totalBytes() > 0)
    }

    @Test
    fun `rotates files and keeps a bounded number`() {
        val dir = tempDir()
        AppLog.init(dir, mirror = false, maxFileBytes = 4096)
        for (index in 0 until 80) AppLog.i("test", "message $index " + "x".repeat(200))
        assertTrue(AppLog.fileCount() in 1..4, "kept ${AppLog.fileCount()} files")
        assertTrue(AppLog.totalBytes() <= 4 * 4096L + 512, "grew to ${AppLog.totalBytes()} bytes")
    }

    @Test
    fun `clear drops entries and old files`() {
        val dir = tempDir()
        AppLog.init(dir, mirror = false)
        AppLog.i("test", "first")
        AppLog.clear()
        assertEquals(0, AppLog.count())
        assertTrue(AppLog.recent().isEmpty())
        assertTrue(AppLog.fileCount() <= 1)
        AppLog.i("test", "after clear")
        assertEquals("after clear", AppLog.recent().single().message)
    }
}
