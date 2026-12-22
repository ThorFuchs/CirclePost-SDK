// CirclePost response values as the Rust core validated them (SDK-D22 §3.2).
// The core checks every answer against the wire contract and the request;
// these are plain Kotlin views of its records, built only from them.
package org.circlepost

import org.circlepost.ffi.CoreAppendReceipt
import org.circlepost.ffi.CoreCapabilities
import org.circlepost.ffi.CoreCircleState
import org.circlepost.ffi.CoreCircleStatus
import org.circlepost.ffi.CoreFormationOutcome
import org.circlepost.ffi.CoreFormationState
import org.circlepost.ffi.CoreLeaveReceipt
import org.circlepost.ffi.CoreLogHead
import org.circlepost.ffi.CoreLogMessage
import org.circlepost.ffi.CoreMessagePage
import org.circlepost.ffi.CorePinnedOffer
import org.circlepost.ffi.CoreProblem
import org.circlepost.ffi.CoreRotationState
import org.circlepost.ffi.CoreRotationStatus
import org.circlepost.mls.circlepostEdition

/** The CirclePost edition this SDK implements. Discovery requires exact equality; there is no fallback. */
public object CirclePostEdition {
    public val CURRENT: String get() = circlepostEdition()
    public const val FORMATION_PROFILE: String = "circlepost-formation-async-v1"
}

public enum class CircleState(public val rawValue: String) {
    ACTIVE("active"),
    CLOSED("closed"),
    ;

    internal companion object {
        fun from(s: CoreCircleState): CircleState = when (s) {
            CoreCircleState.ACTIVE -> ACTIVE
            CoreCircleState.CLOSED -> CLOSED
        }
    }
}

public data class LogHead(
    val state: CircleState,
    val head: ULong,
    val retentionFloor: ULong,
    val minimumRetentionSeconds: Long,
    val closedAt: Long?,
) {
    internal constructor(h: CoreLogHead) : this(
        CircleState.from(h.state), h.head, h.retentionFloor, h.minimumRetentionSeconds.toLong(), h.closedAt?.toLong(),
    )
}

public data class AppendReceipt(
    val messageId: MessageId,
    val sequence: ULong,
    /** Raw 32-octet SHA-256 of the stored payload. */
    val payloadSha256: Octets,
    val storedAt: String,
) {
    internal constructor(r: CoreAppendReceipt) : this(MessageId.parse(r.messageId), r.sequence, Octets(r.payloadSha256), r.storedAt)
}

public data class LogMessage(
    val messageId: MessageId,
    val senderMemberId: MemberId,
    val sequence: ULong,
    val storedAt: String,
    /** Exact opaque payload bytes (one TLS-serialized MLS PrivateMessage for conforming clients). */
    val payload: Octets,
) {
    internal constructor(m: CoreLogMessage) : this(
        MessageId.parse(m.messageId), MemberId.parse(m.senderMemberId), m.sequence, m.storedAt, Octets(m.payload),
    )
}

public data class MessagePage(
    val messages: List<LogMessage>,
    val nextCursor: ULong,
    val headAtRead: ULong,
    val retentionFloorAtRead: ULong,
    val hasMore: Boolean,
    val stateAtRead: CircleState,
    val closedAt: Long?,
) {
    internal constructor(p: CoreMessagePage) : this(
        p.messages.map(::LogMessage), p.nextCursor, p.headAtRead, p.retentionFloorAtRead, p.hasMore,
        CircleState.from(p.stateAtRead), p.closedAt?.toLong(),
    )
}

public data class LeaveReceipt(
    val circleId: CircleId,
    val memberId: MemberId,
    val closedAt: Long,
    val finalHead: ULong,
    val departedAt: Long,
    val receiptExpiresAt: Long,
) {
    internal constructor(r: CoreLeaveReceipt) : this(
        CircleId.parse(r.circleId), MemberId.parse(r.memberId), r.closedAt.toLong(), r.finalHead,
        r.departedAt.toLong(), r.receiptExpiresAt.toLong(),
    )
}

/** RFC 9457 problem details with CirclePost extension members. */
public data class Problem(
    val type: String,
    val title: String,
    val status: Int,
    val code: String,
    val detail: String?,
    val requestId: String?,
    val requestedCursor: ULong?,
    val retentionFloor: ULong?,
    val head: ULong?,
) {
    internal constructor(p: CoreProblem) : this(
        p.problemType, p.title, p.status.toInt(), p.code, p.detail, p.requestId, p.requestedCursor, p.retentionFloor, p.head,
    )

    val isCursorExpired: Boolean get() = code == "circlepost.cursor_expired"
}

/** The six configured values of an offer (CP-RL-001 §1); the core checks the fixed bounds. */
public data class CapabilityLimits(
    val maxRetainedMessages: Long,
    val maxRetainedPayloadBytes: Long,
    val dataRequestsPerMemberPerMinute: Long,
    val controlRequestsPerMemberPerMinute: Long,
    val newAppendsPerMemberPerDay: Long,
    /** Configured logical retention R in seconds. */
    val minimumRetentionSeconds: Long,
)

/** Optional Push advertisement (CP-PM-001, CP-PT-001). */
public data class PushCapability(val platforms: Set<String>, val modes: Set<String>)

/**
 * Optional client admission advertisement (CP-CA-001 §2). Tokens are obtained
 * and spent by [AdmissionWallet] (CSDK-CA-001, PROPOSED).
 */
public data class ClientAdmissionCapability(
    /** Exactly `["provision"]` or `["provision","activation"]`. */
    val required: List<String>,
    val attesters: Set<String>,
    val issuerKeys: List<IssuerKey>,
    val maxTokensPerRequest: Long,
    val tokensPerCredentialPerDay: Long,
    val requestsPerMinute: Long,
    val newCirclesPerHour: Long,
) {
    /** One advertised RFC 9578 token issuer key (type 2, Blind RSA 2048). */
    public data class IssuerKey(
        /** Raw 32-octet SHA-256 of the DER SubjectPublicKeyInfo. */
        val tokenKeyId: Octets,
        /** DER SubjectPublicKeyInfo (RSASSA-PSS 2048), not interpreted here. */
        val publicKey: Octets,
        val notAfter: Long,
    )

    /** Whether the provider wants a token for each Member's activation too. */
    val requiredForActivation: Boolean get() = "activation" in required

    public companion object {
        public const val PROFILE: String = "circlepost-client-admission-v1"
    }
}

/** `POST /v1/admission/tokens` success (CP-CA-001 §4): one blind signature per blinded message, in request order. */
public data class AdmissionTokenResponse(val tokenKeyId: Octets, val blindSignatures: List<Octets>)

/**
 * Offer pinned for a Circle before first provision (CP-0001 G.3). Every later
 * discovery for that Circle must match exactly; a mismatch is incompatible.
 * The client admission `required` and `attesters` are part of the pinned offer
 * (CP-CA-001 §2); `null` when the provider does not advertise admission.
 */
public data class PinnedOffer(
    val maxRetainedMessages: Long,
    val maxRetainedPayloadBytes: Long,
    val dataRequestsPerMemberPerMinute: Long,
    val controlRequestsPerMemberPerMinute: Long,
    val newAppendsPerMemberPerDay: Long,
    val retentionSeconds: Long,
    val admissionRequired: List<String>? = null,
    val admissionAttesters: Set<String>? = null,
) {
    /** The values the core compares; the admission part is the caller's comparison. */
    internal val core: CorePinnedOffer
        get() = CorePinnedOffer(
            maxRetainedMessages.toULong(), maxRetainedPayloadBytes.toULong(), dataRequestsPerMemberPerMinute.toULong(),
            controlRequestsPerMemberPerMinute.toULong(), newAppendsPerMemberPerDay.toULong(), retentionSeconds.toULong(),
        )
}

/** A provider's advertisement, compatible with this SDK's edition (the core refuses an incompatible one). */
public data class Capabilities(
    val limits: CapabilityLimits,
    val supportedOptionalFeatures: Set<String>,
    /** `null` when Push is absent or advertised as unsupported. */
    val push: PushCapability?,
    /** Namespace ceiling `namespaceCapacity.maxLiveCircles`; not occupancy. */
    val maxLiveCircles: Long,
    /** `null` unless the provider advertises the optional `client-admission` profile. */
    val clientAdmission: ClientAdmissionCapability? = null,
) {
    internal constructor(c: CoreCapabilities) : this(
        CapabilityLimits(
            c.limits.maxRetainedMessages.toLong(), c.limits.maxRetainedPayloadBytes.toLong(),
            c.limits.dataRequestsPerMemberPerMinute.toLong(), c.limits.controlRequestsPerMemberPerMinute.toLong(),
            c.limits.newAppendsPerMemberPerDay.toLong(), c.limits.minimumRetentionSeconds.toLong(),
        ),
        c.supportedOptionalFeatures.toSet(),
        c.push?.let { PushCapability(it.platforms.toSet(), it.modes.toSet()) },
        c.maxLiveCircles.toLong(),
        c.clientAdmission?.let { a ->
            ClientAdmissionCapability(
                a.required, a.attesters.toSet(),
                a.issuerKeys.map {
                    ClientAdmissionCapability.IssuerKey(Octets(it.tokenKeyId), Octets(it.publicKey), it.notAfter.toLong())
                },
                a.maxTokensPerRequest.toLong(), a.tokensPerCredentialPerDay.toLong(),
                a.requestsPerMinute.toLong(), a.newCirclesPerHour.toLong(),
            )
        },
    )

    /**
     * The part of the offer that is durably pinned per Circle before first
     * provision. Namespace ceilings and optional features may change compatibly.
     */
    val pinnedOffer: PinnedOffer
        get() = PinnedOffer(
            limits.maxRetainedMessages, limits.maxRetainedPayloadBytes, limits.dataRequestsPerMemberPerMinute,
            limits.controlRequestsPerMemberPerMinute, limits.newAppendsPerMemberPerDay, limits.minimumRetentionSeconds,
            clientAdmission?.required, clientAdmission?.attesters,
        )
}

/**
 * Provider view of a Circle's formation state (OpenAPI `CircleStatus`,
 * CP-FP-001 §6.4). Returned by provision, activation and formation abort.
 */
public data class CircleStatus(
    /**
     * The Provider-generated CircleID (CP-FP-001 §6.1). The client pins it
     * from its first validated status for [formationId]; a different value
     * later for the same formation is a sticky conflict (decided by the core).
     */
    val circleId: CircleId,
    val state: State,
    /** Raw 32-octet roster commitment. */
    val rosterCommitment: Octets,
    val rosterSize: Int,
    val confirmationsReceived: Int,
    val formationId: FormationId,
    /** Immutable original finalization deadline E (UTC Unix seconds). */
    val expiresAt: Long,
    val formationOutcome: FormationOutcome,
) {
    public enum class State(public val rawValue: String) { PENDING("pending"), ACTIVE("active"), CLOSED("closed") }

    public enum class FormationOutcome(public val rawValue: String) {
        PENDING("pending"), ACTIVATED("activated"), ABORTED("aborted"), EXPIRED("expired")
    }

    internal constructor(s: CoreCircleStatus) : this(
        CircleId.parse(s.circleId),
        when (s.state) {
            CoreFormationState.PENDING -> State.PENDING
            CoreFormationState.ACTIVE -> State.ACTIVE
            CoreFormationState.CLOSED -> State.CLOSED
        },
        Octets(s.rosterCommitment), s.rosterSize.toInt(), s.confirmationsReceived.toInt(),
        FormationId.parse(s.formationId), s.expiresAt.toLong(),
        when (s.formationOutcome) {
            CoreFormationOutcome.PENDING -> FormationOutcome.PENDING
            CoreFormationOutcome.ACTIVATED -> FormationOutcome.ACTIVATED
            CoreFormationOutcome.ABORTED -> FormationOutcome.ABORTED
            CoreFormationOutcome.EXPIRED -> FormationOutcome.EXPIRED
        },
    )
}

/** OpenAPI `AuthorizationKeyRotationStatus` (CP-KL-001). */
public data class AuthorizationKeyRotationStatus(
    val memberId: MemberId,
    val oldKeyId: KeyId,
    val newKeyId: KeyId,
    val state: State,
    val createdAt: String,
    val expiresAt: String,
    val confirmedAt: String?,
) {
    public enum class State(public val rawValue: String) { PENDING("pending"), CONFIRMED("confirmed"), EXPIRED("expired") }

    internal constructor(s: CoreRotationStatus) : this(
        MemberId.parse(s.memberId), KeyId.parse(s.oldKeyId), KeyId.parse(s.newKeyId),
        when (s.state) {
            CoreRotationState.PENDING -> State.PENDING
            CoreRotationState.CONFIRMED -> State.CONFIRMED
            CoreRotationState.EXPIRED -> State.EXPIRED
        },
        s.createdAt, s.expiresAt, s.confirmedAt,
    )
}
