// What one run is, how a part is signed, the log, and the transfer itself. No Android classes.
package org.circlepost.experiment.lateupload

import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64
import java.util.Properties

private val random = SecureRandom()
private fun bytes(count: Int) = ByteArray(count).also(random::nextBytes)
private fun base64url(data: ByteArray) = Base64.getUrlEncoder().withoutPadding().encodeToString(data)
private fun base64(data: ByteArray) = Base64.getEncoder().encodeToString(data)

/** Text as a JSON string. The values here are names of devices and messages of errors. */
fun json(text: String) = buildString {
    append('"')
    for (c in text) when {
        c == '"' || c == '\\' -> append('\\').append(c)
        c < ' ' -> append("\\u%04x".format(c.code))
        else -> append(c)
    }
    append('"')
}

class Run(private val values: Properties) {
    constructor(origin: String, label: String, way: String, kbit: Int, breakPart: Int, unmetered: Boolean, parts: Int = 16, partBytes: Int = 4194304) :
        this(Properties().apply {
            for (name in listOf("run", "fileID", "memberID", "keyID")) setProperty(name, base64url(bytes(16)))
            // A throwaway key of this run. It protects nothing, so it lies in a file.
            setProperty("privateKey", base64(bytes(32)))
            setProperty("origin", origin)
            setProperty("label", label)
            setProperty("way", way)
            setProperty("kbit", "$kbit")
            setProperty("breakPart", "$breakPart")
            setProperty("unmetered", "$unmetered")
            setProperty("parts", "$parts")
            setProperty("partBytes", "$partBytes")
        })

    private fun text(name: String): String = values.getProperty(name)
    private val key get() = Ed25519PrivateKeyParameters(Base64.getDecoder().decode(text("privateKey")), 0)
    val id get() = text("run")
    val origin get() = text("origin")
    val way get() = text("way")
    val unmetered get() = text("unmetered").toBoolean()
    val parts get() = text("parts").toInt()
    val partBytes get() = text("partBytes").toInt()

    fun save(file: File) = file.outputStream().use { values.store(it, null) }

    fun registration(device: String, os: String, now: Double): String {
        val texts = listOf("run", "fileID", "memberID", "keyID", "origin", "label").associateWith(::text) +
            mapOf("publicKey" to base64url(key.generatePublicKey().encoded), "mode" to way, "device" to device, "os" to os)
        val numbers = listOf("parts", "partBytes", "kbit", "breakPart").associateWith(::text) + ("deviceTime" to "%.3f".format(java.util.Locale.ROOT, now))
        return (texts.map { "${json(it.key)}:${json(it.value)}" } + numbers.map { "${json(it.key)}:${it.value}" }).joinToString(",", "{", "}")
    }

    /** Signs as CP-AP-001 says, with a fresh nonce and today's 300 seconds. */
    fun put(part: Int, content: ByteArray, now: Long): HttpURLConnection {
        val url = "$origin/v1/circles/$id/files/${text("fileID")}/parts/$part"
        val digest = "sha-256=:${base64(MessageDigest.getInstance("SHA-256").digest(content))}:"
        val parameters = "(\"@method\" \"@target-uri\" \"circlepost-member-id\" \"content-digest\";sf \"content-type\")" +
            ";created=$now;expires=${now + 300};keyid=\"${text("keyID")}\";nonce=\"${base64url(bytes(16))}\";tag=\"circlepost-v1\""
        val base = listOf(
            "\"@method\": PUT",
            "\"@target-uri\": $url",
            "\"circlepost-member-id\": ${text("memberID")}",
            "\"content-digest\";sf: $digest",
            "\"content-type\": application/octet-stream",
            "\"@signature-params\": $parameters",
        ).joinToString("\n").toByteArray()
        val signature = Ed25519Signer().run {
            init(true, key)
            update(base, 0, base.size)
            generateSignature()
        }
        return open(url, "PUT", content.size).apply {
            setRequestProperty("Content-Type", "application/octet-stream")
            setRequestProperty("Content-Digest", digest)
            setRequestProperty("CirclePost-Member-ID", text("memberID"))
            setRequestProperty("Cache-Control", "no-store, no-cache")
            setRequestProperty("Signature-Input", "sig=$parameters")
            setRequestProperty("Signature", "sig=:${base64(signature)}:")
            setRequestProperty("X-Experiment-Signed", "start of the part")
        }
    }

    fun post(path: String, body: String) {
        val data = body.toByteArray()
        val connection = open(origin + path, "POST", data.size)
        try {
            connection.outputStream.use { it.write(data) }
            if (connection.responseCode != 200) throw IOException("The server answered ${connection.responseCode}")
        } finally {
            connection.disconnect()
        }
    }

    private fun open(url: String, method: String, length: Int) = (URI(url).toURL().openConnection() as HttpURLConnection).apply {
        requestMethod = method
        doOutput = true
        useCaches = false
        connectTimeout = 15000
        readTimeout = 60000
        // Sends directly instead of collecting the content, and never repeats a request by itself.
        setFixedLengthStreamingMode(length)
    }
}

/** The run, which parts are done, and the log. Everything survives the end of the process. */
class Folder(private val root: File) {
    init { root.mkdirs() }

    private val runFile = File(root, "run.properties")
    private val logFile = File(root, "events.jsonl")
    private fun done(part: Int) = File(root, "done-$part")

    val run get() = if (runFile.exists()) Run(Properties().apply { runFile.inputStream().use(::load) }) else null
    val missing get() = run?.let { run -> (0 until run.parts).filter { !done(it).exists() } } ?: emptyList()
    val events: List<String> @Synchronized get() = if (logFile.exists()) logFile.readLines().filter { it.endsWith("}") } else emptyList()

    fun begin(run: Run) {
        root.listFiles()?.forEach(File::delete)
        run.save(runFile)
    }

    @Synchronized fun log(name: String, detail: String = "") = logFile.appendText(
        "{\"at\":${System.currentTimeMillis() / 1000.0},\"name\":${json(name)},\"detail\":${json(detail)}}\n")

    fun sendEvents() = run?.let { it.post("/runs/${it.id}/events", events.joinToString(",", "[", "]")) }

    /** Sends every missing part once, each signed at its start. Returns whether all are done. */
    fun transfer(stopped: () -> Boolean, progress: (Int) -> Unit = {}): Boolean {
        val run = run ?: return true
        for (part in missing) {
            if (stopped()) return false
            // The digest covers these bytes, so a repetition may have others. The real client keeps them.
            val content = bytes(run.partBytes)
            var connection: HttpURLConnection? = null
            try {
                log("start", "part $part")
                connection = run.put(part, content, System.currentTimeMillis() / 1000)
                connection.outputStream.use { out ->
                    for (offset in content.indices step 65536) {
                        if (stopped()) throw IOException("stopped")
                        out.write(content, offset, minOf(65536, content.size - offset))
                    }
                }
                val status = connection.responseCode
                if (status != 200) throw IOException("The server answered $status")
                done(part).createNewFile()
                log("done", "part $part")
                progress(run.parts - missing.size)
            } catch (error: IOException) {
                log("failed", "part $part, $error")
            } finally {
                connection?.disconnect()
            }
        }
        return missing.isEmpty()
    }
}
