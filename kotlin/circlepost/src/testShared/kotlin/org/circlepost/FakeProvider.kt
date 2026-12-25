// One CirclePost provider in memory, answering on the wire: formation
// (CP-FP-001 §6), a minimal Core log (head, conditional Append with exact
// replay, Fetch in pages of two), Leave with receipt replay, a retention floor
// and key rotation without expiry. Port of the Swift FakeProvider; no
// conformance run against a real provider.
package org.circlepost

import java.nio.file.Path
import kotlinx.coroutines.runBlocking
import org.circlepost.mls.EventKind
import org.circlepost.mls.FormationStage
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue

const val FAKE_ORIGIN = "https://delivery.example"

class FakeProvider : CirclePostTransport {
    private class Entry(val id: String, val sender: String, val atHead: ULong, val payload: Octets)

    private class Rotation(val member: String, val old: String, var confirmed: Boolean = false)

    private class Circle(val formationId: String, val commitment: String, val expiresAt: Long, val roster: List<String>) {
        val confirmed = mutableSetOf<String>()
        val log = mutableListOf<Entry>()
        var closedAt: Long? = null
        val receipts = mutableMapOf<String, String>()
        var floor = 1uL
        val rotations = mutableMapOf<String, Rotation>()
        val activeKeys = mutableMapOf<String, String>()
        val closure get() = closedAt?.let { arrayOf<Pair<String, Any?>>("closedAt" to it) } ?: emptyArray()
        val state get() = if (closedAt == null) "active" else "closed"
    }

    data class Seen(val method: String, val path: String, val member: String, val body: Octets)

    private val circles = mutableMapOf<String, Circle>()
    private val formations = mutableMapOf<String, String>()

    /** Responses returned before any normal handling, in order. */
    val script = ArrayDeque<HttpResponse>()
    val seen = mutableListOf<Seen>()

    /** Number of fresh Appends answered with 503 before they are stored. */
    var holdAppends = 0

    /** Retention: every record before [floor] has expired. */
    fun expire(circleId: CircleId, floor: ULong) {
        circles.getValue(circleId.text).floor = floor
    }

    /** Rotations seen for a Circle, by new keyID. */
    fun rotations(circleId: CircleId): Map<String, Boolean> = circles.getValue(circleId.text).rotations.mapValues { it.value.confirmed }

    /** One request at a time: two devices in a test ask from threads of their own. */
    override suspend fun send(request: SignedRequest, responseLimit: Int): HttpResponse = synchronized(this) { answer(request) }

    private fun answer(request: SignedRequest): HttpResponse {
        val target = request.targetUri.removePrefix(FAKE_ORIGIN)
        val member = request.header("CirclePost-Member-ID") ?: ""
        val body = request.body ?: Octets.EMPTY
        seen += Seen(request.method, target, member, body)
        script.removeFirstOrNull()?.let { return it }
        val parts = target.substringBefore('?').removePrefix("/v1/").split('/')
        val route = "${request.method} ${parts.drop(2).joinToString("/")}"
        if (parts[0] == "formations") return formation(route, parts[1], member, body)
        val circle = circles[parts[1]]?.takeIf { member in it.roster } ?: return problem(401, "circlepost.authentication_failed", CHALLENGE)
        val keyId = request.header("Signature-Input")!!.substringAfter("keyid=\"").substringBefore('"')
        if (parts.getOrNull(2) == "members") return rotation(circle, member, parts[5], parts.size == 7, keyId)
        if (circle.activeKeys[member]?.let { it != keyId } == true) return problem(403, "circlepost.authorization_key_inactive")
        circle.receipts[member]?.let {
            return if (route == "POST leave") json(200, it) else problem(404, "circlepost.resource_not_found")
        }
        val head = circle.log.size.toULong()
        val cursor = target.substringAfter('=', "").takeWhile(Char::isDigit).toULongOrNull() ?: 0uL
        return when (route) {
            "GET messages" -> fetch(circle, cursor, head)
            "POST messages" -> append(circle, member, cursor, head, request.header("CirclePost-Message-ID")!!, body)
            "POST leave" -> {
                val now = System.currentTimeMillis() / 1000
                val closedAt = circle.closedAt ?: now.also { circle.closedAt = it }
                val receipt = jsonOf(
                    "circleID" to parts[1], "memberID" to member, "state" to "closed", "closedAt" to closedAt,
                    "finalHead" to "$head", "departedAt" to now, "receiptExpiresAt" to now + 86_400,
                )
                circle.receipts[member] = receipt
                json(200, receipt)
            }
            else -> problem(404, "circlepost.resource_not_found")
        }
    }

    private fun fetch(circle: Circle, after: ULong, head: ULong): HttpResponse {
        if (after + 1uL < circle.floor) {
            return problem(
                410, "circlepost.cursor_expired",
                fields = ""","requestedCursor":"$after","retentionFloor":"${circle.floor}","head":"$head"""",
            )
        }
        val rows = circle.log.withIndex().drop(after.toInt()).take(2)
        val next = rows.lastOrNull()?.let { it.index.toULong() + 1uL } ?: after
        return json(
            200,
            jsonOf(
                "messages" to rows.map { (i, m) ->
                    mapOf(
                        "messageID" to m.id, "senderMemberID" to m.sender, "sequence" to "${i + 1}",
                        "storedAt" to STORED_AT, "payload" to Base64Url.encode(m.payload),
                    )
                },
                "nextCursor" to "$next", "headAtRead" to "$head", "retentionFloorAtRead" to "${circle.floor}",
                "hasMore" to (next < head), "stateAtRead" to circle.state, *circle.closure,
            ),
        )
    }

    private fun append(circle: Circle, member: String, atHead: ULong, head: ULong, id: String, body: Octets): HttpResponse {
        val known = circle.log.indexOfFirst { it.id == id }
        if (known >= 0) {
            val m = circle.log[known]
            if (m.payload != body || m.atHead != atHead || m.sender != member) return problem(409, "circlepost.message_id_conflict")
            return receipt(200, id, known + 1, body)
        }
        if (circle.closedAt != null) return problem(410, "circlepost.circle_closed")
        if (holdAppends > 0) {
            holdAppends--
            return problem(503, "circlepost.delivery_service_unavailable")
        }
        if (atHead != head) return problem(409, "circlepost.head_changed")
        circle.log += Entry(id, member, atHead, body)
        return receipt(201, id, circle.log.size, body)
    }

    private fun receipt(status: Int, id: String, sequence: Int, body: Octets) = json(
        status,
        jsonOf(
            "messageID" to id, "sequence" to "$sequence", "storedAt" to STORED_AT,
            "payloadDigest" to mapOf("algorithm" to "sha-256", "value" to Base64Url.encode(body.sha256())),
        ),
    )

    private fun formation(route: String, formationId: String, member: String, body: Octets): HttpResponse {
        fun status(http: Int, id: String): HttpResponse {
            val c = circles.getValue(id)
            val active = c.confirmed.size == c.roster.size
            return json(
                http,
                jsonOf(
                    "circleID" to id, "state" to if (active) "active" else "pending", "rosterCommitment" to c.commitment,
                    "rosterSize" to c.roster.size, "confirmationsReceived" to c.confirmed.size, "formationID" to formationId,
                    "expiresAt" to c.expiresAt, "formationOutcome" to if (active) "activated" else "pending",
                ),
            )
        }
        val id = formations[formationId]
        if (route == "PUT ") {
            if (id != null) return status(200, id)
            val d = StrictJson.parse(body)
            assertNull(d["circleID"], "a client never proposes a CircleID")
            assertEquals(JsonValue.Str(member), d["creatorMemberID"], "only the creator provisions")
            val roster = (d["roster"] as JsonValue.Arr).items.map { (it["memberID"] as JsonValue.Str).value }
            val assigned = Identifier16.random().text
            circles[assigned] = Circle(
                formationId, (d["rosterCommitment"] as JsonValue.Str).value, (d["expiresAt"] as JsonValue.Integer).value, roster,
            )
            formations[formationId] = assigned
            return status(201, assigned)
        }
        if (id == null || route != "POST activation") return problem(401, "circlepost.authentication_failed", CHALLENGE)
        val circle = circles.getValue(id)
        circle.confirmed += member
        return status(if (circle.confirmed.size == circle.roster.size) 200 else 202, id)
    }

    /** CP-KL-001: the active key registers, the new key confirms and retires the old one. */
    private fun rotation(circle: Circle, member: String, newKey: String, confirm: Boolean, signingKey: String): HttpResponse {
        val known = circle.rotations[newKey]
        val r = if (!confirm) {
            if (circle.activeKeys[member]?.let { it != signingKey } == true) return problem(403, "circlepost.authorization_key_inactive")
            if (known != null) return problem(409, "circlepost.authorization_key_rotation_conflict")
            Rotation(member, signingKey).also { circle.rotations[newKey] = it }
        } else {
            if (known == null || known.member != member || signingKey != newKey) return problem(404, "circlepost.resource_not_found")
            known.also { it.confirmed = true; circle.activeKeys[member] = newKey }
        }
        val confirmed = if (r.confirmed) arrayOf<Pair<String, Any?>>("confirmedAt" to "2026-12-10T10:00:01Z") else emptyArray()
        return json(
            if (confirm) 200 else 201,
            jsonOf(
                "memberID" to member, "oldKeyID" to r.old, "newKeyID" to newKey, "state" to if (r.confirmed) "confirmed" else "pending",
                "createdAt" to STORED_AT, "expiresAt" to "2026-12-10T11:00:00Z", *confirmed,
            ),
        )
    }

    private companion object {
        const val STORED_AT = "2026-12-10T10:00:00Z"
        val CHALLENGE = mapOf("WWW-Authenticate" to "CirclePost-Signature realm=\"circlepost-v1\"")
    }
}

/** Two members of one activated Circle on a [FakeProvider]. */
class ActivatedPair(dir: Path) {
    val provider = FakeProvider()
    val client = CirclePostClient(DeliveryOrigin(FAKE_ORIGIN), provider)
    val members = formOffline(FAKE_ORIGIN, listOf("Anna", "Eva"), dir)
    val sessions: List<CircleSession>

    init {
        // Every look at the clock is ten seconds later, so the core's waits are over at once.
        var now = (System.currentTimeMillis() / 1000).toULong()
        val clock = { now += 10uL; now }
        runBlocking {
            // The creator provisions and confirms, the invitee confirms, the creator observes `active`.
            for (m in listOf(members[0], members[1], members[0])) {
                FormationDeliveryDriver(m.engine, client, m.credential, maxWait = 0uL, clock = clock).run(m.formationId)
            }
        }
        for (m in members) assertEquals(FormationStage.ACTIVATED, m.engine.formationStatus(m.formationId).stage)
        sessions = members.map { CircleSession.forFormation(it.engine, client, it.credential, it.formationId) }
        assertEquals(sessions[0].circleId, sessions[1].circleId)
    }
}

fun texts(s: CircleSession): List<String> =
    s.events().filter { it.kind == EventKind.APPLICATION }.mapNotNull { it.plaintext?.decodeToString() }

fun assertAccepted(sequence: ULong, outcome: SendOutcome?) {
    assertTrue(outcome is SendOutcome.Accepted, "$outcome")
    assertEquals(sequence, (outcome as SendOutcome.Accepted).sequence)
}
