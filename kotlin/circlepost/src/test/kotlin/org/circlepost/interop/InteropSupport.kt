// Shared support for the Kotlin interop tests against a local CirclePost provider
// (scripts/circle-s04-interop.sh with CIRCLE_INTEROP_CLIENT=kotlin): harness
// endpoints from the environment, a clock that follows the harness's test
// clock offset, and an n-member offline formation. Port of the Swift
// InteropSupport.swift.
package org.circlepost.interop

import java.nio.file.Path
import java.util.concurrent.atomic.AtomicLong
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.circlepost.AdmissionWallet
import org.circlepost.AuthorizationKey
import org.circlepost.CircleId
import org.circlepost.CirclePostClient
import org.circlepost.CircleSession
import org.circlepost.DeliveryOrigin
import org.circlepost.FormationDeliveryDriver
import org.circlepost.FormationDeliveryRun
import org.circlepost.JsonValue
import org.circlepost.Member
import org.circlepost.Octets
import org.circlepost.OkHttpTransport
import org.circlepost.StrictJson
import org.circlepost.formOffline
import org.circlepost.mls.FormationStage
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Assumptions.assumeTrue

/** Wall clock plus the offset the harness clock was advanced by. */
class HarnessClock {
    private val offset = AtomicLong(0)
    val now: ULong get() = (System.currentTimeMillis() / 1000 + offset.get()).toULong()

    fun set(offset: Long) = this.offset.set(offset)
}

/** The local provider started by scripts/circle-s04-interop.sh. */
class Harness private constructor(val origin: String, val transport: OkHttpTransport, private val control: String?) {
    val clock = HarnessClock()

    val client: CirclePostClient get() = CirclePostClient(DeliveryOrigin(origin), transport, clock = { clock.now.toLong() })

    fun session(m: Member, circle: CircleId) = CircleSession(m.engine, client, m.credential, circle) { clock.now }

    /** The session addressed by the CircleID [m]'s core pinned from the provider (E04). */
    fun session(m: Member) = CircleSession.forFormation(m.engine, client, m.credential, m.formationId) { clock.now }

    fun driver(m: Member, maxWait: ULong, admission: AdmissionWallet? = null) =
        FormationDeliveryDriver(m.engine, client, m.credential, maxWait, admission, clock = { clock.now })

    /** A driver whose waits advance the harness test clock instead of sleeping. */
    fun fastDriver(m: Member, maxWait: ULong) =
        FormationDeliveryDriver(m.engine, client, m.credential, maxWait, clock = { clock.now }, sleep = { advanceClock(it) })

    // Test control (loopback only, never part of the CirclePost surface)

    private fun post(path: String, body: String? = null): JsonValue {
        assumeTrue(control != null, "provider started without --control-port")
        val request = Request.Builder().url("$control/$path")
            .post((body ?: "").toByteArray().toRequestBody("application/json".toMediaType()))
            .build()
        controlClient.newCall(request).execute().use { response ->
            assertEquals(200, response.code)
            return StrictJson.parse(response.body.bytes())
        }
    }

    /** Moves the harness clock and this process's clients forward. */
    fun advanceClock(seconds: ULong) {
        val answer = post("clock", """{"advanceSeconds":$seconds}""")
        clock.set((answer["offset"] as JsonValue.Integer).value)
    }

    /** Drops every provider execution and reopens storage from disk. */
    fun restartProvider() {
        assertEquals(JsonValue.Bool(true), post("restart")["restarted"])
    }

    fun formed(labels: List<String>, dir: Path): List<Member> = formOffline(origin, labels, dir)

    /**
     * The Provider-assigned CircleID, pinned identically by every member's core
     * from its own provider answers; distinct from the FormationID.
     */
    fun pinnedCircle(members: List<Member>): CircleId {
        val ids = members.map { m -> m.engine.formationStatus(m.formationId).circleId }
        val circle = requireNotNull(ids.first()) { "creator has no pinned CircleID" }
        assertEquals(List(members.size) { circle }, ids)
        assertNotEquals(members[0].formationId, circle)
        return CircleId.parse(circle)
    }

    /**
     * CP-FP-001 §6 activation over HTTP: the creator provisions and
     * confirms, every invitee confirms, then everyone observes `active`.
     * Returns the Provider-assigned CircleID every member pinned. [admission]
     * holds one CP-CA-001 wallet per member (own profile).
     */
    suspend fun activate(members: List<Member>, admission: List<AdmissionWallet>? = null): CircleId {
        driver(members[0], 0uL, admission?.get(0)).run(members[0].formationId)
        for ((i, m) in members.withIndex().drop(1)) driver(m, 0uL, admission?.get(i)).run(m.formationId)
        for ((i, m) in members.withIndex()) {
            val run = driver(m, 5uL, admission?.get(i)).run(m.formationId)
            assertTrue(run is FormationDeliveryRun.Idle, run.toString())
            val status = (run as FormationDeliveryRun.Idle).status
            assertEquals(FormationStage.ACTIVATED, status.stage)
            assertTrue(status.keysErased)
        }
        return pinnedCircle(members)
    }

    companion object {
        private val controlClient = OkHttpClient.Builder().retryOnConnectionFailure(false).build()

        /** The harness from the environment, or the test is skipped. */
        fun fromEnvironment(): Harness {
            val port = System.getenv("CIRCLEPOST_S04_PORT")?.toIntOrNull()
            val origin = System.getenv("CIRCLEPOST_S04_ORIGIN")
            assumeTrue(port != null && origin != null, "no local provider (run scripts/circle-s04-interop.sh)")
            return Harness(origin!!, OkHttpTransport.loopback(port!!)!!, System.getenv("CIRCLEPOST_S04_CONTROL")?.trimEnd('/'))
        }
    }
}

/** The Phase 1 body of a rotation to [key] (CP-KL-001). */
fun rotationBody(key: AuthorizationKey): Octets =
    Octets.utf8("""{"algorithm":"ed25519","publicKey":"${key.publicKeyBase64Url}"}""")
