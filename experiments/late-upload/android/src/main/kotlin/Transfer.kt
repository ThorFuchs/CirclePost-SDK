// The two ways to keep a transfer alive: a user-initiated job from Android 14, a foreground service before.
package org.circlepost.experiment.lateupload

import android.annotation.TargetApi
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.IBinder
import java.io.File
import kotlin.concurrent.thread

const val JOB = "user-initiated job"
const val SERVICE = "foreground service"
private const val CHANNEL = "transfer"
private const val NOTIFICATION = 1

fun folder(context: Context) = Folder(File(context.filesDir, "run"))

private fun notification(context: Context, done: Int): Notification {
    context.getSystemService(NotificationManager::class.java)
        .createNotificationChannel(NotificationChannel(CHANNEL, "Transfers", NotificationManager.IMPORTANCE_LOW))
    return Notification.Builder(context, CHANNEL)
        .setSmallIcon(android.R.drawable.stat_sys_upload)
        .setContentTitle("Late Upload")
        .setContentText("$done parts sent")
        .setOngoing(true)
        .build()
}

fun startTransfer(context: Context, run: Run) {
    if (run.way == SERVICE) {
        context.startForegroundService(Intent(context, TransferService::class.java))
    } else if (Build.VERSION.SDK_INT >= 34) {
        val network = NetworkRequest.Builder().apply {
            // The test server is in the local network, so do not ask for the internet.
            removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            if (run.unmetered) addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        }.build()
        val size = run.partBytes.toLong() * run.parts
        val result = context.getSystemService(JobScheduler::class.java).schedule(
            JobInfo.Builder(1, ComponentName(context, TransferJob::class.java))
                .setUserInitiated(true)
                .setRequiredNetwork(network)
                .setEstimatedNetworkBytes(0, size)
                .setBackoffCriteria(10000, JobInfo.BACKOFF_POLICY_EXPONENTIAL)
                .build())
        check(result == JobScheduler.RESULT_SUCCESS) { "The system refused the job" }
    } else {
        error("User-initiated jobs need Android 14")
    }
}

fun cancelTransfer(context: Context) {
    context.getSystemService(JobScheduler::class.java).cancelAll()
    context.stopService(Intent(context, TransferService::class.java))
}

@TargetApi(34)
class TransferJob : JobService() {
    @Volatile private var stopped = false

    override fun onStartJob(params: JobParameters): Boolean {
        stopped = false
        val folder = folder(this)
        folder.log("job starts")
        setNotification(params, NOTIFICATION, notification(this, 0), JOB_END_NOTIFICATION_POLICY_REMOVE)
        thread {
            val done = folder.transfer({ stopped }) {
                if (!stopped) setNotification(params, NOTIFICATION, notification(this, it), JOB_END_NOTIFICATION_POLICY_REMOVE)
            }
            folder.log("job ends", if (done) "all parts sent" else "parts are missing")
            // After onStopJob the system has already taken the job back.
            if (!stopped) jobFinished(params, !done)
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        stopped = true
        folder(this).log("job stopped by the system", "reason ${params.stopReason}")
        return true
    }
}

class TransferService : Service() {
    @Volatile private var stopped = false
    private var worker: Thread? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        startForeground(NOTIFICATION, notification(this, 0), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        if (worker != null) return START_STICKY
        val folder = folder(this)
        folder.log("service starts", if (intent == null) "again, by the system" else "")
        worker = thread {
            var wait = 10000L
            while (!stopped && !folder.transfer({ stopped }) {
                    getSystemService(NotificationManager::class.java).notify(NOTIFICATION, notification(this, it))
                }) {
                try {
                    Thread.sleep(wait)
                } catch (_: InterruptedException) {
                    break
                }
                wait = minOf(wait * 2, 600000)
            }
            folder.log("service ends", if (folder.missing.isEmpty()) "all parts sent" else "parts are missing")
            stopSelf()
        }
        return START_STICKY
    }

    /** Android 15 ends this kind of service after six hours. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        folder(this).log("service timed out")
        stopSelf()
    }

    override fun onDestroy() {
        stopped = true
        worker?.interrupt()
        super.onDestroy()
    }
}
