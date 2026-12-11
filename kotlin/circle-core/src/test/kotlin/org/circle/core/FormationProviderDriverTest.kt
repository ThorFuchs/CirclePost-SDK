package org.circle.core

import kotlinx.coroutines.runBlocking
import org.circle.mls.CircleMls
import org.circle.mls.ProviderOperation
import org.circle.mls.ProviderOutcome
import org.circle.mls.ProviderRequest
import org.circle.sdk.AuthorizationKey
import org.circle.sdk.CdaClient
import org.circle.sdk.CdaTransport
import org.circle.sdk.CircleId
import org.circle.sdk.CircleStatus
import org.circle.sdk.HttpResponse
import org.circle.sdk.MemberCredential
import org.circle.sdk.MemberId
import org.circle.sdk.Octets
import org.circle.sdk.ProviderOrigin
import org.circle.sdk.SignedRequest
import org.circle.sdk.StrictJson
import org.circle.sdk.TransportException
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

class FormationProviderDriverTest {
    private val circle = CircleId.parse("AAECAwQFBgcICQoLDA0ODw")
    private val credential = MemberCredential(MemberId.parse("EBESExQVFhcYGRobHB0eHw"), AuthorizationKey.generate())
    private val sent = mutableListOf<SignedRequest>()

    private fun driver(answer: (SignedRequest) -> HttpResponse): FormationProviderDriver {
        val transport = CdaTransport { request, _ -> sent += request; answer(request) }
        val client = CdaClient(ProviderOrigin("https://provider.example"), transport, clock = { 1_796_040_000 })
        return FormationProviderDriver(CircleMls.openInMemory(), client, credential)
    }

    private fun request(operation: ProviderOperation, member: String = credential.memberId.text, key: String = credential.key.keyId.text) =
        ProviderRequest(7uL, operation, circle.text, member, key, "{}".toByteArray())

    private val statusBody = """{"circleID":"${circle.text}","state":"pending","rosterCommitment":"${"A".repeat(43)}",""" +
        """"rosterSize":2,"confirmationsReceived":0,"formationID":"EBESExQVFhcYGRobHB0eHw","expiresAt":1796126400,"formationOutcome":"pending"}"""

    private fun json(status: Int, body: String, media: String = "application/json") =
        HttpResponse(status, mapOf("Cache-Control" to "no-store", "Content-Type" to media), Octets.utf8(body))

    @Test
    fun mapsStatusProblemAndUnknownOutcomes() = runBlocking {
        val created = driver { json(201, statusBody) }.send(request(ProviderOperation.PROVISION)) as ProviderOutcome.Status
        assertEquals(201.toUShort(), created.httpStatus)
        assertEquals(FormationProviderDriver.status(CircleStatus.fromJson(StrictJson.parse(statusBody))), created.status)
        assertEquals("pending", created.status.state)
        assertTrue(sent.single().targetUri.endsWith("/v1/circles/${circle.text}"))

        val problem = driver {
            json(409, """{"type":"about:blank","title":"t","status":409,"code":"cda.circle_conflict"}""", "application/problem+json")
        }.send(request(ProviderOperation.PROVISION)) as ProviderOutcome.Problem
        assertEquals("cda.circle_conflict", problem.code)

        val unknown = driver { throw TransportException.Network("reset") }.send(request(ProviderOperation.ACTIVATE))
        assertTrue(unknown is ProviderOutcome.Unknown)
        assertTrue(sent.last().targetUri.endsWith("/activation"))
    }

    @Test
    fun refusesForeignCredentialsWithoutSending() = runBlocking {
        val d = driver { error("must not send") }
        assertThrows<FormationProviderException.CredentialMismatch> {
            runBlocking { d.send(request(ProviderOperation.ABORT, key = AuthorizationKey.generate().keyId.text)) }
        }
        assertThrows<FormationProviderException.InvalidCircleId> {
            runBlocking { d.send(request(ProviderOperation.ABORT).copy(circleId = "x")) }
        }
        assertTrue(sent.isEmpty())
    }
}
