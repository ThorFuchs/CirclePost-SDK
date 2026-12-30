package org.circlepost.experiment.lateupload

import android.Manifest
import android.app.Activity
import android.os.Build
import android.os.Bundle
import android.text.InputType
import android.view.View
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import kotlin.concurrent.thread

class MainActivity : Activity() {
    private lateinit var log: TextView
    private lateinit var message: TextView

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        if (Build.VERSION.SDK_INT >= 33) requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
        val settings = getPreferences(MODE_PRIVATE)
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            val space = (16 * resources.displayMetrics.density).toInt()
            setPadding(space, space, space, space)
        }
        fun <T : View> T.add() = also(column::addView)
        fun field(title: String, name: String, start: String, type: Int = InputType.TYPE_CLASS_TEXT): EditText {
            TextView(this).apply { text = title }.add()
            return EditText(this).apply {
                setText(settings.getString(name, start))
                inputType = type
                contentDescription = title
            }.add()
        }
        val number = InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_SIGNED
        val origin = field("Server", "origin", "http://192.168.0.2:8790", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI)
        val label = field("Name", "label", "Run 6")
        val kbit = field("kbit/s for each part, 0 is free", "kbit", "0", number)
        val broken = field("Break in part, -1 is none", "breakPart", "-1", number)
        val service = CheckBox(this).apply {
            text = "Foreground service, the way before Android 14"
            isChecked = Build.VERSION.SDK_INT < 34
            isEnabled = Build.VERSION.SDK_INT >= 34
        }.add()
        val unmetered = CheckBox(this).apply { text = "Job only on Wi-Fi without a limit" }.add()
        fun button(title: String, done: String, work: () -> Unit) = Button(this).apply {
            text = title
            setOnClickListener {
                message.text = "Please wait."
                thread {
                    val result = try {
                        work()
                        done
                    } catch (error: Exception) {
                        "Failed: ${error.message ?: error}"
                    }
                    runOnUiThread {
                        message.text = result
                        show()
                    }
                }
            }
        }.add()
        button("Send 16 parts of 4 MiB", "Started. Lock the device now.") {
            val run = Run(
                origin.text.toString().trim().trimEnd('/'), label.text.toString(), if (service.isChecked) SERVICE else JOB,
                kbit.text.toString().toInt(), broken.text.toString().toInt(), unmetered.isChecked)
            settings.edit().putString("origin", run.origin).putString("label", label.text.toString())
                .putString("kbit", kbit.text.toString()).putString("breakPart", broken.text.toString()).apply()
            cancelTransfer(this)
            run.post("/runs", run.registration("${Build.MANUFACTURER} ${Build.MODEL}", "Android ${Build.VERSION.RELEASE}", System.currentTimeMillis() / 1000.0))
            folder(this).begin(run)
            folder(this).log("handover", run.way)
            startTransfer(this, run)
        }
        button("Send the missing parts again", "Started.") { folder(this).run?.let { startTransfer(this, it) } }
        button("Send the log to the server", "Sent.") { folder(this).sendEvents() }
        button("Cancel the transfer", "Cancelled.") { cancelTransfer(this) }
        message = TextView(this).add()
        log = TextView(this).apply { setTextIsSelectable(true) }.add()
        setContentView(ScrollView(this).apply {
            fitsSystemWindows = true
            addView(column)
        })
    }

    override fun onResume() {
        super.onResume()
        show()
    }

    private fun show() {
        log.text = folder(this).events.asReversed().joinToString("\n")
    }
}
