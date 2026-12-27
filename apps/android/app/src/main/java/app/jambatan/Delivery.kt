package app.jambatan

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.app.Notification
import android.os.SystemClock
import android.util.Log
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Keeps the app alive while jobs are on their way, and lets Android start it
 * again, also after a restart of the phone, if the computer was away.
 */
class Delivery : JobService() {
    private var work: kotlinx.coroutines.Job? = null

    override fun onStartJob(params: JobParameters): Boolean {
        work = Core.scope.launch {
            running = true
            val lock = multicastLock()
            try {
                lock.acquire()
                // Android allows ten minutes at a time.
                val finished = withTimeoutOrNull(9 * 60_000L) { follow() } ?: false
                jobFinished(params, !finished)
            } finally {
                lock.release()
                running = false
            }
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        work?.cancel()
        return true
    }

    /**
     * Whether every job is settled. A computer that is switched off is not
     * waited for: Android tries again later, each time after a longer pause.
     */
    private suspend fun follow(): Boolean {
        val told = getSharedPreferences("told", MODE_PRIVATE)
        var progress: Any? = null
        var since = SystemClock.elapsedRealtime()
        while (true) {
            try {
                val jobs = Core.jobs()
                val now = jobs.map { Triple(it.id, it.state, it.sent) }
                if (now != progress) {
                    progress = now
                    since = SystemClock.elapsedRealtime()
                }
                for (j in jobs.filter { it.over && told.getString(it.id, "") != it.state }) {
                    told.edit().putString(j.id, j.state).apply()
                    if (Core.visible.value == 0) tell(j)
                }
                val gone = told.all.keys - jobs.map { it.id }.toSet()
                if (gone.isNotEmpty()) told.edit().apply { gone.forEach(::remove) }.apply()
                if (jobs.all { it.over }) return true
            } catch (e: Core.Failure) {
                Log.w("jambatan", "delivery: ${e.message}")
            }
            if (SystemClock.elapsedRealtime() - since > 60_000) return false
            delay(1500)
        }
    }

    private fun tell(j: Job) {
        val m = getSystemService(NotificationManager::class.java)
        if (!m.areNotificationsEnabled()) return
        m.createNotificationChannel(NotificationChannel("jobs", getString(R.string.jobs), NotificationManager.IMPORTANCE_DEFAULT))
        val open = Intent(this, MainActivity::class.java).putExtra(MainActivity.PAGE, 1)
        val n = Notification.Builder(this, "jobs")
            .setSmallIcon(R.drawable.print)
            .setContentTitle(getString(stateText(j.state)))
            .setContentText(listOf(j.name, j.message).filter(String::isNotEmpty).joinToString(" – "))
            .setContentIntent(PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .setAutoCancel(true)
            .build()
        m.notify(j.id.hashCode(), n)
    }

    companion object {
        private var running = false

        /** Starts at once, also if an earlier try waits for its next turn. */
        fun schedule(context: Context) {
            if (running) return
            context.getSystemService(JobScheduler::class.java).schedule(
                JobInfo.Builder(1, ComponentName(context, Delivery::class.java))
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setBackoffCriteria(30_000, JobInfo.BACKOFF_POLICY_LINEAR)
                    .setPersisted(true)
                    .build(),
            )
        }
    }
}

fun stateText(state: String) = when (state) {
    "waiting" -> R.string.state_waiting
    "sending" -> R.string.state_sending
    "queued" -> R.string.state_queued
    "held" -> R.string.state_held
    "printing" -> R.string.state_printing
    "done" -> R.string.state_done
    "cancelled" -> R.string.state_cancelled
    "interrupted" -> R.string.state_interrupted
    else -> R.string.state_failed
}
