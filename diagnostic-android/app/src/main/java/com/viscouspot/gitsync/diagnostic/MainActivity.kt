package com.viscouspot.gitsync.diagnostic

import android.app.Activity
import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Environment
import android.provider.MediaStore
import android.util.Log
import android.view.ViewGroup
import android.widget.Button
import android.text.Editable
import android.text.TextWatcher
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.Executors

class MainActivity : Activity() {
    companion object {
        private const val REQUEST_ALL_FILES = 4102
        init {
            System.loadLibrary("gitsync_diagnostic")
        }
    }

    private external fun nativeClone(url: String, destination: String): String

    private val worker = Executors.newSingleThreadExecutor()
    private val preferences by lazy { getSharedPreferences("diagnostic_settings", MODE_PRIVATE) }
    private lateinit var urlField: EditText
    private lateinit var pathField: EditText
    private lateinit var status: TextView
    private lateinit var runButton: Button

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        buildUi()
        if (!Environment.isExternalStorageManager()) {
            status.text = "Grant all-files access to test /storage/emulated/0 paths."
        }
    }

    private fun buildUi() {
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(32, 32, 32, 32)
        }
        val scroll = ScrollView(this).apply { addView(content) }

        content.addView(TextView(this).apply {
            text = "GitSync native diagnostics"
            textSize = 22f
        })
        content.addView(TextView(this).apply {
            text = "Uses the same git2/libgit2 version as GitSync, without Flutter."
            textSize = 14f
        })

        urlField = EditText(this).apply {
            hint = "HTTP or HTTPS repository URL"
            setSingleLine(true)
            setText(preferences.getString("repository_url", "http://"))
        }
        urlField.addTextChangedListener(persistText("repository_url"))
        content.addView(urlField, matchWidth())
        pathField = EditText(this).apply {
            hint = "Clone destination"
            setSingleLine(true)
            setText(preferences.getString("destination_path", "/storage/emulated/0/Download/GitSyncDiagnosticClone"))
        }
        pathField.addTextChangedListener(persistText("destination_path"))
        content.addView(pathField, matchWidth())

        content.addView(Button(this).apply {
            text = "Grant shared-storage access"
            setOnClickListener { requestAllFilesAccess() }
        }, matchWidth())

        runButton = Button(this).apply {
            text = "Clone and save diagnostics"
            setOnClickListener { runClone() }
        }
        content.addView(runButton, matchWidth())

        status = TextView(this).apply {
            text = "Ready"
            textSize = 14f
            setTextIsSelectable(true)
        }
        content.addView(status, matchWidth())
        setContentView(scroll)
    }

    private fun persistText(key: String): TextWatcher = object : TextWatcher {
        override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
        override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
            preferences.edit().putString(key, s?.toString().orEmpty()).apply()
        }
        override fun afterTextChanged(s: Editable?) = Unit
    }

    private fun matchWidth(): LinearLayout.LayoutParams =
        LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)

    private fun requestAllFilesAccess() {
        if (Environment.isExternalStorageManager()) {
            status.text = "Shared-storage access is already granted."
            return
        }
        val intent = Intent(
            android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
            Uri.parse("package:$packageName")
        )
        startActivityForResult(intent, REQUEST_ALL_FILES)
    }

    @Deprecated("Deprecated by Android; retained for compatibility with the min SDK")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQUEST_ALL_FILES) {
            status.text = if (Environment.isExternalStorageManager()) {
                "Shared-storage access granted."
            } else {
                "Shared-storage access was not granted."
            }
        }
    }

    private fun runClone() {
        val url = urlField.text.toString().trim()
        val destination = pathField.text.toString().trim()
        val parsedUrl = runCatching { Uri.parse(url) }.getOrNull()
        val hasSupportedUrl = parsedUrl != null &&
            (parsedUrl.scheme == "http" || parsedUrl.scheme == "https") &&
            !parsedUrl.host.isNullOrBlank()
        if (!hasSupportedUrl || destination.isBlank()) {
            status.text = "Enter a valid HTTP(S) repository URL and destination path."
            return
        }
        if (!Environment.isExternalStorageManager()) {
            requestAllFilesAccess()
            return
        }

        runButton.isEnabled = false
        status.text = "Cloning…"
        worker.execute {
            val runId = System.currentTimeMillis().toString()
            val started = System.currentTimeMillis()
            runCatching {
                ProcessBuilder("logcat", "-c").start().waitFor()
            }
            Log.i("GitSyncDiag", "clone_start run_id=$runId url=$url destination=$destination")
            val destinationDir = File(destination)
            val result = try {
                destinationDir.parentFile?.mkdirs()
                nativeClone(url, destinationDir.absolutePath)
            } catch (error: Throwable) {
                "ERROR: ${error.message}"
            }
            Log.i("GitSyncDiag", "clone_end run_id=$runId result=$result elapsed_ms=${System.currentTimeMillis() - started}")

            val nativeLog = runCatching {
                ProcessBuilder(
                    "logcat", "-d", "-v", "threadtime",
                    "-s", "GitSyncLibgit2:E", "GitSyncDiag:I"
                ).redirectErrorStream(true).start().inputStream.bufferedReader().use { it.readText() }
            }.getOrElse { "logcat_capture_error=$it" }

            val report = buildString {
                appendLine("GitSync native diagnostic run")
                appendLine("run_id=$runId")
                appendLine("started_epoch_ms=$started")
                appendLine("repository=$url")
                appendLine("destination=$destination")
                appendLine("result=$result")
                appendLine("--- logcat ---")
                append(nativeLog)
            }
            val saved = saveReport(report)
            runOnUiThread {
                status.text = "$result\nLog: $saved"
                runButton.isEnabled = true
            }
        }
    }

    private fun saveReport(report: String): String {
        val timestamp = SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date())
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, "gitsync-diagnostic-$timestamp.log")
            put(MediaStore.MediaColumns.MIME_TYPE, "text/plain")
            put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/GitSyncDiagnostics")
        }
        val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: return "ERROR: could not create report in Downloads"
        contentResolver.openOutputStream(uri)?.bufferedWriter()?.use { it.write(report) }
            ?: return "ERROR: could not write report $uri"
        return "Downloads/GitSyncDiagnostics/${uri.lastPathSegment}"
    }
}
