package com.makizhang.yueting.data

import java.io.File
import java.nio.file.Files
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import com.makizhang.yueting.model.Track

class HistorySyncTest {
    private val roots = mutableListOf<File>()
    private val identity = "account-1"

    private fun storage(): AppStorage {
        val root = Files.createTempDirectory("yueer-history-").toFile().also { roots += it }
        return AppStorage.open(root.absolutePath)
    }

    @AfterTest
    fun cleanup() {
        roots.forEach { it.deleteRecursively() }
        roots.clear()
    }

    private fun track(number: String, albumId: String = "998", title: String = "第一集") =
        Track(rawId = number, title = title, album = "测试专辑", albumId = albumId, duration = 300.0)

    @Test
    fun `records the newest position for an album`() {
        val store = storage()
        val sync = HistorySync(store) { error("not used") }
        sync.record(identity, track("101"), 10.0, 1_000, 2_000)
        sync.record(identity, track("101"), 42.0, 3_000, 4_000)
        val pending = sync.pending(identity)
        assertEquals(1, pending.size)
        assertEquals(42.0, pending.single().positionSeconds, 0.001)
        assertEquals(4_000L, pending.single().updatedAt)
        assertEquals(1, sync.pendingCount(identity))
        store.close()
    }

    @Test
    fun `keeps one entry per album and ignores tracks without an album`() {
        val store = storage()
        val sync = HistorySync(store) { error("not used") }
        sync.record(identity, track("101", albumId = "998"), 10.0, 1_000, 2_000)
        sync.record(identity, track("201", albumId = "777"), 20.0, 1_000, 2_000)
        sync.record(identity, Track(rawId = "301", title = "无专辑"), 5.0, 1_000, 2_000)
        val pending = sync.pending(identity)
        assertEquals(setOf("101", "201"), pending.map { it.track.number }.toSet())
        assertEquals(2, sync.pendingCount(identity))
        store.close()
    }

    @Test
    fun `bounds the queue and keeps the newest entries`() {
        val store = storage()
        val sync = HistorySync(store) { error("not used") }
        for (index in 0 until 300) {
            sync.record(
                identity,
                track("${1000 + index}", albumId = "${5000 + index}"),
                index.toDouble(),
                index * 1000L + 1,
                index * 1000L + 2,
            )
        }
        assertEquals(256, sync.pendingCount(identity))
        val numbers = sync.pending(identity).map { it.track.number }.toSet()
        assertTrue("1299" in numbers, "the newest album must survive")
        assertTrue("1000" !in numbers, "the oldest album is evicted")
        store.close()
    }

    @Test
    fun `rejects invalid bounds without touching the queue`() {
        val store = storage()
        val sync = HistorySync(store) { error("not used") }
        sync.record(identity, track("101"), -1.0, 1_000, 2_000)
        sync.record(identity, track("101"), 10.0, 5_000, 4_000)
        sync.record(identity, track("101"), Double.NaN, 1_000, 2_000)
        assertEquals(0, sync.pendingCount(identity))
        store.close()
    }

    @Test
    fun `upload success must not delete a newer snapshot recorded while request was in flight`() {
        val server = okhttp3.mockwebserver.MockWebServer().apply { start() }
        try {
            val base = server.url("/").toString().removeSuffix("/")
            val http = com.makizhang.yueting.api.XmlyHttp()
            val client = com.makizhang.yueting.api.XmlyClient(
                http = http,
                credentials = com.makizhang.yueting.model.Credentials("465957126&abcdef", "dev-1"),
                mobile = base,
                collector = base,
            )
            val store = storage()
            val sync = HistorySync(store) { client }
            // Queue t1 snapshot at position 100s.
            sync.record(identity, track("101"), 100.0, 1_000L, 4_000L)

            // While the HTTP request is in flight, playback advances and records t2 = 105s.
            server.dispatcher = object : okhttp3.mockwebserver.Dispatcher() {
                override fun dispatch(request: okhttp3.mockwebserver.RecordedRequest): okhttp3.mockwebserver.MockResponse {
                    sync.record(identity, track("101"), 105.0, 4_100L, 6_000L)
                    return okhttp3.mockwebserver.MockResponse()
                        .setResponseCode(200)
                        .setBody("""{"ret":0,"data":{"syncPoint":2}}""")
                }
            }

            val remaining = sync.flush(identity)
            // The t2 snapshot was NEVER uploaded: it must stay in the queue.
            assertEquals(1, remaining, "in-flight upload must not delete newer snapshot written during upload")
            assertEquals(105.0, sync.pending(identity).single().positionSeconds, 0.001)
            store.close()
        } finally {
            server.shutdown()
        }
    }
}