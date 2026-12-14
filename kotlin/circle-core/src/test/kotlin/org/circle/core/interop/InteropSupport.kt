// Shared support for the Kotlin interop tests against a local CirclePost provider
// (scripts/circle-s04-interop.sh with CIRCLE_INTEROP_CLIENT=kotlin): harness
// endpoints from the environment, a clock that follows the harness's test
// clock offset, and an n-member offline formation. Port of the Swift
// swift-smoke/Tests/CircleInteropTests/InteropSupport.swift.
package org.circle.core.interop

import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.circle.core.CircleSession
import org.circle.core.AdmissionWallet
import org.circle.core.FormationProviderDriver
import org.circle.core.FormationProviderRun
import org.circle.mls.CircleMls
import org.circle.mls.CircleMlsException
import org.circle.mls.EventKind
import org.circle.mls.FormationStage
import org.circle.mls.TransferDisposition
import org.circle.sdk.AuthorizationKey
import org.circle.sdk.CirclePostClient
import org.circle.sdk.CircleId
import org.circle.sdk.JsonValue
import org.circle.sdk.MemberCredential
import org.circle.sdk.MemberId
import org.circle.sdk.OkHttpTransport
import org.circle.sdk.DeliveryOrigin
import org.circle.sdk.StrictJson
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Assumptions.assumeTrue
import java.nio.file.Path
import java.util.concurrent.atomic.AtomicLong
import org.circle.mls.AuthorizationPublicKey as MlsAuthorizationPublicKey

/** One member device: its own engine database, formation and credential. */
data class Member(val engine: CircleMls, val formationId: String, val credential: MemberCredential)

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
        FormationProviderDriver(m.engine, client, m.credential, maxWait, admission, clock = { clock.now })

    /** A driver whose waits advance the harness test clock instead of sleeping. */
    fun fastDriver(m: Member, maxWait: ULong) =
        FormationProviderDriver(m.engine, client, m.credential, maxWait, clock = { clock.now }, sleep = { advanceClock(it) })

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

    // Offline formation

    private fun authorizationKey(): Pair<MlsAuthorizationPublicKey, AuthorizationKey> {
        val signing = AuthorizationKey.generate()
        return MlsAuthorizationPublicKey(signing.keyId.text, signing.publicKey.toByteArray()) to signing
    }

    /**
     * Pairs and binds [labels].size members, one person after another, then
     * finalizes to G03 by routing every transfer to the device holding its
     * recipient key (a deferred input is offered again). Index 0 is the creator.
     * No member knows a CircleID yet: the provider assigns it at provision.
     */
    fun formed(labels: List<String>, dir: Path): List<Member> {
        // H lies in the past: OpenMLS checks KeyPackage lifetimes against the
        // system clock, and every logical time must stay before now.
        val h = (System.currentTimeMillis() / 1000 - 900).toULong()
        val (creatorKey, creatorSigning) = authorizationKey()
        val creator = CircleMls.open(dir.resolve("m0.sqlite").toString())
        val created = creator.formationCreate(origin, labels[0], labels.drop(1), creatorKey, h)
        val devices = mutableListOf(Triple(creator, created.formationId, creatorSigning))
        for ((i, slot) in created.slots.filter { !it.own }.withIndex()) {
            val now = h + 10uL * (i + 1).toULong()
            val (key, signing) = authorizationKey()
            val d = CircleMls.open(dir.resolve("m${i + 1}.sqlite").toString())
            val q1 = creator.formationPairingQr(created.formationId, slot.slotId, now)
            val scan = d.formationScanInvitation(q1, key, now)
            val challenge = creator.formationScanResponse(created.formationId, scan.responseQr, now)
            val response = d.formationReceive(challenge.outbound.first(), now + 1uL)
            val confirm = creator.formationReceive(response.outbound.first(), now + 2uL)
            d.formationReceive(confirm.outbound.first(), now + 3uL)
            val acceptance = d.formationConsent(scan.status.formationId, now + 4uL)
            val attestation = creator.formationReceive(acceptance.outbound.first(), now + 5uL)
            assertEquals(FormationStage.BOUND, d.formationReceive(attestation.outbound.first(), now + 6uL).status.stage)
            devices += Triple(d, scan.status.formationId, signing)
        }
        assertEquals(FormationStage.ALL_BOUND, creator.formationStatus(created.formationId).stage)
        val f = h + 300uL
        var queue = creator.formationFinalize(created.formationId, f).outbound
        var rounds = 0
        while (queue.isNotEmpty()) {
            rounds++
            assertTrue(rounds < 50, "formation made no progress")
            val pending = queue
            queue = mutableListOf()
            for (envelope in pending) {
                var delivered = false
                for ((engine, _, _) in devices) {
                    try {
                        val out = engine.formationReceive(envelope, f + 60uL)
                        assertNotEquals(TransferDisposition.CONFLICT, out.disposition)
                        queue += out.outbound
                        delivered = true
                    } catch (e: CircleMlsException.InvalidInput) {
                        if (e.message?.contains("no local formation key") == true) continue
                        throw e
                    } catch (e: CircleMlsException.NotPermitted) {
                        if (e.message?.contains("deferred") != true) throw e
                        queue += envelope
                        delivered = true
                    }
                    break
                }
                assertTrue(delivered, "envelope for no device")
            }
        }
        val members = devices.map { (engine, fid, signing) ->
            val status = engine.formationStatus(fid)
            assertEquals(FormationStage.READINESS_COMPLETE, status.stage)
            assertNull(status.circleId, "no CircleID before provisioning")
            Member(engine, fid, MemberCredential(MemberId.parse(status.memberId), signing))
        }
        return members
    }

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
            assertTrue(run is FormationProviderRun.Idle, run.toString())
            val status = (run as FormationProviderRun.Idle).status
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

fun plaintexts(s: CircleSession): List<String> =
    s.events().filter { it.kind == EventKind.APPLICATION }.mapNotNull { it.plaintext?.decodeToString() }
