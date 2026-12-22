// An n-member formation up to G03 without any provider, shared by the unit and
// the interop tests.
package org.circlepost

import java.nio.file.Path
import org.circlepost.mls.AuthorizationPublicKey
import org.circlepost.mls.CircleMls
import org.circlepost.mls.CircleMlsException
import org.circlepost.mls.FormationStage
import org.circlepost.mls.TransferDisposition
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue

/** One member device: its own engine database, formation and credential. */
data class Member(val engine: CircleMls, val formationId: String, val credential: MemberCredential)

private fun authorizationKey(): Pair<AuthorizationPublicKey, AuthorizationKey> {
    val signing = AuthorizationKey.generate()
    return AuthorizationPublicKey(signing.keyId.text, signing.publicKey.toByteArray()) to signing
}

/**
 * Pairs and binds [labels].size members, one person after another, then
 * finalizes to G03 by routing every transfer to the device holding its
 * recipient key (a deferred input is offered again). Index 0 is the creator.
 * No member knows a CircleID yet: the provider assigns it at provision.
 */
fun formOffline(origin: String, labels: List<String>, dir: Path): List<Member> {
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
