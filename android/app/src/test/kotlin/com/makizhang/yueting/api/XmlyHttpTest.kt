package com.makizhang.yueting.api

import java.time.Instant
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertTrue
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import com.makizhang.yueting.model.Credentials
import com.makizhang.yueting.model.XmlyException

class XmlyHttpTest {
    private val server = MockWebServer().apply { start() }
    private val clock: () -> Instant = { Instant.parse("2026-11-10T00:00:00Z") }
    private val http = XmlyHttp(clock = clock)

    @AfterTest
    fun stop() {
        server.shutdown()
    }

    private fun base(): String = server.url("/").toString().removeSuffix("/")

    @Test
    fun `returns the decoded payload for ret 0`() {
        server.enqueue(MockResponse().setBody("""{"ret":0,"data":{"ok":true}}"""))
        val payload = http.get(base(), "/fmobile-track/fmobile/track/v2/baseInfo")
        assertEquals(0, payload.getInt("ret"))
        assertTrue(payload.getJSONObject("data").getBoolean("ok"))
    }

    @Test
    fun `search origin expects ret 200 and maps other codes to rejected`() {
        val searchHttp = XmlyHttp(clock = clock, searchOrigin = base())
        server.enqueue(MockResponse().setBody("""{"ret":200,"data":{"result":{}}}"""))
        assertEquals(200, searchHttp.get(base(), "/revision/search").getInt("ret"))

        server.enqueue(MockResponse().setBody("""{"ret":0}"""))
        val failure = assertFailsWith<XmlyException> {
            searchHttp.get(base(), "/revision/search")
        }
        assertEquals("rejected", failure.code)
    }

    @Test
    fun `sends the account cookie and a signed ticket header`() {
        server.enqueue(MockResponse().setBody("""{"ret":0}"""))
        val credentials = Credentials("123456&abcdef", "dev-1")
        http.get(base(), "/fmobile-track/fmobile/track/v2/baseInfo", credentials = credentials, signed = true)
        val recorded = server.takeRequest()
        assertEquals(credentials.cookie, recorded.getHeader("Cookie"))
        assertTrue(recorded.getHeader("x-tk")!!.startsWith("TAC"))
    }

    @Test
    fun `expired login is definitive`() {
        server.enqueue(MockResponse().setResponseCode(401))
        val failure = assertFailsWith<XmlyException> {
            http.get(base(), "/fmobile-track/fmobile/track/v2/baseInfo", credentials = Credentials("123456&abcdef", "dev"))
        }
        assertEquals("login_expired", failure.code)
        assertTrue(failure.definitive)
    }

    @Test
    fun `429 keeps the server cooldown instead of retrying immediately`() {
        server.enqueue(MockResponse().setResponseCode(429).setHeader("Retry-After", "5"))
        val failure = assertFailsWith<XmlyException> {
            http.get(base(), "/fmobile-track/fmobile/track/v2/baseInfo", readOnly = false)
        }
        assertEquals("rate_limited", failure.code)
        assertEquals(5, failure.retryAfter?.seconds)
    }

    @Test
    fun `declared and streamed bodies respect the response cap`() {
        server.enqueue(MockResponse().setBody("""{"ret":0,"pad":"${"x".repeat(200)}"}"""))
        val tooBig = assertFailsWith<XmlyException> {
            http.postJson(base(), "/lite-mobile/like/v1/like", responseLimit = 64)
        }
        assertEquals("response_too_large", tooBig.code)

        server.enqueue(MockResponse().setBody("""{"ret":0,"pad":"${"x".repeat(200)}"}""").setHeader("Content-Length", "4096"))
        val declared = assertFailsWith<XmlyException> {
            http.postJson(base(), "/lite-mobile/like/v1/like", responseLimit = 64)
        }
        assertEquals("response_too_large", declared.code)
    }

    @Test
    fun `server errors on a write are reported as uncertain`() {
        server.enqueue(MockResponse().setResponseCode(503))
        val failure = assertFailsWith<XmlyException> {
            http.postJson(base(), "/lite-mobile/like/v1/like", readOnly = false)
        }
        assertEquals("uncertain", failure.code)
    }

    @Test
    fun `permission codes are definitive`() {
        for (code in listOf("5", "403", "726")) {
            server.enqueue(MockResponse().setBody("""{"ret":"$code"}"""))
            val failure = assertFailsWith<XmlyException> {
                http.get(base(), "/fmobile-track/fmobile/track/v2/baseInfo")
            }
            assertEquals("permission_denied", failure.code, "code $code")
        }
    }

    @Test
    fun `http 403 is permission refusal not login expired`() {
        val account = Credentials("123456&abcdef", "dev-1")
        server.enqueue(MockResponse().setResponseCode(403))
        val failure = assertFailsWith<XmlyException> {
            http.postJson(
                base(), "/fmobile-track/fmobile/track/v2/baseInfo",
                json = mapOf("data" to "x"), credentials = account,
            )
        }
        assertEquals("permission_denied", failure.code)
        assertTrue(failure.message.contains("稍后重试"))
    }

    @Test
    fun `public read retries anonymously when logged-in cookie gets 403`() {
        val account = Credentials("123456&abcdef", "dev-1")
        server.enqueue(MockResponse().setResponseCode(403))
        server.enqueue(MockResponse().setBody("""{"ret":0,"data":{"trackId":123}}"""))
        val payload = http.get(base(), "/mobile/track/123", credentials = account)
        assertEquals(0, payload.getInt("ret"))

        val first = server.takeRequest()
        val second = server.takeRequest()
        assertEquals(account.cookie, first.getHeader("Cookie"))
        assertEquals(null, second.getHeader("Cookie"))
    }

    @Test
    fun `paid baseInfo is never retried anonymously on refusal`() {
        val account = Credentials("123456&abcdef", "dev-1")
        server.enqueue(MockResponse().setResponseCode(403))
        val failure = assertFailsWith<XmlyException> {
            http.postJson(
                base(), "/fmobile-track/fmobile/track/v2/baseInfo",
                json = mapOf("data" to "x"), credentials = account,
            )
        }
        assertEquals("permission_denied", failure.code)
        assertEquals(1, server.requestCount, "must not silently retry paid endpoint without account")
    }

    @Test
    fun `ret -101 duplicate message retries without banning whole origin`() {
        server.enqueue(MockResponse().setBody("""{"ret":-101,"msg":"请勿重复请求"}"""))
        server.enqueue(MockResponse().setBody("""{"ret":0,"data":{"ok":1}}"""))
        val ok = http.get(base(), "/mobile/v1/album/track/v2")
        assertEquals(1, ok.getJSONObject("data").getInt("ok"))

        // Other endpoints on the same origin are NOT put into a 30s cooldown.
        server.enqueue(MockResponse().setBody("""{"ret":0}"""))
        assertEquals(0, http.get(base(), "/mobile-album/album/detail").getInt("ret"))
    }

    @Test
    fun `config retries regenerate timestamp and signature`() {
        var nowMs = 1_800_000_000_000L
        val mutableClock = { Instant.ofEpochMilli(nowMs) }
        val http = XmlyHttp(clock = mutableClock)
        val account = Credentials("123456&abcdef", "dev-1")
        server.enqueue(MockResponse().setBody("""{"ret":-1,"msg":"retry"}"""))
        server.enqueue(MockResponse().setBody("""{"ret":0,"data":{}}"""))

        http.postJson(
            base(), "/lite-mobile/audi/func/v1/config",
            json = mapOf("timestamp" to "1", "signature" to "old"),
            credentials = account,
        )
        // above succeeds on 2nd attempt; now verify bodies of the two requests:
        val b1 = org.json.JSONObject(server.takeRequest().body.readUtf8())
        val b2 = org.json.JSONObject(server.takeRequest().body.readUtf8())
        assertEquals(nowMs.toString(), b2.getString("timestamp"))
        assertEquals(nowMs.toString(), b1.getString("timestamp"), "even 1st config body is built from fresh params")
        assertTrue(b1.getString("signature").isNotEmpty())
        assertTrue(b2.getString("signature").isNotEmpty())
    }

    @Test
    fun `baseInfo ret 927 reports region restriction`() {
        val account = Credentials("123456&abcdef", "dev-1")
        server.enqueue(MockResponse().setBody("""{"ret":927}"""))
        val failure = assertFailsWith<XmlyException> {
            http.postJson(
                base(), "/fmobile-track/fmobile/track/v2/baseInfo",
                json = mapOf("data" to "x"), credentials = account,
            )
        }
        assertEquals("region_restricted", failure.code)
        assertEquals("所属地区暂时无版权", failure.message)
        assertTrue(failure.definitive)
    }
}
