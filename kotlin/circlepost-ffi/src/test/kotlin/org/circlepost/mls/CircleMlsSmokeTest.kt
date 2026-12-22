// Smoke test of the UniFFI Kotlin bindings on the JVM (JNA): formation,
// framed log records and ordered receive across the FFI boundary. Port of
// rust/circlepost-ffi/swift-smoke/Tests/CircleMLSSmokeTests. Local engine evidence
// only; the protocol behaviour itself is covered by the Rust tests.
//
// CirclePost 0.1.0-draft.23 (E04): the formation and the MLS group are keyed by the
// client FormationID; ordinary operations address the membership by the
// Provider-assigned CircleID once it is pinned.
package org.circlepost.mls

import java.nio.ByteBuffer
import java.nio.file.Path
import java.util.Base64
import org.circlepost.ffi.AuthorizationSigner
import org.circlepost.ffi.CodeMessageKind
import org.circlepost.ffi.CoreSession
import org.circlepost.ffi.SessionCommand
import org.circlepost.ffi.SessionException
import org.circlepost.ffi.SignerException
import org.circlepost.ffi.codeMessageInfo
import org.circlepost.ffi.codeNameplate
import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir

private const val ORIGIN = "https://delivery.example"
private const val FORMATION = "AAECAwQFBgcICQoLDA0ODw"

/** Stands in for the Provider-assigned CircleID ([0x42; 16]). */
private const val CIRCLE = "QkJCQkJCQkJCQkJCQkJCQg"

private fun b64url(bytes: ByteArray) = Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)

private fun memberId(i: Int) = b64url(ByteArray(16) { i.toByte() })

private fun messageId(n: Int): String {
    val random = ByteArray(16)
    ByteBuffer.wrap(random).putInt(n)
    return "m1.1796040000.${b64url(random)}"
}

private fun hex(text: String) = ByteArray(text.length / 2) { text.substring(it * 2, it * 2 + 2).toInt(16).toByte() }

private fun nowSeconds() = (System.currentTimeMillis() / 1000).toULong()

// RFC 8032 test-vector public keys stand in for CirclePost HTTP keys.
private val creatorKey = AuthorizationPublicKey(memberId(7), hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"))
private val inviteeKey = AuthorizationPublicKey(memberId(8), hex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"))

class CircleMlsSmokeTest {
    /** Forms a two-member Circle and pins [CIRCLE] on both; returns (creator, joiner) results. */
    private fun form(a: CircleMls, b: CircleMls): List<FormationResult> {
        val ka = a.beginFormation(FORMATION, memberId(1), ORIGIN)
        val kb = b.beginFormation(FORMATION, memberId(2), ORIGIN)
        val roster = listOf(RosterEntry(memberId(1), ka), RosterEntry(memberId(2), kb))
        val now = nowSeconds()
        val kp = b.createKeyPackage(FORMATION, now - 60uL, now + 3600uL)
        val created = a.createGroup(FORMATION, roster, listOf(kp))
        val joined = b.joinGroup(FORMATION, roster, requireNotNull(created.welcome))
        a.pinCircleId(FORMATION, CIRCLE)
        b.pinCircleId(FORMATION, CIRCLE)
        return listOf(created, joined)
    }

    private fun assertSameRecord(expected: PreparedRecord, actual: PreparedRecord?) {
        assertNotNull(actual)
        assertEquals(expected.messageId, actual!!.messageId)
        assertEquals(expected.atHead, actual.atHead)
        assertEquals(expected.kind, actual.kind)
        assertArrayEquals(expected.bytes, actual.bytes)
    }

    @Test
    fun formationAndMessageRoundTrip() {
        CircleMls.openInMemory().use { a ->
            CircleMls.openInMemory().use { b ->
                val results = form(a, b)
                assertEquals(listOf(1uL, 1uL), results.map { it.epoch })
                assertArrayEquals(results[0].epochAuthenticator, results[1].epochAuthenticator)
                assertArrayEquals(
                    a.readinessExporter(FORMATION, "ctx".toByteArray()),
                    b.readinessExporter(FORMATION, "ctx".toByteArray()),
                )

                val record = a.prepareApplication(CIRCLE, 0uL, messageId(1), "hello".toByteArray(), "intent-1")
                assertEquals(RecordKind.APPLICATION, record.kind)
                assertArrayEquals(byteArrayOf(0, 1, 0, 2), record.bytes.copyOf(4), "mls10 PrivateMessage")
                assertSameRecord(record, a.pendingRecord(CIRCLE))

                val entry = LogEntry(1uL, memberId(1), record.messageId, record.bytes)
                assertEquals(ReceiveOutcome.OwnEcho(record.messageId, RecordKind.APPLICATION, 1uL), a.receive(CIRCLE, entry))
                val received = b.receive(CIRCLE, entry) as ReceiveOutcome.Application
                assertEquals(memberId(1), received.senderMemberId)
                assertArrayEquals("hello".toByteArray(), received.plaintext)
                assertNull(received.notAcceptedMessageId)

                assertEquals(listOf(EventKind.APPLICATION), b.events(CIRCLE).map { it.kind })
                b.acknowledgeEvents(CIRCLE, 1uL)
                assertTrue(b.events(CIRCLE).isEmpty())
                assertEquals(1uL, b.status(CIRCLE).cursor)
                assertNull(a.status(CIRCLE).pending)
            }
        }
    }

    @Test
    fun errorsCrossTheBoundary() {
        CircleMls.openInMemory().use { a ->
            assertThrows<CircleMlsException.UnknownCircle> { a.status(CIRCLE) }
            assertThrows<CircleMlsException.InvalidInput> { a.beginFormation("not-a-formation", memberId(1), ORIGIN) }
            assertEquals("0.1.0-draft.23", circlepostEdition())
        }
    }

    /** Ordinary operations need the pinned CircleID; the FormationID is never one (E04). */
    @Test
    fun pinningAcrossFfi() {
        CircleMls.openInMemory().use { a ->
            a.beginFormation(FORMATION, memberId(1), ORIGIN)
            assertThrows<CircleMlsException.UnknownCircle> { a.status(CIRCLE) }
            assertThrows<CircleMlsException.UnknownCircle> { a.status(FORMATION) }
            assertThrows<CircleMlsException.UnknownCircle> {
                a.prepareApplication(FORMATION, 0uL, messageId(1), "x".toByteArray(), null)
            }
            assertThrows<CircleMlsException> { a.pinCircleId(FORMATION, "not-an-id") }
            a.pinCircleId(FORMATION, CIRCLE)
            a.pinCircleId(FORMATION, CIRCLE)
            assertEquals(Phase.FORMING, a.status(CIRCLE).phase)
            // One CircleID addresses exactly one local membership.
            val otherFormation = b64url(ByteArray(16) { 0x55 })
            a.beginFormation(otherFormation, memberId(1), ORIGIN)
            assertThrows<CircleMlsException.NotPermitted> { a.pinCircleId(otherFormation, CIRCLE) }
            // A different CircleID for a pinned membership is a sticky conflict; the first pin wins.
            val other = b64url(ByteArray(16) { 0x66 })
            a.pinCircleId(FORMATION, other)
            assertTrue(requireNotNull(a.status(CIRCLE).blocked).startsWith("circle_conflict"))
            assertThrows<CircleMlsException.UnknownCircle> { a.status(other) }
        }
    }

    @Test
    fun stateSurvivesReopen(@TempDir dir: Path) {
        val path = dir.resolve("a.sqlite").toString()
        CircleMls.openInMemory().use { b ->
            val record = CircleMls.open(path).use { a ->
                form(a, b)
                a.prepareSelfUpdate(CIRCLE, 0uL, messageId(2))
            }
            CircleMls.open(path).use { reopened ->
                assertSameRecord(record, reopened.pendingRecord(CIRCLE))
                val entry = LogEntry(1uL, memberId(1), record.messageId, record.bytes)
                assertEquals(ReceiveOutcome.OwnEcho(record.messageId, RecordKind.SELF_UPDATE, 2uL), reopened.receive(CIRCLE, entry))
                assertEquals(ReceiveOutcome.PeerCommit(memberId(1), 2uL, null), b.receive(CIRCLE, entry))
            }
        }
    }

    /** Pairs creator `a` with invitee `b` up to BOUND, starting at logical time [t]. */
    private fun pair(a: CircleMls, b: CircleMls, t: ULong): Pair<FormationStatus, FormationOutput> {
        val created = a.formationCreate(ORIGIN, "Anna", listOf("Eva"), creatorKey, t)
        assertEquals(FormationStage.PAIRING, created.stage)
        val slot = created.slots.first { !it.own }
        val q1 = a.formationPairingQr(created.formationId, slot.slotId, t)
        assertTrue(q1.startsWith("CP1:"))
        val scan = b.formationScanInvitation(q1, inviteeKey, t)
        val challenge = a.formationScanResponse(created.formationId, scan.responseQr, t)
        val response = b.formationReceive(challenge.outbound.first(), t + 1uL)
        assertEquals(listOf("Anna", "Eva"), response.status.slots.map { it.displayLabel }.sorted())
        val confirm = a.formationReceive(response.outbound.first(), t + 2uL)
        val waiting = b.formationReceive(confirm.outbound.first(), t + 3uL)
        assertEquals(FormationStage.AWAITING_CONSENT, waiting.status.stage)
        val acceptance = b.formationConsent(scan.status.formationId, t + 4uL)
        val attestation = a.formationReceive(acceptance.outbound.first(), t + 5uL)
        assertEquals(FormationStage.ALL_BOUND, attestation.status.stage)
        assertNotNull(attestation.status.boundRosterCommitment)
        val bound = b.formationReceive(attestation.outbound.first(), t + 6uL)
        assertEquals(FormationStage.BOUND, bound.status.stage)
        val replay = a.formationReceive(acceptance.outbound.first(), t + 7uL)
        assertEquals(TransferDisposition.DUPLICATE, replay.disposition)
        assertEquals(attestation.outbound.size, replay.outbound.size)
        attestation.outbound.indices.forEach { assertArrayEquals(attestation.outbound[it], replay.outbound[it]) }
        return created to attestation
    }

    /**
     * CP-PC-001 code pairing across the FFI (SDK-D20): the four carrier
     * messages are opaque bytes, routed by [codeMessageInfo]; both sides
     * show the same sas, and the CP-FP-001 exchange continues as after a scan.
     */
    @Test
    fun codePairingAcrossFfi() {
        val t = 1_796_040_000uL
        CircleMls.openInMemory().use { a ->
            CircleMls.openInMemory().use { b ->
                val created = a.formationCreate(ORIGIN, "Anna", listOf("Eva"), creatorKey, t)
                val slot = created.slots.first { !it.own }
                a.formationOfferCode(created.formationId, slot.slotId, t).use { offer ->
                    val code = offer.code()
                    val announce = offer.announce()
                    val info = codeMessageInfo(announce)
                    assertEquals(CodeMessageKind.ANNOUNCE, info.kind)
                    assertEquals(codeNameplate(code.lowercase()), info.nameplate)
                    FormationCodeEntry(code, announce).use { entry ->
                        val c1 = entry.c1()
                        assertEquals(CodeMessageKind.ONE, codeMessageInfo(c1).kind)
                        val c2 = requireNotNull(offer.onC1(c1, t + 1uL))
                        assertEquals(CodeMessageKind.TWO, codeMessageInfo(c2).kind)
                        val joined = b.formationCodeJoin(entry, c2, inviteeKey, t + 2uL) as CodeJoin.Joined
                        assertEquals(FormationStage.AWAITING_CHALLENGE, joined.status.stage)
                        val check = a.formationCodeCheck(offer, joined.c3, t + 3uL) as CodeCheck.Verified
                        assertEquals(joined.sas, check.sas)
                        assertEquals(4, check.sas.length)
                        val challenge = a.formationConfirmCode(offer, t + 4uL)
                        val response = b.formationReceive(challenge.outbound.first(), t + 5uL)
                        val confirm = a.formationReceive(response.outbound.first(), t + 6uL)
                        assertEquals(FormationStage.AWAITING_CONSENT, b.formationReceive(confirm.outbound.first(), t + 7uL).status.stage)
                        val acceptance = b.formationConsent(joined.status.formationId, t + 8uL)
                        val attestation = a.formationReceive(acceptance.outbound.first(), t + 9uL)
                        assertEquals(FormationStage.ALL_BOUND, attestation.status.stage)
                        assertEquals(FormationStage.BOUND, b.formationReceive(attestation.outbound.first(), t + 10uL).status.stage)
                    }
                }
                assertThrows<CircleMlsException.InvalidInput> { codeMessageInfo("{}".encodeToByteArray()) }
            }
        }
    }

    /** CP-FP-001 direct pairing across the FFI: QR texts and opaque envelopes only. */
    @Test
    fun asynchronousPairingAcrossFfi() {
        CircleMls.openInMemory().use { a -> CircleMls.openInMemory().use { b -> pair(a, b, 1_796_040_000uL) } }
    }

    @Test
    fun finalizationToReadinessAndActivationAcrossFfi() {
        // OpenMLS checks KeyPackage lifetimes against the system clock: H lies
        // two hours back and every logical time stays before the real time.
        val h = nowSeconds() - 7200uL
        CircleMls.openInMemory().use { a ->
            CircleMls.openInMemory().use { b ->
                val (created, _) = pair(a, b, h)
                val f = h + 600uL
                val start = a.formationFinalize(created.formationId, f)
                assertEquals(FormationStage.FINALIZING, start.status.stage)
                assertEquals(f + 86_400uL, start.status.finalizationExpiresAt)
                val offer = b.formationReceive(start.outbound.first(), f + 10uL)
                assertEquals(FormationStage.OFFER_SENT, offer.status.stage)
                val group = a.formationReceive(offer.outbound.first(), f + 20uL)
                assertEquals(FormationStage.GROUP_ESTABLISHED, group.status.stage)
                assertEquals(2, group.outbound.size)
                val joined = b.formationReceive(group.outbound[0], f + 30uL)
                val complete = b.formationReceive(group.outbound[1], f + 31uL)
                assertEquals(FormationStage.READINESS_COMPLETE, complete.status.stage)
                val done = a.formationReceive(joined.outbound.first(), f + 40uL)
                assertEquals(FormationStage.READINESS_COMPLETE, done.status.stage)
                assertEquals(complete.status.rosterCommitment, done.status.rosterCommitment)
                assertEquals(2u, done.status.readinessCount)

                // No CircleID before the provider assigns one (E04).
                assertNull(done.status.circleId)
                assertThrows<CircleMlsException.UnknownCircle> { a.status(created.formationId) }
                val activation = a.formationActivation(created.formationId)
                val body = requireNotNull(activation.provisionBody)
                assertTrue(body.decodeToString().contains("\"rosterCommitment\":\"${activation.rosterCommitment}\""))
                assertTrue(body.decodeToString().contains("\"formationID\":\"${created.formationId}\""))
                assertTrue(!body.decodeToString().contains("circleID"), "the provision body carries no CircleID")
                // Local activation only through a validated provider answer (§6.2).
                val provision = a.formationDeliveryStep(created.formationId, f + 50uL) as DeliveryStep.Send
                assertEquals(DeliveryOperation.PROVISION, provision.request.operation)
                assertEquals(created.formationId, provision.request.formationId)
                assertArrayEquals(body, provision.request.body)
                val circle = CIRCLE
                fun status(state: String, outcome: String, count: ULong) = DeliveryCircleStatus(
                    circle, created.formationId, activation.rosterCommitment, 2uL, count, activation.expiresAt, state, outcome,
                )
                val provisioned = a.formationDeliveryOutcome(
                    created.formationId, provision.request.dispatch,
                    DeliveryOutcome.Status(201.toUShort(), status("pending", "pending", 0uL)), f + 51uL,
                )
                // Pinned from the first validated status; still gated until activation.
                assertEquals(circle, provisioned.circleId)
                assertEquals(1uL, a.status(circle).epoch)
                assertThrows<CircleMlsException> { a.prepareApplication(circle, 0uL, messageId(1), "x".toByteArray(), null) }
                val confirm = a.formationDeliveryStep(created.formationId, f + 51uL) as DeliveryStep.Send
                assertEquals(DeliveryOperation.ACTIVATE, confirm.request.operation)
                val activated = a.formationDeliveryOutcome(
                    created.formationId, confirm.request.dispatch,
                    DeliveryOutcome.Status(200.toUShort(), status("active", "activated", 2uL)), f + 52uL,
                )
                assertEquals(FormationStage.ACTIVATED, activated.stage)
                assertTrue(activated.keysErased)
                a.prepareApplication(circle, 0uL, messageId(1), "x".toByteArray(), null)
            }
        }
    }
    /** S16b-2: the core session's FFI surface and the signer callback load in Kotlin (SDK-D21 §3). */
    @Test
    fun coreSessionRefusesMalformedInputAtTheBoundary() {
        val circle = "AAECAwQFBgcICQoLDA0ODw"
        val member = "AQEBAQEBAQEBAQEBAQEBAQ"
        val locked = object : AuthorizationSigner {
            override fun keyId(): String = "AgICAgICAgICAgICAgICAg"
            override fun sign(message: ByteArray): ByteArray = throw SignerException.KeyStore("device locked")
        }
        CircleMls.openInMemory().use { engine ->
            assertThrows<SessionException.InvalidInput> { CoreSession(engine, "http://delivery.example", circle, member) }
            assertThrows<SessionException.InvalidInput> { CoreSession(engine, ORIGIN, "short", member) }
            CoreSession(engine, ORIGIN, circle, member).use { session ->
                assertThrows<SessionException.InvalidInput> {
                    session.start(SessionCommand.RotateKey(ByteArray(31)), locked, null, 1_796_040_000uL)
                }
                assertThrows<SessionException> { session.start(SessionCommand.Pull, locked, null, 1_796_040_000uL) }
                assertTrue(!session.inProgress())
            }
        }
    }
}
