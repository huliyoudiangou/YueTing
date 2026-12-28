package com.makizhang.yueting

import android.app.Application
import com.makizhang.yueting.data.AppContainer
import com.makizhang.yueting.data.AppLog

/** Owns the single service graph for the process. */
class YueTingApp : Application() {
    lateinit var container: AppContainer
        private set

    override fun onCreate() {
        super.onCreate()
        AppLog.init(this)
        AppLog.i("app", "YueTing process started")
        installCrashLogger()
        container = AppContainer(this)
        // A crash during a debit leaves `submitting` receipts; reconcile them
        // locally before any playback or download can start.
        runCatching { container.ledger.recoverAll() }
    }

    /** Records an uncaught crash before handing it to the system handler. */
    private fun installCrashLogger() {
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            runCatching { AppLog.e("crash", "uncaught exception on ${thread.name}", error) }
            previous?.uncaughtException(thread, error)
        }
    }
}
