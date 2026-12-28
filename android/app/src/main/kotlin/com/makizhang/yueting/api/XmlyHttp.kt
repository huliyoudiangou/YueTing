package com.makizhang.yueting.api

import java.io.IOException
import java.time.Duration
import java.time.Instant
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.concurrent.ConcurrentHashMap
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import com.makizhang.yueting.data.AppLog
import com.makizhang.yueting.model.Credentials
import com.makizhang.yueting.model.XmlyException

/**
 * True when an audio resolve / quota lookup failed transiently and a later retry
 * can succeed. Definitive business refusals (copyright 5/403/726, login_required,
 * insufficient_quota, region_restricted) must never be retried in a loop.
 */
internal fun isTransientResolveError(error: Throwable): Boolean {
    if (error is IOException) return true
    if (error is XmlyException) {
        if (error.code in setOf("network", "rate_limited", "uncertain", "protocol", "invalid_json")) return true
        if (error.code == "permission_denied" && error.message.contains("稍后重试")) return true
    }
    return false
}

/**
 * HTTP boundary for the Ximalaya mobile API.
 *
 * Mirrors the previous client contract: bounded responses, no redirects, a
 * per-origin cooldown after 429, and a strict distinction between read-only
 * requests (safe to retry) and writes (whose outcome is unknown on failure).
 */
class XmlyHttp(
    private val client: OkHttpClient = defaultClient(),
    private val clock: () -> Instant = { Instant.now() },
    private val searchOrigin: String = SEARCH_ORIGIN,
) {
    private val cooldowns = ConcurrentHashMap<String, Instant>()

    class Outcome(val status: Int, val body: String, val url: String, val retryAfter: String? = null)

    fun get(
        origin: String,
        path: String,
        query: Map<String, String> = emptyMap(),
        credentials: Credentials? = null,
        signed: Boolean = false,
        readOnly: Boolean = true,
        headers: Map<String, String> = emptyMap(),
        responseLimit: Int = MAX_RESPONSE_BYTES,
    ): JSONObject = execute(
        method = "GET",
        origin = origin,
        path = path,
        query = query,
        body = null,
        form = false,
        credentials = credentials,
        signed = signed,
        readOnly = readOnly,
        responseLimit = responseLimit,
        headers = headers,
    )

    /**
     * Follows a media redirect to its final CDN URL.
     *
     * Paid tracks come back as `https://mobile.ximalaya.com/mobile/redirect/...`
     * which answers 302 with an http CDN object; ExoPlayer refuses that
     * cross-protocol hop, so each hop is followed by hand and rewritten to
     * https (the CDN serves the same signed object over TLS).
     */
    fun followRedirect(url: String): String {
        var current = url
        val plain = client.newBuilder()
            .followRedirects(false)
            .followSslRedirects(false)
            .retryOnConnectionFailure(false)
            .build()
        repeat(4) {
            val request = Request.Builder()
                .url(current)
                .header("Range", "bytes=0-0")
                .header("Accept", "*/*")
                .build()
            try {
                plain.newCall(request).execute().use { response ->
                    response.body?.close()
                    if (response.code !in 300..399) return current
                    val location = response.header("Location") ?: return current
                    current = if (location.startsWith("http://")) {
                        location.replaceFirst("http://", "https://")
                    } else {
                        location
                    }
                }
            } catch (_: IOException) {
                return current
            }
        }
        return current
    }

    fun postJson(
        origin: String,
        path: String,
        query: Map<String, String> = emptyMap(),
        json: Map<String, Any?> = emptyMap(),
        credentials: Credentials? = null,
        signed: Boolean = false,
        readOnly: Boolean = true,
        responseLimit: Int = MAX_RESPONSE_BYTES,
        headers: Map<String, String> = emptyMap(),
    ): JSONObject = execute(
        method = "POST",
        origin = origin,
        path = path,
        query = query,
        body = JSONObject(json).toString(),
        form = false,
        credentials = credentials,
        signed = signed,
        readOnly = readOnly,
        responseLimit = responseLimit,
        headers = headers,
    )

    fun postForm(
        origin: String,
        path: String,
        query: Map<String, String> = emptyMap(),
        form: Map<String, String>,
        credentials: Credentials? = null,
        signed: Boolean = false,
        readOnly: Boolean = true,
        responseLimit: Int = MAX_RESPONSE_BYTES,
        headers: Map<String, String> = emptyMap(),
    ): JSONObject = execute(
        method = "POST",
        origin = origin,
        path = path,
        query = query,
        body = form.entries.joinToString("&") { (key, value) ->
            "${java.net.URLEncoder.encode(key, "UTF-8")}=${java.net.URLEncoder.encode(value, "UTF-8")}"
        },
        form = true,
        credentials = credentials,
        signed = signed,
        readOnly = readOnly,
        responseLimit = responseLimit,
        headers = headers,
    )

    /** Drops idle/stale sockets (e.g. after network switch or returning from background). */
    fun resetConnections() {
        runCatching { client.connectionPool.evictAll() }
    }

    private fun execute(
        method: String,
        origin: String,
        path: String,
        query: Map<String, String>,
        body: String?,
        form: Boolean,
        credentials: Credentials?,
        signed: Boolean,
        readOnly: Boolean,
        responseLimit: Int,
        headers: Map<String, String>,
    ): JSONObject {
        if (signed && credentials == null) {
            AppLog.w("http", "$method ${hostOf(origin)}$path skipped: signature requires login")
            throw XmlyException("login_required", "签名请求需要登录", definitive = true)
        }
        val host = hostOf(origin)
        val startedAt = System.currentTimeMillis()
        return try {
            val payload = requestWithRetries(
                method = method,
                origin = origin,
                path = path,
                query = query,
                body = body,
                form = form,
                credentials = credentials,
                signed = signed,
                readOnly = readOnly,
                responseLimit = responseLimit,
                headers = headers,
            )
            val elapsed = System.currentTimeMillis() - startedAt
            AppLog.i("http", "$method $host$path -> 200 ret=${payload.opt("ret") ?: 0} ${elapsed}ms")
            payload
        } catch (error: XmlyException) {
            val elapsed = System.currentTimeMillis() - startedAt
            AppLog.w("http", "$method $host$path failed code=${error.code} ${error.message} ${elapsed}ms")
            throw error
        }
    }

    private fun hostOf(origin: String): String =
        origin.removePrefix("https://").removePrefix("http://").substringBefore('/')

    private fun requestWithRetries(
        method: String,
        origin: String,
        path: String,
        query: Map<String, String>,
        body: String?,
        form: Boolean,
        credentials: Credentials?,
        signed: Boolean,
        readOnly: Boolean,
        responseLimit: Int,
        headers: Map<String, String>,
    ): JSONObject {
        // Public catalogue endpoints are readable without login: if a logged-in
        // cookie gets refused (HTTP 403 / permission_denied / login_expired),
        // retry once anonymously instead of failing or reporting login expired.
        var effectiveCredentials = credentials
        var anonymousFallbackDone = false
        val allowAnonymousFallback = isPublicRead(method, origin, path) && credentials != null && readOnly

        for (attempt in 0 until MAX_ATTEMPTS) {
            awaitCooldown(origin)
            // Rebuild activity `config` signatures on every attempt: the body
            // carries a timestamp that can go stale across retries/cooldowns.
            val attemptBody = if (
                !form && method == "POST" && path == ACTIVITY_CONFIG_PATH && effectiveCredentials != null
            ) {
                buildConfigBody(effectiveCredentials)
            } else {
                body
            }
            // Space consecutive `config` calls slightly so back-to-back callers
            // never trigger the server's "请勿重复请求" anti-replay guard.
            if (path == ACTIVITY_CONFIG_PATH && method == "POST") {
                throttleActivityConfig()
            }
            try {
                val outcome = send(
                    method, origin, path, query, attemptBody, form,
                    effectiveCredentials, signed, responseLimit, headers,
                )
                return interpret(
                    outcome = outcome,
                    origin = origin,
                    method = method,
                    path = path,
                    authenticated = effectiveCredentials != null,
                    retryAfterHeader = retryAfter(outcome.retryAfter),
                    readOnly = readOnly,
                    searchOrigin = searchOrigin,
                )
            } catch (denied: XmlyException) {
                if (allowAnonymousFallback && !anonymousFallbackDone &&
                    denied.code in setOf("login_expired", "permission_denied")
                ) {
                    anonymousFallbackDone = true
                    effectiveCredentials = null
                    AppLog.w("http", "$method ${hostOf(origin)}$path public read refused (${denied.code}); retrying anonymously")
                    continue
                }
                throw denied
            } catch (retry: Retryable) {
                if (!readOnly || attempt == MAX_ATTEMPTS - 1) {
                    throw XmlyException(
                        if (readOnly) "network" else "uncertain",
                        if (readOnly) "喜马拉雅服务暂时不可用" else "请求结果未知，请核对后重试",
                    )
                }
            } catch (io: IOException) {
                // Evict stale sockets before retrying so a half-open connection
                // after Wi-Fi/cellular switch does not poison subsequent attempts.
                resetConnections()
                if (!readOnly || attempt == MAX_ATTEMPTS - 1) {
                    throw XmlyException(
                        if (readOnly) "network" else "uncertain",
                        if (readOnly) "网络连接超时或中断，请重试" else "请求结果未知，请核对后重试",
                    )
                }
            }
            val baseMs = if (attempt == 0) 500L else 1500L
            val backoff = Duration.ofMillis(if (lastThrottleBackoff) baseMs * 2 else baseMs)
            lastThrottleBackoff = false
            sleep(backoff)
        }
        throw XmlyException("network", "请求失败")
    }

    @Volatile
    private var lastThrottleBackoff: Boolean = false
    private val lastConfigAtMs = java.util.concurrent.atomic.AtomicLong(0L)

    private fun throttleActivityConfig() {
        val now = System.currentTimeMillis()
        val prev = lastConfigAtMs.get()
        val gap = now - prev
        if (prev > 0 && gap in 0 until MIN_CONFIG_GAP_MS) {
            sleep(Duration.ofMillis(MIN_CONFIG_GAP_MS - gap))
        }
        lastConfigAtMs.set(System.currentTimeMillis())
    }

    private fun buildConfigBody(account: Credentials): String {
        val params = linkedMapOf<String, Any>(
            "deviceId" to account.deviceId,
            "timestamp" to clock().toEpochMilli().toString(),
            "uid" to account.uid,
        )
        val signature = XmlyCrypto.activitySignature(params.mapValues { it.value.toString() })
        val body = linkedMapOf<String, Any?>()
        params.forEach { (key, value) -> if (key != "uid") body[key] = value }
        body["signature"] = signature
        return JSONObject(body).toString()
    }

    private fun send(
        method: String,
        origin: String,
        path: String,
        query: Map<String, String>,
        body: String?,
        form: Boolean,
        credentials: Credentials?,
        signed: Boolean,
        responseLimit: Int,
        headers: Map<String, String>,
    ): Outcome {
        val url: HttpUrl = (origin + path).toHttpUrl().newBuilder().apply {
            query.forEach { (key, value) -> addQueryParameter(key, value) }
        }.build()
        val builder = Request.Builder()
            .url(url)
            .header("Accept", "application/json")
            .header("Connection", "close")
        headers.forEach { (key, value) -> builder.header(key, value) }
        credentials?.let { builder.header("Cookie", it.cookie) }
        if (signed) {
            val required = credentials ?: throw XmlyException("login_required", "签名请求需要登录", definitive = true)
            builder.header("x-tk", XmlyCrypto.freshTicket(required))
        }
        val mediaType = (if (form) "application/x-www-form-urlencoded" else "application/json").toMediaType()
        if (body != null) {
            builder.method(method, body.toRequestBody(mediaType))
        } else {
            builder.method(method, null)
        }
        client.newCall(builder.build()).execute().use { response ->
            val declared = response.header("Content-Length")?.toLongOrNull()
            if (declared != null && declared > responseLimit) {
                throw XmlyException("response_too_large", "响应超过 ${responseLimit / (1024 * 1024)} MiB 上限")
            }
            val stream = response.body?.byteStream()
            val text = stream?.let { readBounded(it, responseLimit) } ?: ""
            ServerClock.observeDateHeader(response.header("Date"))
            return Outcome(response.code, text, url.toString(), response.header("Retry-After"))
        }
    }

    private fun readBounded(stream: java.io.InputStream, limit: Int): String {
        val buffer = ByteArray(16 * 1024)
        val output = java.io.ByteArrayOutputStream()
        while (true) {
            val read = stream.read(buffer)
            if (read <= 0) break
            if (output.size() + read > limit) {
                throw XmlyException("response_too_large", "响应超过 ${limit / (1024 * 1024)} MiB 上限")
            }
            output.write(buffer, 0, read)
        }
        return output.toString("UTF-8")
    }

    private fun interpret(
        outcome: Outcome,
        origin: String,
        method: String,
        path: String,
        authenticated: Boolean,
        retryAfterHeader: Duration? = null,
        readOnly: Boolean = true,
        searchOrigin: String = SEARCH_ORIGIN,
    ): JSONObject {
        val status = outcome.status
        if (status == 429) {
            val wait = (retryAfterHeader ?: Duration.ofSeconds(15))
                .coerceAtMost(Duration.ofSeconds(30))
            cooldowns[origin] = clock().plus(wait)
            throw XmlyException(
                "rate_limited",
                "请求过于频繁，请稍后重试",
                retryAfter = retryAfterHeader ?: wait,
                definitive = true,
            )
        }
        // Only HTTP 401 means the token expired. HTTP 403 is often transient
        // risk-control refusal and must not be reported as an expired login.
        if (status == 401) {
            throw XmlyException("login_expired", "登录信息已失效，请重新登录", definitive = true)
        }
        if (status == 403) {
            throw XmlyException("permission_denied", "本次请求被拒绝，请稍后重试", definitive = true)
        }
        if (status in 500..599) throw Retryable()
        if (status != 200) {
            val clientError = status in 400..499
            throw XmlyException(
                if (clientError) "rejected" else "protocol",
                "接口返回 HTTP $status",
                definitive = clientError,
            )
        }
        if (outcome.body.isEmpty()) throw XmlyException("invalid_json", "接口响应为空")
        val payload = try {
            JSONObject(outcome.body)
        } catch (_: Exception) {
            throw XmlyException("invalid_json", "接口返回无效 JSON")
        }
        ServerClock.observePayload(payload)
        val expected = if (origin == searchOrigin) "200" else "0"
        val code = payload.opt("ret")?.toString() ?: "0"
        if (code != expected) {
            if (code == "429") {
                cooldowns[origin] = clock().plusSeconds(30)
                throw XmlyException("rate_limited", "请求过于频繁，请稍后重试", Duration.ofSeconds(30), true)
            }
            if (
                code == "500" && method == "GET" && origin == searchOrigin &&
                (path == "/revision/search" || path == "/revision/track/simple")
            ) {
                throw Retryable()
            }
            if (origin != searchOrigin && path == BASE_INFO_PATH && code == "927") {
                throw XmlyException("region_restricted", "所属地区暂时无版权", definitive = true)
            }
            if (origin != searchOrigin && code == "110" && ALBUM_COMMENT_PATH.matches(path)) {
                throw XmlyException("reviews_unavailable", "该专辑暂不支持评价", definitive = true)
            }
            if (code == "792" && (path.contains("subscribe") || path.contains("subscription"))) {
                throw XmlyException("subscription_limit", "订阅专辑数已达上限，请先取消部分订阅", definitive = true)
            }
            if (origin != searchOrigin && code == "924") {
                throw XmlyException("content_removed", "该内容已下架", definitive = true)
            }
            if (code == "401") {
                if (authenticated) {
                    throw XmlyException("login_expired", "登录信息已失效，请重新登录", definitive = true)
                }
                throw XmlyException("login_required", "请先登录", definitive = true)
            }
            if (code in setOf("5", "403", "726")) {
                throw XmlyException(
                    "permission_denied",
                    "未获得本次请求的完整权限，请检查账号、听时和版权限制",
                    definitive = true,
                )
            }
            if (code == "4" || code == "-4") {
                // Parameter or account state rejected: the usual causes are a
                // listening balance outside the accepted range and a device that
                // the server no longer recognises.
                throw XmlyException(
                    "rejected",
                    "喜马拉雅拒绝了请求（ret=$code）：听时额度或设备状态异常，请到官方 App 核对后再试",
                    definitive = true,
                )
            }
            if (code == "-400") {
                // Parameter/signature validation failed; the usual cause is a
                // clock that is out of sync with the server's.
                throw XmlyException(
                    "bad_timestamp",
                    "请求校验失败（设备时间与服务端偏差过大），请校准时间后重试",
                    definitive = true,
                )
            }
            if (code == "-101" && payload.optString("msg") == "请勿重复请求") {
                // Anti-replay guard on a specific call, NOT an origin-wide ban:
                // back off a little longer (and re-sign config bodies) without
                // freezing unrelated catalogue/playback endpoints.
                lastThrottleBackoff = true
                if (readOnly) throw Retryable()
                throw XmlyException("uncertain", "请求结果未知，请核对后重试")
            }
            if (code == "-1" || code == "-101") {
                // "unexpected error" / transient replay rejection: the service
                // answers this intermittently, and the same request usually
                // succeeds straight after. For a read that is worth another
                // attempt; for a write the outcome is genuinely unknown, so it
                // is never replayed.
                if (readOnly) throw Retryable()
                throw XmlyException("uncertain", "请求结果未知，请核对后重试")
            }
            // The business code is included so a failure can be matched against
            // the official client instead of guessing.
            throw XmlyException("rejected", "喜马拉雅拒绝了请求（ret=$code）", definitive = true)
        }
        return payload
    }

    /** Public, login-free catalogue reads where an anonymous retry is safe. */
    private fun isPublicRead(method: String, origin: String, path: String): Boolean {
        if (method != "GET" || origin == searchOrigin) return false
        return path == "/mobile/v1/album/track/v2" ||
            path == "/mobile-album/album/detail" ||
            path == "/mobile/v1/album/info" ||
            PUBLIC_TRACK_PATH.matches(path) ||
            PUBLIC_INDEX_PATH.matches(path)
    }
    private fun awaitCooldown(origin: String) {
        val until = cooldowns[origin] ?: return
        val remaining = Duration.between(clock(), until)
        if (remaining.isNegative || remaining.isZero) {
            cooldowns.remove(origin, until)
            return
        }
        // Fail fast instead of silently freezing UI actions for 15-30 seconds.
        if (remaining.seconds > 2) {
            throw XmlyException(
                "rate_limited",
                "请求过于频繁，请 ${remaining.seconds} 秒后重试",
                retryAfter = remaining,
                definitive = true,
            )
        }
        sleep(remaining)
    }

    private fun sleep(duration: Duration) {
        if (duration.isNegative || duration.isZero) return
        try {
            Thread.sleep(duration.toMillis())
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            throw XmlyException("network", "请求已中断")
        }
    }

    private class Retryable : Exception()

    companion object {
        const val SEARCH_ORIGIN = "https://www.ximalaya.com"
        const val MAX_RESPONSE_BYTES = 2 * 1024 * 1024
        private const val MAX_ATTEMPTS = 3

        private const val BASE_INFO_PATH = "/fmobile-track/fmobile/track/v2/baseInfo"
        private const val ACTIVITY_CONFIG_PATH = "/lite-mobile/audi/func/v1/config"
        private const val MIN_CONFIG_GAP_MS = 200L
        private val ALBUM_COMMENT_PATH = Regex("^/album-comment-mobile/.*/album/comment/list/query/[^/]+$")

        private val PUBLIC_TRACK_PATH = Regex("^/mobile/track/[1-9][0-9]{0,18}$")
        private val PUBLIC_INDEX_PATH = Regex("^/lite-mobile/index/v1/(subPages|modules)/[0-9]+$")

        fun defaultClient(): OkHttpClient = OkHttpClient.Builder()
            .retryOnConnectionFailure(true)
            .followRedirects(false)
            .followSslRedirects(false)
            .connectTimeout(Duration.ofSeconds(8))
            .readTimeout(Duration.ofSeconds(12))
            .writeTimeout(Duration.ofSeconds(12))
            .callTimeout(Duration.ofSeconds(15))
            .pingInterval(Duration.ofSeconds(30))
            .build()

        /** Parses a Retry-After header value as seconds or an HTTP date. */
        fun retryAfter(value: String?): Duration? {
            if (value.isNullOrBlank()) return null
            value.trim().toLongOrNull()?.let { seconds ->
                return if (seconds >= 0) Duration.ofSeconds(seconds) else null
            }
            return runCatching {
                val date = ZonedDateTime.parse(value, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant()
                Duration.between(Instant.now(), date)
            }.getOrNull()?.takeIf { !it.isNegative }
        }
    }
}
