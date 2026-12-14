// CSDK-CA-001 (PROPOSED) on the Kotlin side: AdmissionWallet against an
// in-process issuer (RFC 9474 BlindSign as raw RSA with the RFC 9578 A.2
// issuer key) and FormationProviderDriver's bound-token and CA-8 retry
// behaviour. Evidence for the SDK's own logic only; no conformance claim.
package org.circle.core

import kotlinx.coroutines.runBlocking
import org.circle.mls.CircleMls
import org.circle.mls.DeliveryOperation
import org.circle.mls.DeliveryOutcome
import org.circle.mls.DeliveryRequest
import org.circle.mls.admissionVerifyToken
import org.circle.sdk.AuthorizationKey
import org.circle.sdk.Base64Url
import org.circle.sdk.CirclePostClient
import org.circle.sdk.CirclePostTransport
import org.circle.sdk.ClientAdmissionCapability
import org.circle.sdk.DeliveryOrigin
import org.circle.sdk.HttpResponse
import org.circle.sdk.MemberCredential
import org.circle.sdk.MemberId
import org.circle.sdk.Octets
import org.circle.sdk.SignedRequest
import org.circle.sdk.StrictJson
import org.circle.sdk.JsonValue
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows
import org.junit.jupiter.api.io.TempDir
import java.io.File
import java.math.BigInteger
import java.nio.file.Files
import java.security.KeyFactory
import java.security.interfaces.RSAPrivateCrtKey
import java.security.spec.PKCS8EncodedKeySpec
import java.util.Base64

/** An issuer and redeemer in front of a scripted formation answer. */
class AdmissionFront(private val formationAnswer: (SignedRequest) -> HttpResponse) {
    private fun resource(name: String) = AdmissionFront::class.java.getResource("/admission/$name")!!.readText()
    val spki: ByteArray = resource("admission-rfc9578-issuer-spki.hex").trim().chunked(2).map { it.toInt(16).toByte() }.toByteArray()
    private val key: RSAPrivateCrtKey = KeyFactory.getInstance("RSA").generatePrivate(
        PKCS8EncodedKeySpec(Base64.getMimeDecoder().decode(resource("admission-rfc9578-issuer.pem").lines().filterNot { it.startsWith("-----") }.joinToString(""))),
    ) as RSAPrivateCrtKey
    val enrollment = ByteArray(32) { 0x5A }
    val tokenKeyId: Octets = Octets(spki).sha256()
    var issuanceScript = mutableListOf<HttpResponse>()
    var refuseProvisions = 0
    var issued = 0
    var issuanceRequests = 0
    val provisionTokens = mutableListOf<String?>()
    private val spent = mutableSetOf<String>()
    private var accepted = false

    fun capability(maxTokens: Int = 3, required: List<String> = listOf("provision"), attesters: List<String> = listOf("enrollment-token")):
        ClientAdmissionCapability {
        fun list(items: List<String>) = items.joinToString(",", "[", "]") { "\"$it\"" }
        val json = """{"profile":"circlepost-client-admission-v1","required":${list(required)},"attesters":${list(attesters)},""" +
            """"tokenType":2,"issuerKeys":[{"tokenKeyID":"${Base64Url.encode(tokenKeyId)}","publicKey":"${Base64Url.encode(spki)}",""" +
            """"notAfter":4102444800}],"issuance":{"maxTokensPerRequest":$maxTokens,"tokensPerCredentialPerDay":100,""" +
            """"requestsPerMinute":10},"newCirclesPerHour":10}"""
        return ClientAdmissionCapability.fromJson(StrictJson.parse(Octets.utf8(json)))
    }

    val transport = CirclePostTransport { request, _ -> answer(request) }

    private fun problem(status: Int, code: String, retryAfter: Long? = null): HttpResponse {
        val headers = mutableMapOf("Cache-Control" to "no-store", "Content-Type" to "application/problem+json")
        if (retryAfter != null) headers["Retry-After"] = retryAfter.toString()
        return HttpResponse(status, headers, Octets.utf8("""{"type":"about:blank","title":"t","status":$status,"code":"$code"}"""))
    }

    fun rateLimited(seconds: Long) = problem(429, "circlepost.rate_limited", seconds)

    private fun answer(request: SignedRequest): HttpResponse {
        val path = request.targetUri.removePrefix("https://delivery.example")
        if (request.method == "POST" && path == "/v1/admission/tokens") return issue(request)
        if (request.method == "PUT" && path.startsWith("/v1/formations/")) {
            val token = request.headers.firstOrNull { it.name == "CirclePost-Admission-Token" }?.value
            provisionTokens += token
            if (refuseProvisions > 0) {
                refuseProvisions -= 1
                return problem(403, "circlepost.admission_required")
            }
            // An identical retry of an accepted provision is not evaluated.
            if (token == null && accepted) return formationAnswer(request)
            val raw = token?.let { Base64Url.decodeCanonical(it, 354) }
            val valid = raw != null && runCatching { admissionVerifyToken(spki, "delivery.example", raw.toByteArray()) }.isSuccess
            if (!valid || token in spent) return problem(403, "circlepost.admission_required")
            val response = formationAnswer(request)
            if (response.status in 200..299) {
                spent += token!!
                accepted = true
            }
            return response
        }
        return formationAnswer(request)
    }

    private fun issue(request: SignedRequest): HttpResponse {
        issuanceRequests += 1
        assertEquals("application/json", request.headers.firstOrNull { it.name == "Content-Type" }?.value)
        assertNull(request.headers.firstOrNull { it.name == "Signature" }, "issuance carries no CirclePost proof")
        if (issuanceScript.isNotEmpty()) return issuanceScript.removeAt(0)
        val body = StrictJson.parse(request.body!!) as JsonValue.Obj
        val evidence = body.members["evidence"] as JsonValue.Obj
        if ((evidence.members["token"] as JsonValue.Str).value != Base64Url.encode(enrollment)) {
            return problem(403, "circlepost.admission_rejected")
        }
        assertEquals("enrollment-token", (body.members["attester"] as JsonValue.Str).value)
        val blinded = (body.members["blindedMessages"] as JsonValue.Arr).items.map { Base64Url.decodeCanonical((it as JsonValue.Str).value, 256)!! }
        val signatures = blinded.map { m ->
            val s = BigInteger(1, m.toByteArray()).modPow(key.privateExponent, key.modulus).toByteArray()
            val out = ByteArray(256)
            val trimmed = if (s.size > 256) s.copyOfRange(s.size - 256, s.size) else s
            trimmed.copyInto(out, 256 - trimmed.size)
            "\"" + Base64Url.encode(out) + "\""
        }
        issued += signatures.size
        return HttpResponse(
            200, mapOf("Cache-Control" to "no-store", "Content-Type" to "application/json"),
            Octets.utf8("""{"tokenKeyID":"${Base64Url.encode(tokenKeyId)}","blindSignatures":${signatures.joinToString(",", "[", "]")}}"""),
        )
    }
}

class AdmissionWalletTest {
    @TempDir
    lateinit var dir: File

    private var now = 1_800_000_000uL
    private val origin = DeliveryOrigin("https://delivery.example")

    private fun profile(name: String) = File(dir, name).also { it.mkdirs() }

    private fun wallet(front: AdmissionFront, directory: File, attesters: List<AdmissionAttester>? = null) = AdmissionWallet(
        directory, CirclePostClient(origin, front.transport, clock = { now.toLong() }), front.capability(),
        attesters ?: listOf(EnrollmentTokenAttester(front.enrollment)), clock = { now },
    )

    @Test
    fun refillBindingReleaseAndProfileSeparation() = runBlocking {
        val front = AdmissionFront { error("no formation route") }
        val home = profile("a")
        val w = wallet(front, home)
        w.prepare()
        assertEquals(3, front.issued, "one request for maxTokensPerRequest")
        assertEquals(3, w.available())
        w.prepare()
        assertEquals(1, front.issuanceRequests, "no refill while two or more are left")

        val first = w.token(AdmissionBinding.Provision("f1"))!!
        assertEquals(472, first.length)
        assertEquals(first, w.token(AdmissionBinding.Provision("f1")), "a retry gets the same token")
        admissionVerifyToken(front.spki, "delivery.example", Base64Url.decodeCanonical(first, 354)!!.toByteArray())

        // Durable: a new wallet on the same profile directory sees the binding.
        val again = wallet(front, home)
        assertEquals(first, again.token(AdmissionBinding.Provision("f1")))
        assertEquals(2, again.available())
        val file = File(home, "admission-delivery.example.json")
        assertEquals("rw-------", java.nio.file.attribute.PosixFilePermissions.toString(Files.getPosixFilePermissions(file.toPath())))

        again.release(AdmissionBinding.Provision("f1"))
        assertNull(again.token(AdmissionBinding.Provision("f1")), "an admitted provision is retried without a token")
        val second = again.token(AdmissionBinding.Provision("f2"))
        assertNotNull(second)
        assertNotEquals(first, second, "a released token is never handed out again")
        assertEquals(1, again.available())
        again.forget("f1")
        val third = again.token(AdmissionBinding.Activation("f2", "m"))
        assertNotEquals(second, third, "each binding has its own token")

        // Another profile shares nothing (CA-3).
        assertEquals(0, wallet(front, profile("b")).available())
    }

    @Test
    fun rateLimitIsHonouredAndNoAttesterIsUnavailable() = runBlocking {
        val front = AdmissionFront { error("no formation route") }
        val w = wallet(front, profile("a"))
        front.issuanceScript += front.rateLimited(40)
        val limited = assertThrows<AdmissionException.RateLimited> { runBlocking { w.token(AdmissionBinding.Provision("f1")) } }
        assertEquals(now + 40uL, limited.notBefore)
        assertThrows<AdmissionException.RateLimited> { runBlocking { w.prepare() } }
        assertEquals(1, front.issuanceRequests, "no issuance request before Retry-After")
        now += 40uL
        assertNotNull(w.token(AdmissionBinding.Provision("f1")))
        assertEquals(2, front.issuanceRequests)

        assertThrows<AdmissionException.AdmissionUnavailable> {
            AdmissionWallet(
                profile("c"), CirclePostClient(origin, front.transport), front.capability(attesters = listOf("apple-app-attest")),
                listOf(EnrollmentTokenAttester(front.enrollment)),
            )
        }
        assertThrows<AdmissionException.InvalidEnrollmentToken> { EnrollmentTokenAttester.fromBase64Url("short") }
        assertFalse(EnrollmentTokenAttester(front.enrollment).toString().contains(Base64Url.encode(front.enrollment)))
    }

    private val credential = MemberCredential(MemberId.parse("EBESExQVFhcYGRobHB0eHw"), AuthorizationKey.generate())
    private val formation = "v9ka8LHbOyB33Xld05-LcQ"
    private val statusBody = """{"circleID":"AAECAwQFBgcICQoLDA0ODw","state":"pending","rosterCommitment":"${"A".repeat(43)}",""" +
        """"rosterSize":2,"confirmationsReceived":0,"formationID":"$formation","expiresAt":1800086400,"formationOutcome":"pending"}"""
    private fun created() = HttpResponse(201, mapOf("Cache-Control" to "no-store", "Content-Type" to "application/json"), Octets.utf8(statusBody))
    private fun provision() = DeliveryRequest(7uL, DeliveryOperation.PROVISION, formation, credential.memberId.text, credential.key.keyId.text, "{}".toByteArray())

    private fun driver(front: AdmissionFront, w: AdmissionWallet) = FormationProviderDriver(
        CircleMls.openInMemory(), CirclePostClient(origin, front.transport, clock = { now.toLong() }), credential, admission = w, clock = { now },
    )

    @Test
    fun provisionKeepsItsTokenAcrossA503AndRetriesOnceAfterARefusal() = runBlocking {
        var unavailable = 1
        val front = AdmissionFront {
            if (unavailable-- > 0) {
                HttpResponse(503, mapOf("Cache-Control" to "no-store", "Content-Type" to "application/problem+json", "Retry-After" to "3"),
                    Octets.utf8("""{"type":"about:blank","title":"t","status":503,"code":"circlepost.delivery_service_unavailable"}"""))
            } else {
                created()
            }
        }
        val w = wallet(front, profile("a"))
        val d = driver(front, w)
        assertTrue(d.send(provision()) is DeliveryOutcome.Problem)
        assertTrue(d.send(provision()) is DeliveryOutcome.Status)
        assertEquals(front.provisionTokens[0], front.provisionTokens[1], "a 503 retry sends the same token")
        assertTrue(d.send(provision()) is DeliveryOutcome.Status)
        assertNull(front.provisionTokens[2], "an identical retry after acceptance carries no token")
        assertEquals(2, w.available())

        // One refusal: a fresh token goes once.
        val front2 = AdmissionFront { created() }
        front2.refuseProvisions = 1
        val w2 = wallet(front2, profile("b"))
        assertTrue(driver(front2, w2).send(provision()) is DeliveryOutcome.Status)
        assertEquals(2, front2.provisionTokens.size)
        assertNotEquals(front2.provisionTokens[0], front2.provisionTokens[1], "the refused token is not sent again")

        // Two refusals: the second reaches the core as a definite 403.
        val front3 = AdmissionFront { created() }
        front3.refuseProvisions = 2
        val refused = driver(front3, wallet(front3, profile("c"))).send(provision()) as DeliveryOutcome.Problem
        assertEquals(403.toUShort(), refused.httpStatus)
        assertEquals("circlepost.admission_required", refused.code)
        assertEquals(2, front3.provisionTokens.size, "exactly one retry with a fresh token")
    }
}
