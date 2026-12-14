package org.circle.core

import kotlinx.coroutines.runBlocking
import org.circle.mls.CircleMls
import org.circle.mls.DeliveryOperation
import org.circle.mls.DeliveryOutcome
import org.circle.mls.DeliveryRequest
import org.circle.sdk.AuthorizationKey
import org.circle.sdk.CirclePostClient
import org.circle.sdk.CirclePostTransport
import org.circle.sdk.CircleId
import org.circle.sdk.CircleStatus
import org.circle.sdk.FormationId
import org.circle.sdk.HttpResponse
import org.circle.sdk.MemberCredential
import org.circle.sdk.MemberId
import org.circle.sdk.Octets
import org.circle.sdk.DeliveryOrigin
import org.circle.sdk.SignedRequest
import org.circle.sdk.StrictJson
import org.circle.sdk.TransportException
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

class FormationProviderDriverTest {
    private val circle = CircleId.parse("AAECAwQFBgcICQoLDA0ODw")
    private val formation = FormationId.parse("v9ka8LHbOyB33Xld05-LcQ")
    private val credential = MemberCredential(MemberId.parse("EBESExQVFhcYGRobHB0eHw"), AuthorizationKey.generate())
    private val sent = mutableListOf<SignedRequest>()

    private fun driver(answer: (SignedRequest) -> HttpResponse): FormationProviderDriver {
        val transport = CirclePostTransport { request, _ -> sent += request; answer(request) }
        val client = CirclePostClient(DeliveryOrigin("https://delivery.example"), transport, clock = { 1_796_040_000 })
        return FormationProviderDriver(CircleMls.openInMemory(), client, credential)
    }

    private fun request(operation: DeliveryOperation, member: String = credential.memberId.text, key: String = credential.key.keyId.text) =
        DeliveryRequest(7uL, operation, formation.text, member, key, "{}".toByteArray())

    private val statusBody = """{"circleID":"${circle.text}","state":"pending","rosterCommitment":"${"A".repeat(43)}",""" +
        """"rosterSize":2,"confirmationsReceived":0,"formationID":"${formation.text}","expiresAt":1796126400,"formationOutcome":"pending"}"""

    private fun json(status: Int, body: String, media: String = "application/json") =
        HttpResponse(status, mapOf("Cache-Control" to "no-store", "Content-Type" to media), Octets.utf8(body))

    @Test
    fun mapsStatusProblemAndUnknownOutcomes() = runBlocking {
        val created = driver { json(201, statusBody) }.send(request(DeliveryOperation.PROVISION)) as DeliveryOutcome.Status
        assertEquals(201.toUShort(), created.httpStatus)
        assertEquals(FormationProviderDriver.status(CircleStatus.fromJson(StrictJson.parse(statusBody))), created.status)
        assertEquals("pending", created.status.state)
        // E04: the formation route; the Provider-assigned CircleID is handed to the core unchanged.
        assertEquals("https://delivery.example/v1/formations/${formation.text}", sent.single().targetUri)
        assertEquals(circle.text, created.status.circleId)
        assertEquals(formation.text, created.status.formationId)

        val problem = driver {
            json(409, """{"type":"about:blank","title":"t","status":409,"code":"circlepost.circle_conflict"}""", "application/problem+json")
        }.send(request(DeliveryOperation.PROVISION)) as DeliveryOutcome.Problem
        assertEquals("circlepost.circle_conflict", problem.code)

        val unknown = driver { throw TransportException.Network("reset") }.send(request(DeliveryOperation.ACTIVATE))
        assertTrue(unknown is DeliveryOutcome.Unknown)
        assertTrue(sent.last().targetUri.endsWith("/v1/formations/${formation.text}/activation"))

        // A status for another formation is not the answer to this request.
        val foreign = driver { json(201, statusBody.replace(formation.text, "EBESExQVFhcYGRobHB0eHw")) }
            .send(request(DeliveryOperation.PROVISION))
        assertTrue(foreign is DeliveryOutcome.Unknown)
    }

    @Test
    fun refusesForeignCredentialsWithoutSending() = runBlocking {
        val d = driver { error("must not send") }
        assertThrows<FormationProviderException.CredentialMismatch> {
            runBlocking { d.send(request(DeliveryOperation.ABORT, key = AuthorizationKey.generate().keyId.text)) }
        }
        assertThrows<FormationProviderException.InvalidFormationId> {
            runBlocking { d.send(request(DeliveryOperation.ABORT).copy(formationId = "x")) }
        }
        assertTrue(sent.isEmpty())
    }

    /** E04: no CircleID exists before the provider assigns one; the session cannot open by FormationID. */
    @Test
    fun noCircleIdBeforeProviderAssignment() {
        val engine = CircleMls.openInMemory()
        val key = org.circle.mls.AuthorizationPublicKey(credential.key.keyId.text, credential.key.publicKey.toByteArray())
        val created = engine.formationCreate("https://delivery.example", "Anna", listOf("Eva"), key, 1_796_040_000uL)
        assertNull(created.circleId)
        val client = CirclePostClient(DeliveryOrigin("https://delivery.example"), { _, _ -> error("must not send") })
        assertNull(FormationProviderDriver(engine, client, credential).pinnedCircleId(created.formationId))
        val e = assertThrows<CircleSessionException.CircleIdNotAssigned> {
            CircleSession.forFormation(engine, client, credential, created.formationId)
        }
        assertEquals(created.formationId, e.formationId)
    }
}
