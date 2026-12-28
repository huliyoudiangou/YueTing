package com.makizhang.yueting.api

import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.SecretKeySpec
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertTrue
import org.json.JSONObject
import com.makizhang.yueting.model.XmlyException

/**
 * Paid-media URL reconstruction.
 *
 * The fixtures encrypt with the same lite-client constants the protocol uses,
 * written out here on purpose: a silent change of a production constant would
 * make the parser accept nothing the server actually sends.
 */
class PaidMediaUrlTest {
    private val fileKey = hex("6130516e6a54614139596963526a3748")
    private val epKey = "MZe3GV3txvMOKb1p".toByteArray(Charsets.US_ASCII)

    private fun hex(value: String): ByteArray =
        ByteArray(value.length / 2) { index ->
            value.substring(index * 2, index * 2 + 2).toInt(16).toByte()
        }

    private fun aes(value: String): String {
        val cipher = Cipher.getInstance("AES/ECB/PKCS5Padding").apply {
            init(Cipher.ENCRYPT_MODE, SecretKeySpec(fileKey, "AES"))
        }
        return Base64.getUrlEncoder().withoutPadding()
            .encodeToString(cipher.doFinal(value.toByteArray(Charsets.UTF_8)))
    }

    private fun rc4(input: ByteArray, key: ByteArray): ByteArray {
        val state = IntArray(256) { it }
        var j = 0
        for (i in 0 until 256) {
            j = (j + state[i] + (key[i % key.size].toInt() and 0xFF)) and 0xFF
            val swap = state[i]
            state[i] = state[j]
            state[j] = swap
        }
        val out = input.copyOf()
        var i = 0
        j = 0
        for (index in out.indices) {
            i = (i + 1) and 0xFF
            j = (j + state[i]) and 0xFF
            val swap = state[i]
            state[i] = state[j]
            state[j] = swap
            out[index] = (out[index].toInt() xor state[(state[i] + state[j]) and 0xFF]).toByte()
        }
        return out
    }

    private fun metadata(
        filename: String = "123/abc.m4a",
        tail: String = "buykey-0123456789abcdef0123456789abcdef-token123-1700000000000",
        domain: String = "https://audiopay.cos.xmcdn.com",
        version: String = "1.0.0",
        duration: Double = 301.0,
    ): JSONObject = JSONObject().apply {
        put("ret", 0)
        put("trackId", 123)
        put("albumId", 998)
        put("isAuthorized", true)
        put("isPaid", true)
        put("fileId", aes(filename))
        put("ep", Base64.getUrlEncoder().withoutPadding().encodeToString(rc4(tail.toByteArray(), epKey)))
        put("domain", domain)
        put("apiVersion", version)
        put("duration", duration)
    }

    @Test
    fun `rebuilds the signed download url`() {
        val url = XmlyCrypto.paidMediaUrl(metadata(), uid = "xmly:123456")
        assertTrue(url.startsWith("https://audiopay.cos.xmcdn.com/download/1.0.0/123/abc.m4a?"))
        assertTrue(url.contains("buy_key=buykey"))
        assertTrue(url.contains("sign=0123456789abcdef0123456789abcdef"))
        assertTrue(url.contains("token=token123"))
        assertTrue(url.contains("timestamp=1700000000000"))
        assertTrue(url.contains("uid=123456"))
        assertTrue(url.contains("duration=301"))
        assertTrue(url.contains("is_charge=true"))
    }

    @Test
    fun `rejects a metadata payload that is missing fields`() {
        val broken = metadata().apply { remove("ep") }
        val failure = assertFailsWith<XmlyException> { XmlyCrypto.paidMediaUrl(broken, "123456") }
        assertEquals("invalid_paid_media", failure.code)
    }

    @Test
    fun `rejects a foreign domain and path traversal`() {
        for (domain in listOf("ftp://audiopay.cos.xmcdn.com", "https://user@audiopay.cos.xmcdn.com", "https://a.b/x")) {
            val failure = assertFailsWith<XmlyException> {
                XmlyCrypto.paidMediaUrl(metadata(domain = domain), "123456")
            }
            assertEquals("invalid_paid_media", failure.code, "domain $domain")
        }
        val traversal = assertFailsWith<XmlyException> {
            XmlyCrypto.paidMediaUrl(metadata(filename = "../secret.m4a"), "123456")
        }
        assertEquals("invalid_paid_media", traversal.code)
    }

    @Test
    fun `rejects a tail whose signature is not a digest`() {
        val failure = assertFailsWith<XmlyException> {
            XmlyCrypto.paidMediaUrl(metadata(tail = "buykey-short-token-1700000000000"), "123456")
        }
        assertEquals("invalid_paid_media", failure.code)
    }
}