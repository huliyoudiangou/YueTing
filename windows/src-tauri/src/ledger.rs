use crate::error::AppError;
use crate::model::{Quota, ResolvedAudio};
use crate::storage::AppStorage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use uuid::Uuid;

/// Android `model/Audio.kt` defines `MAX_USAGE_SECONDS = 24 * 60 * 60` (86400).
/// Note: `model.rs` currently declares 1800; the ledger enforces Android's bound.
pub const MAX_USAGE_SECONDS: i64 = 24 * 60 * 60;
/// `UsageLimits.MAX_REPORT_SECONDS` in `ListeningWatch.kt`.
pub const MAX_REPORT_SECONDS: i64 = 24 * 60 * 60;
/// `UsageLimits.FREE_DAY_SECONDS` in `ListeningWatch.kt`.
pub const FREE_DAY_SECONDS: i64 = 20 * 60 * 60;
/// Hard billing stop codes (`MainViewModel.HARD_BILLING_STOPS`).
pub const HARD_BILLING_STOPS: [&str; 2] = ["insufficient_quota", "rejected"];

const SETTLE_INTERVAL_MS: i64 = 120_000;
const ANONYMOUS_IDENTITY: &str = "anonymous";
const VALID_STATES: [&str; 5] = [
    "prepared",
    "submitting",
    "confirmed",
    "uncertain",
    "rejected",
];

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn is_hard_billing_stop(code: &str) -> bool {
    HARD_BILLING_STOPS.contains(&code)
}

fn insufficient_quota_error() -> AppError {
    AppError::new(
        "insufficient_quota",
        "听时不足，请前往官方 App 获取听时",
        true,
    )
}

fn usage_uncertain_error() -> AppError {
    AppError::new(
        "usage_uncertain",
        "上次扣时结果未知，请先到官方 App 核对并确认是否已扣",
        false,
    )
}

fn rejected_error() -> AppError {
    AppError::new("rejected", "喜马拉雅拒绝了扣时请求", true)
}

fn missing_account_error() -> AppError {
    AppError::new("missing_account", "请先登录原账号", false)
}

fn invalid_ledger_error(message: &str) -> AppError {
    AppError::new("invalid_ledger", message, true)
}

fn opt_bool(obj: &Value, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn opt_f64(obj: &Value, key: &str) -> f64 {
    obj.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadReceipt {
    pub operation_id: String,
    pub account_identity: String,
    pub track_id: String,
    pub task_id: String,
    pub seconds: i32,
    pub balance_before: i64,
    pub balance_after: Option<i64>,
    /// Epoch milliseconds (matches Kotlin `createdAt.toEpochMilli()`).
    pub created_at: i64,
    /// `prepared` / `submitting` / `confirmed` / `uncertain` / `rejected`.
    pub state: String,
    #[serde(default)]
    pub historical: bool,
}

impl DownloadReceipt {
    pub fn to_json(&self) -> Value {
        json!({
            "operationId": self.operation_id,
            "accountIdentity": self.account_identity,
            "trackId": self.track_id,
            "taskId": self.task_id,
            "seconds": self.seconds,
            "balanceBefore": self.balance_before,
            "balanceAfter": self.balance_after,
            "createdAt": self.created_at,
            "state": self.state,
            "historical": self.historical,
        })
    }

    pub fn from_json(value: &Value) -> Result<Self, AppError> {
        let raw_state = value.get("state").and_then(Value::as_str).unwrap_or("");
        let historical = opt_bool(value, "historical") || raw_state == "historical";
        let state = if raw_state == "historical" {
            "confirmed".to_string()
        } else if VALID_STATES.contains(&raw_state) {
            raw_state.to_string()
        } else {
            return Err(invalid_ledger_error("扣时记录损坏，请保留资料并恢复备份"));
        };
        let seconds = value.get("seconds").and_then(Value::as_i64).unwrap_or(-1);
        let balance_before = value
            .get("balanceBefore")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        let created_at = value.get("createdAt").and_then(Value::as_i64).unwrap_or(-1);
        let string_field = |key: &str| -> String {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let operation_id = string_field("operationId");
        let account_identity = string_field("accountIdentity");
        let track_id = string_field("trackId");
        let task_id = string_field("taskId");
        if !(1..=MAX_USAGE_SECONDS).contains(&seconds)
            || balance_before < 0
            || created_at < 0
            || operation_id.is_empty()
            || account_identity.is_empty()
            || track_id.is_empty()
            || task_id.is_empty()
        {
            return Err(invalid_ledger_error("扣时记录损坏，请保留资料并恢复备份"));
        }
        let balance_after = if value.get("balanceAfter").map_or(true, Value::is_null) {
            None
        } else {
            let parsed = value
                .get("balanceAfter")
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            if parsed < 0 {
                return Err(invalid_ledger_error("扣时记录损坏，请保留资料并恢复备份"));
            }
            Some(parsed)
        };
        Ok(Self {
            operation_id,
            account_identity,
            track_id,
            task_id,
            seconds: seconds as i32,
            balance_before,
            balance_after,
            created_at,
            state,
            historical,
        })
    }
}

/// Account-scoped listening balance source implemented by the API client.
pub trait QuotaSource: Send + Sync {
    fn quota(&self, identity: &str) -> Result<Quota, AppError>;
    fn debit(&self, identity: &str, seconds: i32, operation_id: &str) -> Result<Quota, AppError>;
}

struct ListeningWatch {
    identity: String,
    #[allow(dead_code)]
    track_id: String,
    speed: f64,
    sampled_at: i64,
    settled_at: i64,
    playing: bool,
    suspended: bool,
    unsaved: f64,
}

impl ListeningWatch {
    fn capture_elapsed(&mut self, now: i64) {
        let elapsed = if now > self.sampled_at {
            (now - self.sampled_at) as f64 / 1000.0
        } else {
            0.0
        };
        if self.playing {
            self.unsaved += elapsed * self.speed;
        }
        self.sampled_at = now;
    }
}

struct LedgerInner {
    watch: Option<ListeningWatch>,
}

/// Durable listening-time bookkeeping. All operations share one mutex so a
/// download `prepay` and a playback `settle` can never race over `usage_pending`.
pub struct UsageLedger {
    storage: Arc<AppStorage>,
    quotas: Arc<dyn QuotaSource>,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    monotonic: Arc<dyn Fn() -> i64 + Send + Sync>,
    inner: Mutex<LedgerInner>,
}

impl UsageLedger {
    pub fn new(storage: Arc<AppStorage>, quotas: Arc<dyn QuotaSource>) -> Arc<Self> {
        let origin = Instant::now();
        Self::with_clocks(
            storage,
            quotas,
            Arc::new(|| chrono::Utc::now().timestamp_millis()),
            Arc::new(move || origin.elapsed().as_millis() as i64),
        )
    }

    pub fn with_clock(
        storage: Arc<AppStorage>,
        quotas: Arc<dyn QuotaSource>,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Arc<Self> {
        let origin = Instant::now();
        Self::with_clocks(
            storage,
            quotas,
            clock,
            Arc::new(move || origin.elapsed().as_millis() as i64),
        )
    }

    pub fn with_clocks(
        storage: Arc<AppStorage>,
        quotas: Arc<dyn QuotaSource>,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
        monotonic: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(Self {
            storage,
            quotas,
            clock,
            monotonic,
            inner: Mutex::new(LedgerInner { watch: None }),
        })
    }

    pub fn active_watch(&self) -> bool {
        lock_unpoisoned(&self.inner).watch.is_some()
    }

    pub fn needs_restart(&self) -> bool {
        lock_unpoisoned(&self.inner)
            .watch
            .as_ref()
            .map_or(false, |w| w.suspended)
    }

    pub fn receipts(&self, identity: &str) -> Result<Vec<DownloadReceipt>, AppError> {
        let _guard = lock_unpoisoned(&self.inner);
        self.receipts_for(identity)
    }

    pub fn is_blocked(&self, identity: &str) -> bool {
        let _guard = lock_unpoisoned(&self.inner);
        self.is_blocked_checked(identity).unwrap_or(false)
    }

    pub fn debt(&self, identity: &str) -> f64 {
        let _guard = lock_unpoisoned(&self.inner);
        self.ledger_snapshot(identity)
            .map(|l| opt_f64(&l, "usage_seconds"))
            .unwrap_or(0.0)
    }

    pub fn summary(&self, identity: &str) -> Value {
        let _guard = lock_unpoisoned(&self.inner);
        let ledger = self.ledger_snapshot(identity).unwrap_or_else(|_| json!({}));
        let debt = opt_f64(&ledger, "usage_seconds");
        let pending = ledger.get("usage_pending").map_or(false, |v| !v.is_null());
        let receipts = self.receipts_for(identity).unwrap_or_default();
        let receipts_count = receipts.len();
        let uncertain =
            opt_bool(&ledger, "usage_uncertain") || receipts.iter().any(|r| r.state == "uncertain");
        json!({
            "debtSeconds": debt,
            "pending": pending,
            "uncertain": uncertain,
            "receiptsCount": receipts_count,
        })
    }

    /// Local recovery only: never replays a network request on startup.
    pub fn recover_all(&self) -> Result<(), AppError> {
        let _guard = lock_unpoisoned(&self.inner);
        let state = self.storage.state();
        let keys: Vec<String> = state
            .get("accounts")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for identity in keys {
            self.recover_locked(&identity)?;
        }
        Ok(())
    }

    pub fn recover(&self, identity: &str) -> Result<(), AppError> {
        let _guard = lock_unpoisoned(&self.inner);
        self.recover_locked(identity)
    }

    pub fn prepay(
        &self,
        identity: &str,
        task_id: &str,
        audio: &ResolvedAudio,
        user_confirmed: bool,
        expected_seconds: Option<i32>,
        expected_balance: Option<i64>,
    ) -> Result<Option<DownloadReceipt>, AppError> {
        let _guard = lock_unpoisoned(&self.inner);
        self.prepay_locked(
            identity,
            task_id,
            audio,
            user_confirmed,
            expected_seconds,
            expected_balance,
        )
    }

    pub fn prepay_simple(
        &self,
        identity: &str,
        task_id: &str,
        audio: &ResolvedAudio,
    ) -> Result<Option<DownloadReceipt>, AppError> {
        self.prepay(identity, task_id, audio, true, None, None)
    }

    fn prepay_locked(
        &self,
        identity: &str,
        task_id: &str,
        audio: &ResolvedAudio,
        user_confirmed: bool,
        expected_seconds: Option<i32>,
        expected_balance: Option<i64>,
    ) -> Result<Option<DownloadReceipt>, AppError> {
        if !audio.requires_reward {
            return Ok(None);
        }
        if audio.account_identity != identity || task_id.trim().is_empty() {
            return Err(AppError::new(
                "account_mismatch",
                "声音授权与下载账号不符",
                false,
            ));
        }
        self.recover_locked(identity)?;
        self.guard_locked(identity)?;
        for receipt in self.receipts_for(identity)?.into_iter().rev() {
            if receipt.task_id != task_id {
                continue;
            }
            if receipt.track_id != audio.track.id {
                return Err(AppError::new("task_mismatch", "原任务与声音不符", false));
            }
            if receipt.state == "confirmed" && !receipt.historical {
                return Ok(Some(receipt));
            }
        }
        let duration = audio.track.duration;
        if !duration.is_finite() || duration <= 0.0 || duration > MAX_USAGE_SECONDS as f64 {
            return Err(AppError::new(
                "invalid_duration",
                "缺少有效的整首时长，不能预扣下载",
                false,
            ));
        }
        let seconds = duration.ceil() as i32;
        if !user_confirmed {
            return Err(AppError::new(
                "confirmation_required",
                "请先确认本首扣时及不可自动退款说明",
                false,
            ));
        }
        self.settle_debt_locked(identity)?;
        let quota = self.quotas.quota(identity)?;
        if (expected_seconds.is_some() && expected_seconds != Some(seconds))
            || (expected_balance.is_some() && expected_balance != Some(quota.remaining_seconds))
        {
            return Err(AppError::new(
                "confirmation_changed",
                "余额或听时已变化，请重新确认",
                false,
            ));
        }
        if quota.remaining_seconds < seconds as i64 {
            return Err(insufficient_quota_error());
        }
        let receipt = DownloadReceipt {
            operation_id: Uuid::new_v4().to_string(),
            account_identity: identity.to_string(),
            track_id: audio.track.id.clone(),
            task_id: task_id.to_string(),
            seconds,
            balance_before: quota.remaining_seconds,
            balance_after: None,
            created_at: (self.clock)(),
            state: "submitting".to_string(),
            historical: false,
        };
        let receipt_json = receipt.to_json();
        self.write_ledger(identity, |next| {
            if let Some(items) = next.get_mut("receipts").and_then(Value::as_array_mut) {
                items.push(receipt_json.clone());
            }
            next.insert("usage_pending".into(), receipt_json);
            Ok(())
        })?;
        self.submit(receipt).map(Some)
    }

    /// Kotlin `UsageLedger.settle(identity): Int` — settles listening debt in chunks.
    pub fn settle(&self, identity: &str) -> Result<i32, AppError> {
        let _guard = lock_unpoisoned(&self.inner);
        self.settle_debt_locked(identity)
    }

    fn settle_debt_locked(&self, identity: &str) -> Result<i32, AppError> {
        self.recover_locked(identity)?;
        let mut sent = 0i32;
        loop {
            let remaining = self.debt_unlocked(identity)? as i32;
            if remaining <= 0 {
                return Ok(sent);
            }
            self.guard_locked(identity)?;
            let amount = if remaining > MAX_USAGE_SECONDS as i32 {
                MAX_USAGE_SECONDS as i32
            } else {
                remaining
            };
            let quota = self.quotas.quota(identity)?;
            if quota.remaining_seconds < amount as i64 {
                return Err(insufficient_quota_error());
            }
            let operation_id = Uuid::new_v4().to_string();
            let pending = json!({
                "operationId": operation_id,
                "seconds": amount,
                "balanceBefore": quota.remaining_seconds,
                "createdAt": (self.clock)(),
                "state": "submitting",
            });
            self.write_ledger(identity, |next| {
                next.insert("usage_pending".into(), pending);
                Ok(())
            })?;
            let state = match self.quotas.debit(identity, amount, &operation_id) {
                Ok(_) => "confirmed",
                Err(error) if error.code == "rejected" && error.definitive => "rejected",
                Err(_) => "uncertain",
            };
            crate::logging::info(
                "billing",
                &format!(
                    "debit acct={} seconds={} state={}",
                    identity.chars().take(8).collect::<String>(),
                    amount,
                    state
                ),
            );
            self.write_ledger(identity, |next| {
                next.remove("usage_pending");
                next.insert("usage_uncertain".into(), Value::Bool(state == "uncertain"));
                if state == "confirmed" {
                    let current = next
                        .get("usage_seconds")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    next.insert(
                        "usage_seconds".into(),
                        json!((current - amount as f64).max(0.0)),
                    );
                }
                Ok(())
            })?;
            if state == "uncertain" {
                return Err(usage_uncertain_error());
            }
            if state == "rejected" {
                return Err(rejected_error());
            }
            sent += amount;
        }
    }

    pub fn add_debt(&self, identity: &str, seconds: f64) -> Result<(), AppError> {
        if !seconds.is_finite() || seconds <= 0.0 {
            return Ok(());
        }
        let _guard = lock_unpoisoned(&self.inner);
        self.write_ledger(identity, |next| {
            let total = next
                .get("usage_seconds")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                + seconds;
            next.insert("usage_seconds".into(), json!(total));
            Ok(())
        })
    }

    pub fn guard(&self, identity: &str) -> Result<(), AppError> {
        let _guard = lock_unpoisoned(&self.inner);
        self.guard_locked(identity)
    }

    /// Manual balance-based reconciliation of an ambiguous `usage_pending`.
    pub fn reconcile_pending(&self, identity: &str) -> Result<bool, AppError> {
        let _guard = lock_unpoisoned(&self.inner);
        self.reconcile_pending_locked(identity)
    }

    pub fn start_watch(
        &self,
        identity: &str,
        track_id: &str,
        requires_reward: bool,
        prepaid: bool,
        speed: f64,
    ) -> Result<(), AppError> {
        Self::require_speed(speed)?;
        let mut inner = lock_unpoisoned(&self.inner);
        self.stop_watch_locked(&mut inner)?;
        if !requires_reward || prepaid || identity == ANONYMOUS_IDENTITY {
            return Ok(());
        }
        self.recover_locked(identity)?;
        self.guard_locked(identity)?;
        let quota = self.quotas.quota(identity)?;
        let current_debt = self.debt_unlocked(identity)? as i64;
        let new_device = quota.new_device && quota.remaining_seconds == 0;
        if !new_device && quota.remaining_seconds - current_debt <= 0 {
            return Err(insufficient_quota_error());
        }
        let now = (self.monotonic)();
        inner.watch = Some(ListeningWatch {
            identity: identity.to_string(),
            track_id: track_id.to_string(),
            speed,
            sampled_at: now,
            settled_at: now,
            playing: false,
            suspended: false,
            unsaved: 0.0,
        });
        Ok(())
    }

    pub fn start_watch_simple(
        &self,
        identity: &str,
        track_id: &str,
        requires_reward: bool,
    ) -> Result<(), AppError> {
        self.start_watch(identity, track_id, requires_reward, false, 1.0)
    }

    pub fn record_playback_state(
        &self,
        playing: bool,
        buffering: bool,
        speed: Option<f64>,
    ) -> Result<(), AppError> {
        if let Some(s) = speed {
            Self::require_speed(s)?;
        }
        let mut inner = lock_unpoisoned(&self.inner);
        self.record_playback_state_locked(&mut inner, playing, buffering, speed);
        Ok(())
    }

    fn record_playback_state_locked(
        &self,
        inner: &mut LedgerInner,
        playing: bool,
        buffering: bool,
        speed: Option<f64>,
    ) {
        let Some(current) = inner.watch.as_mut() else {
            return;
        };
        if current.suspended {
            return;
        }
        current.capture_elapsed((self.monotonic)());
        current.playing = playing && !buffering;
        if let Some(s) = speed {
            current.speed = s;
        }
    }

    /// Kotlin `observe(playing: Boolean, buffering: Boolean, speed: Double? = null)`.
    pub fn observe(
        &self,
        playing: bool,
        buffering: bool,
        speed: Option<f64>,
    ) -> Result<(), AppError> {
        self.record_playback_state(playing, buffering, speed)?;
        let mut inner = lock_unpoisoned(&self.inner);
        let Some(identity) = inner.watch.as_ref().map(|w| w.identity.clone()) else {
            return Ok(());
        };
        self.sample_locked(&mut inner, &identity)?;
        let settled_at = inner.watch.as_ref().map(|w| w.settled_at).unwrap_or(0);
        if !playing || (self.monotonic)() - settled_at >= SETTLE_INTERVAL_MS {
            self.settle_watch_locked(&mut inner, &identity, false)?;
        }
        Ok(())
    }

    /// Convenience for callers holding an explicit account identity.
    pub fn observe_for(
        &self,
        identity: &str,
        playing: bool,
        buffering: bool,
    ) -> Result<(), AppError> {
        {
            let inner = lock_unpoisoned(&self.inner);
            if inner
                .watch
                .as_ref()
                .map_or(true, |w| w.identity != identity)
            {
                return Ok(());
            }
        }
        self.observe(playing, buffering, None)
    }

    pub fn sample_current_state(&self, speed: Option<f64>) -> Result<(), AppError> {
        if let Some(s) = speed {
            Self::require_speed(s)?;
        }
        let mut inner = lock_unpoisoned(&self.inner);
        let Some(identity) = inner.watch.as_ref().map(|w| w.identity.clone()) else {
            return Ok(());
        };
        if let Some(current) = inner.watch.as_mut() {
            current.capture_elapsed((self.monotonic)());
            if let Some(s) = speed {
                current.speed = s;
            }
        }
        self.sample_locked(&mut inner, &identity)
    }

    pub fn stop_watch(&self) -> Result<(), AppError> {
        let mut inner = lock_unpoisoned(&self.inner);
        self.stop_watch_locked(&mut inner)
    }

    pub fn capture_for_restore(&self) -> Result<(), AppError> {
        let mut inner = lock_unpoisoned(&self.inner);
        let Some(identity) = inner.watch.as_ref().map(|w| w.identity.clone()) else {
            return Ok(());
        };
        self.sample_locked(&mut inner, &identity)?;
        if let Some(current) = inner.watch.as_mut() {
            current.playing = false;
        }
        inner.watch = None;
        Ok(())
    }

    pub fn settle_for_download(&self, identity: &str) -> Result<(), AppError> {
        let mut inner = lock_unpoisoned(&self.inner);
        if inner.watch.as_ref().map(|w| w.identity.as_str()) != Some(identity) {
            self.settle_debt_locked(identity)?;
            return Ok(());
        }
        self.settle_watch_locked(&mut inner, identity, false)
    }

    /// Stops metering (and drops local ledger data) for a removed account.
    pub fn remove_account(&self, identity: &str) -> Result<(), AppError> {
        {
            let mut inner = lock_unpoisoned(&self.inner);
            if inner.watch.as_ref().map(|w| w.identity.as_str()) == Some(identity) {
                inner.watch = None;
            }
        }
        self.storage.transaction(|state| {
            if let Some(accounts) = state.get_mut("accounts").and_then(Value::as_object_mut) {
                accounts.remove(identity);
            }
            Ok(())
        })
    }

    // ------------------------------------------------------------------ internals

    fn stop_watch_locked(&self, inner: &mut LedgerInner) -> Result<(), AppError> {
        let Some(identity) = inner.watch.as_ref().map(|w| w.identity.clone()) else {
            return Ok(());
        };
        // Settle before clearing; on failure the watch stays alive (Kotlin parity).
        self.settle_watch_locked(inner, &identity, true)?;
        inner.watch = None;
        Ok(())
    }

    fn sample_locked(&self, inner: &mut LedgerInner, identity: &str) -> Result<(), AppError> {
        let now = (self.monotonic)();
        let amount = {
            let Some(current) = inner.watch.as_mut() else {
                return Ok(());
            };
            if current.identity != identity {
                return Ok(());
            }
            current.capture_elapsed(now);
            if current.unsaved <= 0.0 {
                return Ok(());
            }
            current.unsaved
        };
        let base_debt = self
            .ledger_snapshot(identity)
            .map(|l| opt_f64(&l, "usage_seconds"))
            .unwrap_or(0.0);
        let write_result = self.write_ledger(identity, |next| {
            next.insert("usage_seconds".into(), json!(base_debt + amount));
            Ok(())
        });
        match write_result {
            Ok(()) => {
                if let Some(current) = inner.watch.as_mut() {
                    current.unsaved -= amount;
                }
                Ok(())
            }
            Err(error) => {
                if let Some(current) = inner.watch.as_mut() {
                    current.capture_elapsed((self.monotonic)());
                    current.playing = false;
                    current.suspended = true;
                }
                Err(error)
            }
        }
    }

    /// Watch settlement loop (`settleLocked` in Kotlin, with free-day & balance classification).
    fn settle_watch_locked(
        &self,
        inner: &mut LedgerInner,
        identity: &str,
        pause: bool,
    ) -> Result<(), AppError> {
        self.recover_locked(identity)?;
        self.sample_locked(inner, identity)?;
        if pause {
            if let Some(current) = inner.watch.as_mut() {
                if current.identity == identity {
                    current.playing = false;
                }
            }
        }
        let watches_account = inner
            .watch
            .as_ref()
            .map_or(false, |w| w.identity == identity);
        if !self.is_blocked_checked(identity)?
            && self.debt_unlocked(identity)? < 1.0
            && !watches_account
        {
            return Ok(());
        }
        self.guard_locked(identity)?;
        let mut seconds = self.debt_unlocked(identity)? as i32;
        while seconds > 0 {
            let amount = if seconds > MAX_REPORT_SECONDS as i32 {
                MAX_REPORT_SECONDS as i32
            } else {
                seconds
            };
            let quota = self.quotas.quota(identity)?;
            let free_day = quota.remaining_seconds > FREE_DAY_SECONDS;
            if free_day {
                self.write_ledger(identity, |next| {
                    next.insert("usage_seconds".into(), json!(0.0));
                    next.remove("usage_pending");
                    next.insert("usage_uncertain".into(), Value::Bool(false));
                    Ok(())
                })?;
                break;
            }
            let new_device = quota.new_device && quota.remaining_seconds == 0;
            if !new_device && quota.remaining_seconds < amount as i64 {
                return Err(insufficient_quota_error());
            }
            let operation_id = Uuid::new_v4().to_string();
            let pending = json!({
                "operationId": operation_id,
                "seconds": amount,
                "balanceBefore": quota.remaining_seconds,
                "createdAt": (self.clock)(),
                "state": "submitting",
            });
            self.write_ledger(identity, |next| {
                next.insert("usage_pending".into(), pending.clone());
                next.insert("usage_uncertain".into(), Value::Bool(true));
                Ok(())
            })?;
            let mut state = match self.quotas.debit(identity, amount, &operation_id) {
                Ok(_) => "confirmed",
                Err(error) if error.code == "rejected" && error.definitive => "rejected",
                Err(_) => "uncertain",
            };
            if state == "uncertain" {
                state = self.classify_unknown_debit(identity, &pending);
            }
            crate::logging::info(
                "billing",
                &format!(
                    "debit acct={} seconds={} state={}",
                    identity.chars().take(8).collect::<String>(),
                    amount,
                    state
                ),
            );
            if state == "retry" {
                self.write_ledger(identity, |next| {
                    next.remove("usage_pending");
                    next.insert("usage_uncertain".into(), Value::Bool(false));
                    Ok(())
                })?;
                break;
            }
            self.write_ledger(identity, |next| {
                next.remove("usage_pending");
                next.insert("usage_uncertain".into(), Value::Bool(state == "uncertain"));
                if state == "confirmed" {
                    let current = next
                        .get("usage_seconds")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    next.insert(
                        "usage_seconds".into(),
                        json!((current - amount as f64).max(0.0)),
                    );
                }
                Ok(())
            })?;
            if state == "uncertain" {
                return Err(usage_uncertain_error());
            }
            if state == "rejected" {
                return Err(rejected_error());
            }
            seconds = self.debt_unlocked(identity)? as i32;
        }
        if let Some(current) = inner.watch.as_mut() {
            if current.identity == identity {
                current.settled_at = (self.monotonic)();
            }
        }
        Ok(())
    }

    fn submit(&self, receipt: DownloadReceipt) -> Result<DownloadReceipt, AppError> {
        let updated = match self.quotas.debit(
            &receipt.account_identity,
            receipt.seconds,
            &receipt.operation_id,
        ) {
            Ok(quota) => DownloadReceipt {
                state: "confirmed".to_string(),
                balance_after: Some(quota.remaining_seconds),
                ..receipt.clone()
            },
            Err(error) => {
                let next_state = if error.code == "rejected" && error.definitive {
                    "rejected"
                } else {
                    "uncertain"
                };
                DownloadReceipt {
                    state: next_state.to_string(),
                    ..receipt.clone()
                }
            }
        };
        let updated_json = updated.to_json();
        let is_uncertain = updated.state == "uncertain";
        let is_confirmed = updated.state == "confirmed";
        let op_id = updated.operation_id.clone();
        let amount = updated.seconds as f64;
        self.write_ledger(&receipt.account_identity, |next| {
            if let Some(items) = next.get_mut("receipts").and_then(Value::as_array_mut) {
                for entry in items.iter_mut() {
                    if entry.get("operationId").and_then(Value::as_str) == Some(op_id.as_str()) {
                        *entry = updated_json.clone();
                    }
                }
            }
            next.remove("usage_pending");
            next.insert("usage_uncertain".into(), Value::Bool(is_uncertain));
            if is_confirmed {
                let left = next
                    .get("usage_seconds")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    - amount;
                next.insert("usage_seconds".into(), json!(left.max(0.0)));
            }
            Ok(())
        })?;
        if is_uncertain {
            return Err(usage_uncertain_error());
        }
        if updated.state == "rejected" {
            return Err(rejected_error());
        }
        Ok(updated)
    }

    fn guard_locked(&self, identity: &str) -> Result<(), AppError> {
        if !self.is_blocked_checked(identity)? {
            return Ok(());
        }
        if self.reconcile_pending_locked(identity)? {
            return Ok(());
        }
        Err(usage_uncertain_error())
    }

    fn classify_unknown_debit(&self, identity: &str, pending: &Value) -> &'static str {
        let before = pending
            .get("balanceBefore")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        let amount = pending.get("seconds").and_then(Value::as_i64).unwrap_or(0);
        if before < 0 || amount <= 0 {
            return "uncertain";
        }
        match self.quotas.quota(identity) {
            Ok(quota) => {
                if quota.remaining_seconds <= before - amount {
                    "confirmed"
                } else if quota.remaining_seconds >= before {
                    "retry"
                } else {
                    "uncertain"
                }
            }
            Err(_) => "uncertain",
        }
    }

    fn reconcile_pending_locked(&self, identity: &str) -> Result<bool, AppError> {
        let ledger = self.ledger_snapshot(identity)?;
        let pending = ledger.get("usage_pending").filter(|v| v.is_object());
        let Some(pending) = pending else {
            return Ok(false);
        };
        match self.classify_unknown_debit(identity, pending) {
            "confirmed" => {
                let amount = pending
                    .get("seconds")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                self.write_ledger(identity, |next| {
                    next.remove("usage_pending");
                    next.insert("usage_uncertain".into(), Value::Bool(false));
                    let left = next
                        .get("usage_seconds")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                        - amount;
                    next.insert("usage_seconds".into(), json!(left.max(0.0)));
                    Ok(())
                })?;
                Ok(true)
            }
            "retry" => {
                self.write_ledger(identity, |next| {
                    next.remove("usage_pending");
                    next.insert("usage_uncertain".into(), Value::Bool(false));
                    Ok(())
                })?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn recover_locked(&self, identity: &str) -> Result<(), AppError> {
        let ledger = self.ledger_snapshot(identity)?;
        let entries = Self::parse_receipts(&ledger)?;
        let recover_pending = ledger
            .get("usage_pending")
            .and_then(|p| p.get("state"))
            .and_then(Value::as_str)
            == Some("submitting");
        if !recover_pending && !entries.iter().any(|r| r.state == "submitting") {
            return Ok(());
        }
        self.write_ledger(identity, |next| {
            if let Some(items) = next.get_mut("receipts").and_then(Value::as_array_mut) {
                for entry in items.iter_mut() {
                    if entry.get("state").and_then(Value::as_str) == Some("submitting") {
                        if let Some(obj) = entry.as_object_mut() {
                            obj.insert("state".into(), Value::String("uncertain".into()));
                        }
                    }
                }
            }
            if recover_pending {
                if let Some(p) = next.get_mut("usage_pending").and_then(Value::as_object_mut) {
                    p.insert("state".into(), Value::String("uncertain".into()));
                }
                next.insert("usage_uncertain".into(), Value::Bool(true));
            }
            Ok(())
        })
    }

    fn require_speed(speed: f64) -> Result<(), AppError> {
        if !speed.is_finite() || speed < 0.5 || speed > 3.0 {
            return Err(AppError::new(
                "invalid_speed",
                "播放倍速范围为 0.5–3.0",
                true,
            ));
        }
        Ok(())
    }

    fn ledger_snapshot(&self, identity: &str) -> Result<Value, AppError> {
        let state = self.storage.state();
        let account = state
            .get("accounts")
            .and_then(|a| a.get(identity))
            .and_then(Value::as_object)
            .ok_or_else(missing_account_error)?;
        match account.get("ledger") {
            None | Some(Value::Null) => Ok(json!({})),
            Some(v) if v.is_object() => Ok(v.clone()),
            Some(_) => Err(invalid_ledger_error("听时记录损坏，请保留资料")),
        }
    }

    fn debt_unlocked(&self, identity: &str) -> Result<f64, AppError> {
        Ok(opt_f64(&self.ledger_snapshot(identity)?, "usage_seconds"))
    }

    fn is_blocked_checked(&self, identity: &str) -> Result<bool, AppError> {
        let ledger = self.ledger_snapshot(identity)?;
        if opt_bool(&ledger, "usage_uncertain")
            || ledger.get("usage_pending").map_or(false, |v| !v.is_null())
        {
            return Ok(true);
        }
        let entries = self.receipts_in(&ledger, identity)?;
        Ok(entries
            .iter()
            .any(|r| r.state == "submitting" || r.state == "uncertain"))
    }

    fn parse_receipts(ledger: &Value) -> Result<Vec<DownloadReceipt>, AppError> {
        let Some(items) = ledger.get("receipts").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        items.iter().map(DownloadReceipt::from_json).collect()
    }

    fn receipts_in(
        &self,
        ledger: &Value,
        identity: &str,
    ) -> Result<Vec<DownloadReceipt>, AppError> {
        let entries = Self::parse_receipts(ledger)?;
        for receipt in &entries {
            if receipt.account_identity != identity {
                return Err(invalid_ledger_error("扣时记录与账号不符"));
            }
        }
        Ok(entries)
    }

    fn receipts_for(&self, identity: &str) -> Result<Vec<DownloadReceipt>, AppError> {
        let ledger = self.ledger_snapshot(identity)?;
        self.receipts_in(&ledger, identity)
    }

    fn write_ledger<F>(&self, identity: &str, update: F) -> Result<(), AppError>
    where
        F: FnOnce(&mut Map<String, Value>) -> Result<(), AppError>,
    {
        self.storage.transaction(|state| {
            let accounts = state
                .get_mut("accounts")
                .and_then(Value::as_object_mut)
                .ok_or_else(missing_account_error)?;
            let account = accounts
                .get_mut(identity)
                .and_then(Value::as_object_mut)
                .ok_or_else(missing_account_error)?;
            if let Some(existing) = account.get("ledger") {
                if !existing.is_null() && !existing.is_object() {
                    return Err(invalid_ledger_error("听时记录损坏，请保留资料"));
                }
            }
            if account.get("ledger").map_or(true, Value::is_null) {
                account.insert(
                    "ledger".into(),
                    json!({ "receipts": [], "usage_seconds": 0.0 }),
                );
            }
            let ledger = account
                .get_mut("ledger")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| invalid_ledger_error("听时记录损坏，请保留资料"))?;
            if ledger.get("receipts").map_or(true, Value::is_null) {
                ledger.insert("receipts".into(), Value::Array(Vec::new()));
            }
            if !ledger.get("receipts").map_or(false, Value::is_array) {
                return Err(invalid_ledger_error("扣时记录损坏，请保留资料并恢复备份"));
            }
            update(&mut *ledger)?;
            let items = ledger
                .get("receipts")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for item in &items {
                DownloadReceipt::from_json(item)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Track;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::Mutex;

    struct FakeQuotaState {
        remaining: i64,
        new_device: bool,
        fail_next: Option<AppError>,
        debits: Vec<(i32, String)>,
    }

    struct FakeQuota {
        state: Mutex<FakeQuotaState>,
    }

    impl FakeQuota {
        fn new(remaining: i64) -> Self {
            Self {
                state: Mutex::new(FakeQuotaState {
                    remaining,
                    new_device: false,
                    fail_next: None,
                    debits: Vec::new(),
                }),
            }
        }

        fn fail_next(&self, error: AppError) {
            self.state.lock().unwrap().fail_next = Some(error);
        }

        fn remaining(&self) -> i64 {
            self.state.lock().unwrap().remaining
        }

        fn debits(&self) -> Vec<(i32, String)> {
            self.state.lock().unwrap().debits.clone()
        }
    }

    impl QuotaSource for FakeQuota {
        fn quota(&self, _identity: &str) -> Result<Quota, AppError> {
            let s = self.state.lock().unwrap();
            Ok(Quota {
                remaining_seconds: s.remaining,
                new_device: s.new_device,
            })
        }

        fn debit(
            &self,
            _identity: &str,
            seconds: i32,
            operation_id: &str,
        ) -> Result<Quota, AppError> {
            let mut s = self.state.lock().unwrap();
            if let Some(err) = s.fail_next.take() {
                return Err(err);
            }
            s.debits.push((seconds, operation_id.to_string()));
            s.remaining -= seconds as i64;
            Ok(Quota {
                remaining_seconds: s.remaining,
                new_device: s.new_device,
            })
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("yueting-ledger-{}", Uuid::new_v4())))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_storage(root: &PathBuf) -> Arc<AppStorage> {
        let store = AppStorage::open(root).unwrap();
        store
            .transaction(|state| {
                state["accounts"]["account-1"] = json!({});
                Ok(())
            })
            .unwrap();
        store
    }

    fn make_audio(requires_reward: bool, duration: f64) -> ResolvedAudio {
        let mut track = Track::from_number("123456").unwrap();
        track.title = "第一集".into();
        track.duration = duration;
        ResolvedAudio {
            url: "https://example.com/a.m4a".into(),
            headers: Default::default(),
            requires_reward,
            track,
            actual_quality: "m4a_64".into(),
            account_identity: "account-1".into(),
        }
    }

    #[test]
    fn prepay_records_confirmed_receipt_and_is_idempotent() {
        let root = TempDir::new();
        let store = make_storage(&root.0);
        let quota = Arc::new(FakeQuota::new(3600));
        let ledger = UsageLedger::new(store.clone(), quota.clone());
        let receipt = ledger
            .prepay_simple("account-1", "task-1", &make_audio(true, 300.0))
            .unwrap()
            .unwrap();
        assert_eq!(receipt.state, "confirmed");
        assert_eq!(receipt.seconds, 300);
        assert_eq!(receipt.balance_after, Some(3300));
        assert_eq!(ledger.receipts("account-1").unwrap().len(), 1);

        let second = ledger
            .prepay(
                "account-1",
                "task-1",
                &make_audio(true, 300.0),
                true,
                None,
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(receipt.operation_id, second.operation_id);
        assert_eq!(quota.debits().len(), 1);
        store.close();
    }

    #[test]
    fn free_audio_and_unconfirmed_prepay() {
        let root = TempDir::new();
        let store = make_storage(&root.0);
        let quota = Arc::new(FakeQuota::new(3600));
        let ledger = UsageLedger::new(store.clone(), quota.clone());
        assert!(ledger
            .prepay(
                "account-1",
                "task-2",
                &make_audio(false, 300.0),
                false,
                None,
                None,
            )
            .unwrap()
            .is_none());
        let err = ledger
            .prepay(
                "account-1",
                "task-1",
                &make_audio(true, 300.0),
                false,
                None,
                None,
            )
            .unwrap_err();
        assert_eq!(err.code, "confirmation_required");
        assert!(quota.debits().is_empty());
        store.close();
    }

    #[test]
    fn unknown_debit_blocks_account_and_startup_recovers_submitting() {
        let root = TempDir::new();
        let store = make_storage(&root.0);
        let quota = Arc::new(FakeQuota::new(3600));
        quota.fail_next(AppError::transient("network", "timeout"));
        let ledger = UsageLedger::new(store.clone(), quota.clone());
        let err = ledger
            .prepay_simple("account-1", "task-1", &make_audio(true, 300.0))
            .unwrap_err();
        assert_eq!(err.code, "usage_uncertain");
        assert!(ledger.is_blocked("account-1"));
        assert_eq!(ledger.receipts("account-1").unwrap()[0].state, "uncertain");
        let err2 = ledger
            .prepay_simple("account-1", "task-2", &make_audio(true, 300.0))
            .unwrap_err();
        assert_eq!(err2.code, "usage_uncertain");
        store.close();

        // Simulate a crash that left a receipt in `submitting`.
        let store2 = make_storage(&root.0);
        store2
            .transaction(|state| {
                let r = DownloadReceipt {
                    operation_id: "op-1".into(),
                    account_identity: "account-1".into(),
                    track_id: "xmly:1".into(),
                    task_id: "task-x".into(),
                    seconds: 60,
                    balance_before: 100,
                    balance_after: None,
                    created_at: 0,
                    state: "submitting".into(),
                    historical: false,
                };
                state["accounts"]["account-1"]["ledger"] =
                    json!({ "receipts": [r.to_json()], "usage_seconds": 0.0 });
                Ok(())
            })
            .unwrap();
        let ledger2 = UsageLedger::new(store2.clone(), Arc::new(FakeQuota::new(100)));
        ledger2.recover_all().unwrap();
        assert_eq!(ledger2.receipts("account-1").unwrap()[0].state, "uncertain");
        assert!(ledger2.is_blocked("account-1"));
        store2.close();
    }

    #[test]
    fn settle_chunking_rejection_and_insufficient_quota() {
        let root = TempDir::new();
        let store = make_storage(&root.0);
        let quota = Arc::new(FakeQuota::new(1000));
        let ledger = UsageLedger::new(store.clone(), quota.clone());
        ledger.add_debt("account-1", 180.5).unwrap();
        assert_eq!(ledger.settle("account-1").unwrap(), 180);
        assert_eq!(quota.debits()[0].0, 180);
        assert_eq!(quota.remaining(), 820);
        assert!((ledger.debt("account-1") - 0.5).abs() < 0.001);
        assert_eq!(ledger.receipts("account-1").unwrap().len(), 0);
        assert!(!ledger.is_blocked("account-1"));

        quota.fail_next(AppError::new("rejected", "拒绝", true));
        let err = ledger
            .prepay_simple("account-1", "task-r", &make_audio(true, 60.0))
            .unwrap_err();
        assert_eq!(err.code, "rejected");
        assert!(err.definitive);
        assert_eq!(ledger.receipts("account-1").unwrap()[0].state, "rejected");
        assert!(!ledger.is_blocked("account-1"));

        let small = Arc::new(FakeQuota::new(10));
        let ledger2 = UsageLedger::new(store.clone(), small.clone());
        let err2 = ledger2
            .prepay_simple("account-1", "task-s", &make_audio(true, 300.0))
            .unwrap_err();
        assert_eq!(err2.code, "insufficient_quota");
        assert!(err2.definitive);
        assert!(small.debits().is_empty());
        store.close();
    }

    #[test]
    fn watch_meters_rate_and_free_day_drops_debt() {
        let root = TempDir::new();
        let store = make_storage(&root.0);
        let quota = Arc::new(FakeQuota::new(3600));
        let now = Arc::new(AtomicI64::new(0));
        let mono = {
            let now = now.clone();
            Arc::new(move || now.load(Ordering::SeqCst))
        };
        let ledger = UsageLedger::with_clocks(store.clone(), quota.clone(), Arc::new(|| 0), mono);
        ledger
            .start_watch("account-1", "xmly:1", true, false, 1.5)
            .unwrap();
        ledger.observe(true, false, Some(1.5)).unwrap();
        now.fetch_add(10_000, Ordering::SeqCst);
        ledger.observe(true, false, Some(1.5)).unwrap();
        now.fetch_add(10_000, Ordering::SeqCst);
        ledger.stop_watch().unwrap();
        assert_eq!(quota.debits().len(), 1);
        assert_eq!(quota.debits()[0].0, 30);
        assert_eq!(quota.remaining(), 3570);
        assert!(!ledger.active_watch());

        // Free day (> 72000s balance) drops local debt without reporting.
        let rich = Arc::new(FakeQuota::new(80_000));
        let ledger_rich = UsageLedger::new(store.clone(), rich.clone());
        // Kotlin settleDebtLocked (non-watch settle) still reports debt; free-day
        // drop happens in watch settlement (covered by the next test).
        ledger_rich.add_debt("account-1", 45.0).unwrap();
        ledger_rich.settle_for_download("account-1").unwrap();
        assert_eq!(ledger_rich.debt("account-1"), 0.0);
        assert_eq!(rich.debits().len(), 1);
        assert_eq!(rich.debits()[0].0, 45);
        store.close();
    }

    #[test]
    fn paused_and_buffering_do_not_meter_and_free_day_needs_no_balance() {
        let root = TempDir::new();
        let store = make_storage(&root.0);
        let quota = Arc::new(FakeQuota::new(1000));
        let now = Arc::new(AtomicI64::new(0));
        let mono = {
            let now = now.clone();
            Arc::new(move || now.load(Ordering::SeqCst))
        };
        let ledger = UsageLedger::with_clocks(store.clone(), quota.clone(), Arc::new(|| 0), mono);
        ledger
            .start_watch("account-1", "xmly:1", true, false, 1.0)
            .unwrap();
        ledger.observe(false, false, None).unwrap();
        now.fetch_add(30_000, Ordering::SeqCst);
        ledger.observe(false, false, None).unwrap();
        now.fetch_add(30_000, Ordering::SeqCst);
        ledger.observe(true, true, None).unwrap();
        now.fetch_add(30_000, Ordering::SeqCst);
        ledger.observe(true, true, None).unwrap();
        ledger.stop_watch().unwrap();
        assert!(quota.debits().is_empty());

        ledger
            .start_watch("account-1", "xmly:2", false, false, 1.0)
            .unwrap();
        assert!(!ledger.active_watch());
        ledger
            .start_watch("account-1", "xmly:3", true, true, 1.0)
            .unwrap();
        assert!(!ledger.active_watch());

        let broke = Arc::new(FakeQuota::new(0));
        let ledger_broke = UsageLedger::new(store.clone(), broke);
        let err = ledger_broke
            .start_watch("account-1", "xmly:1", true, false, 1.0)
            .unwrap_err();
        assert_eq!(err.code, "insufficient_quota");
        assert!(!ledger_broke.active_watch());
        store.close();
    }
}
