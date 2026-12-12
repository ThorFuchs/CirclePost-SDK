// CSDK-CA-001 §3–4 (PROPOSED): the client side of CP-CA-001 client admission.
// Port of the Swift CircleFormation AdmissionWallet. The wallet obtains type-2
// Privacy Pass tokens (RFC 9578) from the pinned provider's issuer, keeps them
// per (local profile, origin, tokenKeyID), and binds one token durably to each
// provision or activation that needs one. Blinding, finalization and
// verification run in the Rust core (CA-4); this file only orchestrates and
// stores.
package org.circle.core

import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.circle.mls.admissionBlind
import org.circle.mls.admissionFinalize
import org.circle.mls.admissionIssuanceBody
import org.circle.mls.admissionRequestDigest
import org.circle.mls.admissionTokenHeader
import org.circle.sdk.AdmissionTokenResponse
import org.circle.sdk.Base64Url
import org.circle.sdk.CirclePostClient
import org.circle.sdk.CirclePostException
import org.circle.sdk.ClientAdmissionCapability
import org.circle.sdk.DeliveryOrigin
import org.circle.sdk.Octets
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.nio.file.attribute.PosixFilePermissions

/**
 * Produces the attestation evidence of one CP-CA-001 attester for a request
 * digest (CSDK-CA-001 §4). The SDK computes the digest; the attester only
 * signs or attests it.
 */
public interface AdmissionAttester {
    /** `apple-app-attest`, `android-key-attestation` or `enrollment-token`. */
    public val name: String

    /** The `evidence` JSON object for an issuance request, as JSON text. */
    public suspend fun evidence(requestDigest: ByteArray, origin: DeliveryOrigin): String
}

/**
 * CA-11: an enrollment token the app or the user provided. The app keeps the
 * token in the profile's secret store; the SDK never logs it.
 */
public class EnrollmentTokenAttester(token: ByteArray) : AdmissionAttester {
    override val name: String = "enrollment-token"
    private val token: ByteArray = token.copyOf()

    init {
        if (token.size != 32) throw AdmissionException.InvalidEnrollmentToken()
    }

    override suspend fun evidence(requestDigest: ByteArray, origin: DeliveryOrigin): String =
        """{"token":"${Base64Url.encode(token)}"}"""

    /** Never the token itself. */
    override fun toString(): String = "EnrollmentTokenAttester(<redacted>)"

    public companion object {
        /** The base64url form (43 characters, no padding) a user pastes. */
        public fun fromBase64Url(text: String): EnrollmentTokenAttester =
            EnrollmentTokenAttester(
                Base64Url.decodeCanonical(text.trim(), 32)?.toByteArray() ?: throw AdmissionException.InvalidEnrollmentToken(),
            )
    }
}

public sealed class AdmissionException(message: String) : Exception(message) {
    /** CA-2: the provider requires admission and no registered attester is one it accepts. */
    public class AdmissionUnavailable : AdmissionException("admission unavailable")

    /** CA-8: the provider refused a fresh token too. */
    public class AdmissionRejected : AdmissionException("admission rejected")

    /** The wallet is empty and issuance may not be asked before [notBefore] (429 Retry-After). */
    public class RateLimited(public val notBefore: ULong) : AdmissionException("rate limited until $notBefore")

    /** No advertised issuer key is valid now. */
    public class NoIssuerKey : AdmissionException("no valid issuer key")

    /** The issuer's answer is not a valid issuance for the request (CA-4). */
    public class InvalidIssuance(reason: String) : AdmissionException(reason)

    public class InvalidEnrollmentToken : AdmissionException("invalid enrollment token")
}

/** Which request a token is bound to (CA-6, CA-7). */
public sealed class AdmissionBinding {
    public data class Provision(val formationId: String) : AdmissionBinding()
    public data class Activation(val formationId: String, val memberId: String) : AdmissionBinding()

    internal val key: String
        get() = when (this) {
            is Provision -> "provision/$formationId"
            is Activation -> "activation/$formationId/$memberId"
        }
}

/**
 * The token wallet of one local profile for one pinned origin.
 *
 * State lives in one owner-only file in [directory], which must be the
 * profile's own directory (CSDK-LP-001); tokens are never shared across
 * profiles (CA-3). Refills happen only when a formation step asks for a token
 * (CA-5), never on a timer.
 *
 * @throws AdmissionException.AdmissionUnavailable when none of [attesters] is advertised (CA-2); the first advertised one is used (CA-12).
 */
public class AdmissionWallet(
    directory: File,
    private val client: CirclePostClient,
    public val capability: ClientAdmissionCapability,
    attesters: List<AdmissionAttester>,
    private val clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
) {
    public val origin: DeliveryOrigin = client.origin
    private val attester: AdmissionAttester =
        attesters.firstOrNull { it.name in capability.attesters } ?: throw AdmissionException.AdmissionUnavailable()
    // Hosts are [a-z0-9.-] and ':' separates the port, so this is injective.
    private val file = File(directory, "admission-${origin.authority.replace(':', '_')}.json")
    private val mutex = Mutex()

    /** Whether the provider wants a token for this member's activation too. */
    public val requiredForActivation: Boolean get() = capability.requiredForActivation

    private class State(
        /** base64url tokenKeyID → base64url tokens, oldest first. */
        val unspent: MutableMap<String, MutableList<String>> = linkedMapOf(),
        /** binding key → base64url token. */
        val bound: MutableMap<String, String> = linkedMapOf(),
        /** Binding keys whose token the provider accepted. */
        val admitted: MutableSet<String> = linkedSetOf(),
        var notBefore: ULong = 0uL,
    )

    /** Unspent tokens usable now (bound tokens not counted). */
    public suspend fun available(): Int = mutex.withLock {
        val state = load()
        usableKeys().sumOf { state.unspent[it]?.size ?: 0 }
    }

    /**
     * CA-5: refill when fewer than two tokens are left. Call when the profile
     * is about to form or join a Circle; [token] calls it too. A 429 is
     * recorded and not an error while tokens remain.
     */
    public suspend fun prepare(): Unit = mutex.withLock { prepareLocked() }

    private suspend fun prepareLocked() {
        val state = load()
        val keys = usableKeys()
        state.unspent.keys.retainAll(keys.toSet())
        save(state)
        val count = keys.sumOf { state.unspent[it]?.size ?: 0 }
        if (count >= 2) return
        try {
            refill()
        } catch (e: AdmissionException.RateLimited) {
            if (count == 0) throw e
        }
    }

    /**
     * The token bound to [binding], or a fresh one bound to it now (CA-6/7).
     * Every retry of the same request gets the same token until [release] or
     * [discard]. Returns the header value, or `null` once the provider
     * accepted this binding's token: later sends of the same request are
     * identical retries the provider answers without evaluating a token.
     */
    public suspend fun token(binding: AdmissionBinding): String? = mutex.withLock {
        val current = load()
        if (binding.key in current.admitted) return@withLock null
        current.bound[binding.key]?.let { return@withLock it }
        prepareLocked()
        val state = load()
        for (key in usableKeys()) {
            val tokens = state.unspent[key] ?: continue
            if (tokens.isEmpty()) continue
            val token = tokens.removeAt(0)
            state.bound[binding.key] = token
            save(state)
            return@withLock token
        }
        if (state.notBefore > clock()) throw AdmissionException.RateLimited(state.notBefore)
        throw AdmissionException.InvalidIssuance("the issuer returned no usable token")
    }

    /** The provider accepted the request: the token is spent; remember the binding as admitted. */
    public suspend fun release(binding: AdmissionBinding): Unit = mutex.withLock {
        val state = load()
        if (state.bound.remove(binding.key) == null) return@withLock
        state.admitted += binding.key
        save(state)
    }

    /** CA-8: the provider refused the token; it is never sent again. */
    public suspend fun discard(binding: AdmissionBinding): Unit = mutex.withLock {
        val state = load()
        if (state.bound.remove(binding.key) == null) return@withLock
        save(state)
    }

    /**
     * Drops every record of [formationId] once its formation has ended. A
     * token still bound is lost, never reused for another request (CA-6).
     */
    public suspend fun forget(formationId: String): Unit = mutex.withLock {
        val state = load()
        fun matches(key: String) = key == "provision/$formationId" || key.startsWith("activation/$formationId/")
        state.bound.keys.removeAll(::matches)
        state.admitted.removeAll(::matches)
        save(state)
    }

    /** One issuance request for at most maxTokensPerRequest tokens with the longest-valid advertised key. */
    private suspend fun refill() {
        val now = clock()
        val pre = load()
        if (pre.notBefore > now) throw AdmissionException.RateLimited(pre.notBefore)
        val key = capability.issuerKeys.filter { it.notAfter.toULong() > now }.maxByOrNull { it.notAfter }
            ?: throw AdmissionException.NoIssuerKey()
        val spki = key.publicKeyDer.toByteArray()
        val tokenKeyId = key.tokenKeyId.toByteArray()
        val authority = origin.authority
        val count = minOf(capability.maxTokensPerRequest, 64L).toUInt()
        val pending = admissionBlind(spki, authority, count)
        val blinded = pending.map { it.blindedMessage }
        val digest = admissionRequestDigest(attester.name, now, tokenKeyId, blinded)
        val evidence = attester.evidence(digest, origin)
        val body = admissionIssuanceBody(attester.name, now, tokenKeyId, blinded, evidence)
        val response: AdmissionTokenResponse = try {
            client.issueAdmissionTokens(Octets(body))
        } catch (e: CirclePostException.ProblemResponse) {
            if (e.problem.status != 429) throw e
            val state = load()
            state.notBefore = clock() + (e.retryAfterSeconds ?: 60uL)
            save(state)
            throw AdmissionException.RateLimited(state.notBefore)
        }
        if (response.tokenKeyId != key.tokenKeyId || response.blindSignatures.size != pending.size) {
            throw AdmissionException.InvalidIssuance("response does not match the request")
        }
        val tokens = mutableListOf<String>()
        var discarded = 0
        for ((p, signature) in pending.zip(response.blindSignatures)) {
            try {
                tokens += admissionTokenHeader(admissionFinalize(spki, authority, p, signature.toByteArray()))
            } catch (_: Exception) {
                discarded += 1
            }
        }
        val state = load()
        state.unspent.getOrPut(Base64Url.encode(key.tokenKeyId)) { mutableListOf() } += tokens
        save(state)
        if (discarded > 0) throw AdmissionException.InvalidIssuance("$discarded tokens did not verify and were discarded")
    }

    private fun usableKeys(): List<String> {
        val now = clock()
        return capability.issuerKeys.filter { it.notAfter.toULong() > now }.sortedBy { it.notAfter }
            .map { Base64Url.encode(it.tokenKeyId) }
    }

    // One record per line: "u <tokenKeyID> <token>", "b <binding> <token>",
    // "a <binding>", "n <notBefore>". No field contains a space.
    private fun load(): State {
        val state = State()
        if (!file.exists()) return state
        for (line in file.readLines()) {
            val f = line.split(' ')
            when (f[0]) {
                "u" -> state.unspent.getOrPut(f[1]) { mutableListOf() } += f[2]
                "b" -> state.bound[f[1]] = f[2]
                "a" -> state.admitted += f[1]
                "n" -> state.notBefore = f[1].toULong()
                else -> throw IllegalStateException("admission wallet: unreadable record")
            }
        }
        return state
    }

    private fun save(state: State) {
        val text = buildString {
            for ((k, tokens) in state.unspent) for (t in tokens) append("u $k $t\n")
            for ((b, t) in state.bound) append("b $b $t\n")
            for (b in state.admitted) append("a $b\n")
            append("n ${state.notBefore}\n")
        }
        val tmp = File(file.parentFile, file.name + ".tmp")
        tmp.writeText(text)
        try {
            Files.setPosixFilePermissions(tmp.toPath(), PosixFilePermissions.fromString("rw-------"))
        } catch (_: UnsupportedOperationException) {
            // Not a POSIX file system (Android app storage is private anyway).
        }
        Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
    }
}
