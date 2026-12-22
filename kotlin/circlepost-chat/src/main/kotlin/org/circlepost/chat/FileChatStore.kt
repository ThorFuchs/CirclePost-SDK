// The ChatStore in files: `circles` and one `<CircleID>.messages` per Circle,
// one JSON object per line, each file replaced atomically. Unreadable content
// is an error, never an empty list: the next write would erase the history.
// On Android pass a directory under `noBackupFilesDir`.
package org.circlepost.chat

import java.io.File
import java.io.FileOutputStream
import java.nio.channels.FileChannel
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import org.circlepost.Jcs
import org.circlepost.JsonValue
import org.circlepost.StrictJson

public class FileChatStore(private val directory: File) : ChatStore {
    private val lock = Any()

    init {
        Files.createDirectories(directory.toPath())
    }

    private val circlesFile get() = File(directory, "circles")

    private fun messagesFile(circleId: String) = File(directory, "$circleId.messages")

    override fun records(): List<CircleRecord> = synchronized(lock) { read(circlesFile, ::record) }

    override fun save(record: CircleRecord): Unit = synchronized(lock) {
        val all = records().toMutableList()
        val i = all.indexOfFirst { it.formationId == record.formationId }
        if (i >= 0) all[i] = record else all += record
        write(circlesFile, all.map(::json))
    }

    override fun remove(formationId: String): Unit = synchronized(lock) {
        write(circlesFile, records().filter { it.formationId != formationId }.map(::json))
    }

    override fun messages(circleId: String): List<ChatMessage> = synchronized(lock) { read(messagesFile(circleId), ::message) }

    override fun apply(changes: List<ChatStoreChange>, circleId: String): Unit = synchronized(lock) {
        write(messagesFile(circleId), ChatStoreChange.apply(changes, messages(circleId)).map(::json))
    }

    override fun eraseMessages(circleId: String): Unit = synchronized(lock) {
        Files.deleteIfExists(messagesFile(circleId).toPath())
        sync()
    }

    private fun <T> read(file: File, parse: (JsonValue) -> T): List<T> =
        if (file.exists()) file.readLines().map { parse(StrictJson.parse(it)) } else emptyList()

    /** Durable when it returns: the engine's events are acknowledged right after. */
    private fun write(file: File, lines: List<JsonValue>) {
        val temporary = File(directory, file.name + ".tmp")
        FileOutputStream(temporary).use { out ->
            val buffered = out.buffered()
            for (line in lines) {
                buffered.write(Jcs.canonicalize(line))
                buffered.write('\n'.code)
            }
            buffered.flush()
            out.fd.sync()
        }
        Files.move(temporary.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
        sync()
    }

    private fun sync() {
        FileChannel.open(directory.toPath(), StandardOpenOption.READ).use { it.force(true) }
    }

    private fun obj(vararg members: Pair<String, Any?>): JsonValue = JsonValue.Obj(
        members.filter { it.second != null }.associate { (name, value) ->
            name to when (value) {
                is Boolean -> JsonValue.Bool(value)
                is JsonValue -> value
                else -> JsonValue.Str(value.toString())
            }
        },
    )

    private fun JsonValue.text(name: String): String? = (this[name] as? JsonValue.Str)?.value

    private fun JsonValue.required(name: String): String = text(name) ?: throw IllegalStateException("chat store: no $name")

    private fun JsonValue.flag(name: String): Boolean =
        (this[name] as? JsonValue.Bool)?.value ?: throw IllegalStateException("chat store: no $name")

    private fun json(r: CircleRecord) = obj(
        "formationID" to r.formationId, "circleID" to r.circleId, "memberID" to r.memberId, "creator" to r.creator,
        "deliveryOrigin" to r.deliveryOrigin, "labels" to JsonValue.Obj(r.labels.mapValues { JsonValue.Str(it.value) }),
        "createdAt" to r.createdAt, "activated" to r.activated, "stopped" to r.stopped, "closed" to r.closed,
    )

    private fun record(v: JsonValue) = CircleRecord(
        formationId = v.required("formationID"), circleId = v.text("circleID"), memberId = v.required("memberID"),
        creator = v.flag("creator"), deliveryOrigin = v.required("deliveryOrigin"),
        labels = (v["labels"] as JsonValue.Obj).members.mapValues { (it.value as JsonValue.Str).value },
        createdAt = v.required("createdAt").toULong(), activated = v.flag("activated"), stopped = v.text("stopped"),
        closed = v.flag("closed"),
    )

    private fun json(m: ChatMessage) = obj(
        "id" to m.id, "sequence" to m.sequence, "sender" to m.sender, "own" to m.own, "text" to m.text,
        "delivery" to m.delivery.name, "epoch" to m.epoch,
    )

    private fun message(v: JsonValue) = ChatMessage(
        id = v.required("id"), sequence = v.text("sequence")?.toULong(), sender = v.text("sender"), own = v.flag("own"),
        text = v.text("text"), delivery = ChatMessage.Delivery.valueOf(v.required("delivery")), epoch = v.text("epoch")?.toULong(),
    )
}
