package com.makizhang.yueting.data

import java.time.Instant
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject
import com.makizhang.yueting.model.MAX_USAGE_SECONDS
import com.makizhang.yueting.model.Quota
import com.makizhang.yueting.model.ResolvedAudio
import com.makizhang.yueting.model.XmlyException

enum class DebitState { prepared, submitting, confirmed, uncertain, rejected }

data class DownloadReceipt(
    val operationId: String,
    val accountIdentity: String,
    val trackId: String,
    val taskId: String,
    val seconds: Int,
    val balanceBefore: Int,
    val balanceAfter: Int?,
    val createdAt: Instant,
    val state: DebitState,
    val historical: Boolean = false,
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("operationId", operationId)
        put("accountIdentity", accountIdentity)
        put("trackId", trackId)
        put("taskId", taskId)
        put("seconds", seconds)
        put("balanceBefore", balanceBefore)
        put("balanceAfter", balanceAfter ?: JSONObject.NULL)
        put("createdAt", createdAt.toEpochMilli())
        put("state", state.name)
        put("historical", historical)
    }

    companion object {
        fun fromJson(value: JSONObject): DownloadReceipt {
            val historical = value.optBoolean("historical", false) || value.optString("state") == "historical"
            val state = if (value.optString("state") == "historical") {
                DebitState.confirmed
            } else {
                DebitState.entries.firstOrNull { it.name == value.optString("state") }
                    ?: throw XmlyException("invalid_ledger", "扣时记录损坏，请保留资料并恢复备份")
            }
            val seconds = value.optInt("seconds", -1)
            val balanceBefore = value.optInt("balanceBefore", -1)
            val createdAt = value.optLong("createdAt", -1)
            if (seconds !in 1..MAX_USAGE_SECONDS ||
                balanceBefore < 0 ||
                createdAt < 0 ||
                value.optString("operationId").isEmpty() ||
                value.optString("accountIdentity").isEmpty() ||
                value.optString("trackId").isEmpty() ||
                value.optString("taskId").isEmpty()
            ) {
                throw XmlyException("invalid_ledger", "扣时记录损坏，请保留资料并恢复备份")
            }
            val balanceAfter = if (value.isNull("balanceAfter")) null else value.optInt("balanceAfter", -1)
            if (balanceAfter != null && balanceAfter < 0) {
                throw XmlyException("invalid_ledger", "扣时记录损坏，请保留资料并恢复备份")
            }
            return DownloadReceipt(
                operationId = value.getString("operationId"),
                accountIdentity = value.getString("accountIdentity"),
                trackId = value.getString("trackId"),
                taskId = value.getString("taskId"),
                seconds = seconds,
                balanceBefore = balanceBefore,
                balanceAfter = balanceAfter,
                createdAt = Instant.ofEpochMilli(createdAt),
                state = state,
                historical = historical,
            )
        }
    }
}

/** Account-scoped listening balance operations; the client implements this. */
interface QuotaSource {
    fun quota(identity: String): Quota
    fun debit(identity: String, seconds: Int, operationId: String): Quota
}

/**
 * Durable listening-time bookkeeping.
 *
 * A receipt moves prepared → submitting → confirmed, or stays `uncertain` when
 * the network result is unknown. Startup recovery downgrades `submitting` to
 * `uncertain` so a crash can never silently double-charge.
 */
class UsageLedger(
    private val storage: AppStorage,
    private val quotas: QuotaSource,
    private val clock: () -> Instant = { Instant.now() },
    private val monotonic: () -> Long = { System.nanoTime() / 1_000_000L },
) {
    /** Serializes the watch, debt samples and network settlements. */
    private val lock = Any()
    private var watch: ListeningWatch? = null

    /** The current metered session, if one is active. */
    val activeWatch: Boolean get() = synchronized(lock) { watch != null }

    /** True after a failed settlement, so the player should stop metering. */
    val needsRestart: Boolean get() = synchronized(lock) { watch?.suspended == true }
    fun receipts(identity: String): List<DownloadReceipt> {
        val items = ledger(identity).optJSONArray("receipts") ?: JSONArray()
        return (0 until items.length()).map { index ->
            val receipt = DownloadReceipt.fromJson(items.getJSONObject(index))
            if (receipt.accountIdentity != identity) {
                throw XmlyException("invalid_ledger", "扣时记录与账号不符")
            }
            receipt
        }
    }

    fun isBlocked(identity: String): Boolean {
        val ledger = ledger(identity)
        return ledger.optBoolean("usage_uncertain", false) ||
            !ledger.isNull("usage_pending") ||
            receipts(identity).any { it.state == DebitState.submitting || it.state == DebitState.uncertain }
    }

    fun debt(identity: String): Double = ledger(identity).optDouble("usage_seconds", 0.0)

    /** Local recovery only: never replays a network request on startup. */
    fun recoverAll() {
        val accounts = storage.state().optJSONObject("accounts") ?: return
        for (identity in accounts.keys().asSequence().toList()) {
            recover(identity)
        }
    }

    fun recover(identity: String) {
        val ledger = ledger(identity)
        val entries = receipts(identity)
        val pending = ledger.optJSONObject("usage_pending")
        val recoverPending = pending?.optString("state") == "submitting"
        if (!recoverPending && entries.none { it.state == DebitState.submitting }) return
        write(identity) { next ->
            val items = next.optJSONArray("receipts")
            if (items != null) {
                for (index in 0 until items.length()) {
                    val entry = items.optJSONObject(index) ?: continue
                    if (entry.optString("state") == "submitting") entry.put("state", "uncertain")
                }
            }
            if (recoverPending) {
                next.getJSONObject("usage_pending").put("state", "uncertain")
                next.put("usage_uncertain", true)
            }
        }
    }

    /** Records a pending receipt, then submits it and stores the final state. */
    fun prepay(
        identity: String,
        taskId: String,
        audio: ResolvedAudio,
        userConfirmed: Boolean,
        expectedSeconds: Int? = null,
        expectedBalance: Int? = null,
    ): DownloadReceipt? = synchronized(lock) {
        prepayLocked(
            identity = identity,
            taskId = taskId,
            audio = audio,
            userConfirmed = userConfirmed,
            expectedSeconds = expectedSeconds,
            expectedBalance = expectedBalance,
        )
    }

    /**
     * Serialized with playback metering: one ledger debit at a time.
     *
     * Without the same lock as the playback ticker, a download prepay and a
     * periodic listening settle could both send a debit and fight over
     * `usage_pending`, leaving the download paused with "result unknown".
     */
    private fun prepayLocked(
        identity: String,
        taskId: String,
        audio: ResolvedAudio,
        userConfirmed: Boolean,
        expectedSeconds: Int? = null,
        expectedBalance: Int? = null,
    ): DownloadReceipt? {
        if (!audio.requiresReward) return null
        if (audio.accountIdentity != identity || taskId.isBlank()) {
            throw XmlyException("account_mismatch", "声音授权与下载账号不符")
        }
        recover(identity)
        guard(identity)
        for (receipt in receipts(identity).reversed()) {
            if (receipt.taskId != taskId) continue
            if (receipt.trackId != audio.track.id) {
                throw XmlyException("task_mismatch", "原任务与声音不符")
            }
            if (receipt.state == DebitState.confirmed && !receipt.historical) return receipt
        }
        val duration = audio.track.duration
        if (!duration.isFinite() || duration <= 0 || duration > MAX_USAGE_SECONDS) {
            throw XmlyException("invalid_duration", "缺少有效的整首时长，不能预扣下载")
        }
        val seconds = kotlin.math.ceil(duration).toInt()
        if (!userConfirmed) {
            throw XmlyException("confirmation_required", "请先确认本首扣时及不可自动退款说明")
        }
        settle(identity)
        val quota = quotas.quota(identity)
        if ((expectedSeconds != null && expectedSeconds != seconds) ||
            (expectedBalance != null && expectedBalance != quota.remainingSeconds)
        ) {
            throw XmlyException("confirmation_changed", "余额或听时已变化，请重新确认")
        }
        if (quota.remainingSeconds < seconds) {
            throw XmlyException("insufficient_quota", "听时不足，请前往官方 App 获取听时", definitive = true)
        }
        val operationId = UUID.randomUUID().toString()
        val receipt = DownloadReceipt(
            operationId = operationId,
            accountIdentity = identity,
            trackId = audio.track.id,
            taskId = taskId,
            seconds = seconds,
            balanceBefore = quota.remainingSeconds,
            balanceAfter = null,
            createdAt = clock(),
            state = DebitState.submitting,
        )
        write(identity) { next ->
            next.getJSONArray("receipts").put(receipt.toJson())
            next.put("usage_pending", receipt.toJson())
        }
        return submit(receipt)
    }

    /**
     * Sends the accumulated local debt in protocol-sized chunks.
     *
     * Listening debt is journalled as `usage_pending` (like the previous
     * implementation) instead of a download receipt, because it has no task or
     * track to attach to.
     */
    fun settle(identity: String): Int = synchronized(lock) { settleDebtLocked(identity) }

    /** Debit the whole local debt; the caller must hold [lock]. */
    private fun settleDebtLocked(identity: String): Int {
        recover(identity)
        var sent = 0
        while (true) {
            val remaining = debt(identity).toInt()
            if (remaining <= 0) return sent
            guard(identity)
            val amount = if (remaining > MAX_USAGE_SECONDS) MAX_USAGE_SECONDS else remaining
            val quota = quotas.quota(identity)
            if (quota.remainingSeconds < amount) {
                throw insufficientQuota
            }
            val operationId = UUID.randomUUID().toString()
            val pending = JSONObject().apply {
                put("operationId", operationId)
                put("seconds", amount)
                put("balanceBefore", quota.remainingSeconds)
                put("createdAt", clock().toEpochMilli())
                put("state", "submitting")
            }
            write(identity) { next -> next.put("usage_pending", pending) }
            val state = try {
                quotas.debit(identity, amount, operationId)
                "confirmed"
            } catch (error: XmlyException) {
                if (error.code == "rejected" && error.definitive) "rejected" else "uncertain"
            } catch (_: Exception) {
                "uncertain"
            }
            AppLog.i("billing", "debit acct=${identity.take(8)} seconds=$amount state=$state")
            write(identity) { next ->
                next.remove("usage_pending")
                next.put("usage_uncertain", state == "uncertain")
                if (state == "confirmed") {
                    val left = next.optDouble("usage_seconds", 0.0) - amount
                    next.put("usage_seconds", if (left > 0) left else 0.0)
                }
            }
            if (state == "uncertain") {
                throw XmlyException(
                    "usage_uncertain",
                    "上次扣时结果未知，请先到官方 App 核对并确认是否已扣",
                )
            }
            if (state == "rejected") {
                throw XmlyException("rejected", "喜马拉雅拒绝了扣时请求", definitive = true)
            }
            sent += amount
        }
    }

    /** Adds sampled listening seconds; a failed write stops the watch upstream. */
    fun addDebt(identity: String, seconds: Double) {
        if (!seconds.isFinite() || seconds <= 0) return
        write(identity) { next ->
            next.put("usage_seconds", next.optDouble("usage_seconds", 0.0) + seconds)
        }
    }

    // ------------------------------------------------------------ live listening

    /**
     * Opens a metered session for [trackId], replacing any previous one.
     *
     * A downloader's prepaid receipt, free audio and the anonymous client have
     * nothing to meter. Otherwise the balance is checked first so playback never
     * starts on an empty account and then stops itself.
     */
    fun startWatch(
        identity: String,
        trackId: String,
        requiresReward: Boolean,
        prepaid: Boolean = false,
        speed: Double = 1.0,
    ) {
        UsageLimits.requireSpeed(speed)
        synchronized(lock) {
            stopWatchLocked()
            if (!requiresReward || prepaid || identity == XmlyClientAnonymous) return
            recover(identity)
            guard(identity)
            val quota = quotas.quota(identity)
            val newDevice = quota.newDevice && quota.remainingSeconds == 0
            if (!newDevice && quota.remainingSeconds - debt(identity).toInt() <= 0) {
                throw insufficientQuota
            }
            watch = ListeningWatch(identity, trackId, speed, monotonic())
        }
    }

    /**
     * Records what the audio device is doing.
     *
     * Called on every player event, so it only bookkeeps elapsed time; saving and
     * settling happen in [observe].
     */
    fun recordPlaybackState(playing: Boolean, buffering: Boolean, speed: Double? = null) {
        if (speed != null) UsageLimits.requireSpeed(speed)
        synchronized(lock) {
            val current = watch ?: return
            if (current.suspended) return
            current.captureElapsed(monotonic())
            current.playing = playing && !buffering
            if (speed != null) current.speed = speed
        }
    }

    /**
     * Persists the current debt and, at most every [SETTLE_INTERVAL_MS], reports
     * it to the server. A paused player is settled straight away.
     */
    fun observe(playing: Boolean, buffering: Boolean, speed: Double? = null) {
        recordPlaybackState(playing, buffering, speed)
        synchronized(lock) {
            val current = watch ?: return
            sampleLocked(current.identity)
            if (!playing || monotonic() - current.settledAt >= SETTLE_INTERVAL_MS) {
                settleLocked(current.identity, pause = false)
            }
        }
    }

    /** Saves the latest debt without switching the metered state. */
    fun sampleCurrentState(speed: Double? = null) {
        if (speed != null) UsageLimits.requireSpeed(speed)
        synchronized(lock) {
            val current = watch ?: return
            current.captureElapsed(monotonic())
            if (speed != null) current.speed = speed
            sampleLocked(current.identity)
        }
    }

    /** Ends the session, settling whatever it accumulated. */
    fun stopWatch() {
        synchronized(lock) { stopWatchLocked() }
    }

    /**
     * Ends the session without pausing producers, keeping an unknown journal.
     *
     * Used at the exit boundary: the last seconds are saved, but nothing is
     * replayed, so a crash cannot double-charge.
     */
    fun captureForRestore() {
        synchronized(lock) {
            val current = watch ?: return
            sampleLocked(current.identity)
            current.playing = false
            watch = null
        }
    }

    /** Previewing or prepaying a download must not pause actual playback. */
    fun settleForDownload(identity: String) {
        synchronized(lock) {
            if (watch?.identity != identity) {
                settle(identity)
                return
            }
            settleLocked(identity, pause = false)
        }
    }

    private fun stopWatchLocked() {
        val current = watch ?: return
        // Settle before clearing: sampling needs the live watch to capture the
        // last interval between two observations.
        settleLocked(current.identity, pause = true)
        watch = null
    }

    private fun sampleLocked(identity: String) {
        val current = watch ?: return
        if (current.identity != identity) return
        current.captureElapsed(monotonic())
        if (current.unsaved <= 0.0) return
        val amount = current.unsaved
        try {
            val total = debt(identity) + amount
            write(identity) { next -> next.put("usage_seconds", total) }
            current.unsaved -= amount
        } catch (error: Exception) {
            current.captureElapsed(monotonic())
            current.playing = false
            current.suspended = true
            throw error
        }
    }

    /** Sends the accumulated debt; [pause] stops metering for the same account. */
    private fun settleLocked(identity: String, pause: Boolean = true) {
        recover(identity)
        sampleLocked(identity)
        val current = watch
        if (pause && current?.identity == identity) current.playing = false
        if (!isBlocked(identity) && debt(identity) < 1 && current?.identity != identity) return
        guard(identity)
        var seconds = debt(identity).toInt()
        while (seconds > 0) {
            val amount = if (seconds > UsageLimits.MAX_REPORT_SECONDS) {
                UsageLimits.MAX_REPORT_SECONDS
            } else {
                seconds
            }
            val quota = quotas.quota(identity)
            val freeDay = quota.remainingSeconds > UsageLimits.FREE_DAY_SECONDS
            // A free day refuses the report endpoint outright, so the local debt
            // is dropped instead of blocking playback for the rest of the day.
            if (freeDay) {
                write(identity) { next ->
                    next.put("usage_seconds", 0.0)
                    next.remove("usage_pending")
                    next.put("usage_uncertain", false)
                }
                break
            }
            val newDevice = quota.newDevice && quota.remainingSeconds == 0
            if (!newDevice && quota.remainingSeconds < amount) throw insufficientQuota
            val operationId = UUID.randomUUID().toString()
            val pending = JSONObject().apply {
                put("operationId", operationId)
                put("seconds", amount)
                put("balanceBefore", quota.remainingSeconds)
                put("createdAt", clock().toEpochMilli())
                put("state", "submitting")
            }
            write(identity) { next ->
                next.put("usage_pending", pending)
                next.put("usage_uncertain", true)
            }
            var state = try {
                quotas.debit(identity, amount, operationId)
                "confirmed"
            } catch (error: XmlyException) {
                if (error.code == "rejected" && error.definitive) "rejected" else "uncertain"
            } catch (_: Exception) {
                "uncertain"
            }
            // A timeout does not tell whether the charge landed. The live
            // balance does: unchanged means retry next round, lower means it
            // was deducted. Only a figure in between is really ambiguous.
            if (state == "uncertain") state = classifyUnknownDebit(identity, pending)
            AppLog.i("billing", "debit acct=${identity.take(8)} seconds=$amount state=$state")
            if (state == "retry") {
                write(identity) { next ->
                    next.remove("usage_pending")
                    next.put("usage_uncertain", false)
                }
                break
            }
            write(identity) { next ->
                next.remove("usage_pending")
                next.put("usage_uncertain", state == "uncertain")
                if (state == "confirmed") {
                    val left = next.optDouble("usage_seconds", 0.0) - amount
                    next.put("usage_seconds", if (left > 0) left else 0.0)
                }
            }
            if (state == "uncertain") {
                throw XmlyException(
                    "usage_uncertain",
                    "上次扣时结果未知，请先到官方 App 核对并确认是否已扣",
                )
            }
            if (state == "rejected") {
                throw XmlyException("rejected", "喜马拉雅拒绝了扣时请求", definitive = true)
            }
            seconds = debt(identity).toInt()
        }
        if (current?.identity == identity) current.settledAt = monotonic()
    }

    private companion object {
        const val SETTLE_INTERVAL_MS = 120_000L
        const val XmlyClientAnonymous = "anonymous"
        val insufficientQuota = XmlyException(
            "insufficient_quota",
            "听时不足，请前往官方 App 获取听时",
            definitive = true,
        )
    }

    private fun submit(receipt: DownloadReceipt): DownloadReceipt {
        val updated = try {
            val quota = quotas.debit(receipt.accountIdentity, receipt.seconds, receipt.operationId)
            receipt.copy(state = DebitState.confirmed, balanceAfter = quota.remainingSeconds)
        } catch (error: XmlyException) {
            if (error.code == "rejected" && error.definitive) {
                receipt.copy(state = DebitState.rejected)
            } else {
                receipt.copy(state = DebitState.uncertain)
            }
        } catch (_: Exception) {
            receipt.copy(state = DebitState.uncertain)
        }
        write(receipt.accountIdentity) { next ->
            val items = next.getJSONArray("receipts")
            for (index in 0 until items.length()) {
                val entry = items.optJSONObject(index) ?: continue
                if (entry.optString("operationId") == receipt.operationId) {
                    items.put(index, updated.toJson())
                }
            }
            next.remove("usage_pending")
            next.put("usage_uncertain", updated.state == DebitState.uncertain)
            if (updated.state == DebitState.confirmed) {
                val debt = next.optDouble("usage_seconds", 0.0) - updated.seconds
                next.put("usage_seconds", if (debt > 0) debt else 0.0)
            }
        }
        if (updated.state == DebitState.uncertain) {
            throw XmlyException(
                "usage_uncertain",
                "上次扣时结果未知，请先到官方 App 核对并确认是否已扣",
            )
        }
        if (updated.state == DebitState.rejected) {
            throw XmlyException("rejected", "喜马拉雅拒绝了扣时请求", definitive = true)
        }
        return updated
    }

    private fun guard(identity: String) {
        if (!isBlocked(identity)) return
        // An ambiguous debit left over from a network hiccup can usually be
        // settled from the live balance instead of locking playback for good.
        if (reconcilePending(identity)) return
        throw XmlyException("usage_uncertain", "上次扣时结果未知，请先到官方 App 核对并确认是否已扣")
    }

    /**
     * Classifies a debit whose result is unknown by reading the balance.
     *
     * "confirmed": the balance dropped by at least the amount we sent;
     * "retry": the balance did not move, so the charge never landed;
     * "uncertain": anything in between.
     */
    private fun classifyUnknownDebit(identity: String, pending: JSONObject): String {
        val before = pending.optInt("balanceBefore", -1)
        val amount = pending.optInt("seconds", 0)
        if (before < 0 || amount <= 0) return "uncertain"
        return try {
            val after = quotas.quota(identity).remainingSeconds
            when {
                after <= before - amount -> "confirmed"
                after >= before -> "retry"
                else -> "uncertain"
            }
        } catch (_: Exception) {
            "uncertain"
        }
    }

    /** Clears an uncertain pending debit from the live balance, when it can. */
    private fun reconcilePending(identity: String): Boolean {
        val pending = ledger(identity).optJSONObject("usage_pending") ?: return false
        return when (classifyUnknownDebit(identity, pending)) {
            "confirmed" -> {
                val amount = pending.optInt("seconds", 0)
                write(identity) { next ->
                    next.remove("usage_pending")
                    next.put("usage_uncertain", false)
                    val left = next.optDouble("usage_seconds", 0.0) - amount
                    next.put("usage_seconds", if (left > 0) left else 0.0)
                }
                true
            }
            "retry" -> {
                write(identity) { next ->
                    next.remove("usage_pending")
                    next.put("usage_uncertain", false)
                }
                true
            }
            else -> false
        }
    }

    private fun ledger(identity: String): JSONObject {
        val accounts = storage.state().optJSONObject("accounts")
            ?: throw XmlyException("missing_account", "请先登录原账号")
        val account = accounts.optJSONObject(identity)
            ?: throw XmlyException("missing_account", "请先登录原账号")
        if (!account.isNull("ledger") && account.opt("ledger") !is JSONObject) {
            throw XmlyException("invalid_ledger", "听时记录损坏，请保留资料")
        }
        return account.optJSONObject("ledger") ?: JSONObject()
    }

    private fun write(identity: String, update: (JSONObject) -> Unit) {
        storage.transaction { state ->
            val accounts = state.optJSONObject("accounts")
                ?: throw XmlyException("missing_account", "请先登录原账号")
            val account = accounts.optJSONObject(identity)
                ?: throw XmlyException("missing_account", "请先登录原账号")
            val existing = account.opt("ledger")
            if (existing != null && existing !is JSONObject) {
                throw XmlyException("invalid_ledger", "听时记录损坏，请保留资料")
            }
            val ledger = account.optJSONObject("ledger") ?: JSONObject().also {
                it.put("receipts", JSONArray())
                it.put("usage_seconds", 0.0)
                account.put("ledger", it)
            }
            if (!ledger.has("receipts")) ledger.put("receipts", JSONArray())
            update(ledger)
            // Validate the receipt shapes before the transaction commits.
            receiptsOf(ledger)
        }
    }

    private fun receiptsOf(ledger: JSONObject): List<DownloadReceipt> {
        val items = ledger.optJSONArray("receipts") ?: return emptyList()
        return (0 until items.length()).map { index -> DownloadReceipt.fromJson(items.getJSONObject(index)) }
    }
}
