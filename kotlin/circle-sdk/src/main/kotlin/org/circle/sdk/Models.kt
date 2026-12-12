package org.circle.sdk

/**
 * The CirclePost edition this SDK implements: F1 with errata E01–E04 (E04:
 * provider-assigned CircleIDs, formation routes under `/v1/formations`).
 * Discovery requires exact equality; there is no fallback.
 */
public object CirclePostEdition {
    public const val CURRENT: String = "0.1.0-draft.23"
    public const val FORMATION_PROFILE: String = "circlepost-formation-async-v1"
}

/** Strict response decoding: bounded duplicate-free JSON first (Appendix G), then exact schema mapping. */
public object CirclePostResponse {
    public fun <T> decode(decoder: (JsonValue) -> T, bytes: ByteArray): T = decoder(StrictJson.parse(bytes))
}

/** Maximum exact UTC Unix second representable in CirclePost (Appendix G). */
internal const val MAX_UNIX_SECOND: Long = 253_402_300_799

public enum class CircleState(public val rawValue: String) {
    ACTIVE("active"),
    CLOSED("closed"),
}

/** Field-level reader that enforces required/optional/unknown members. */
internal class WireReader(json: JsonValue, val type: String, allowed: Set<String>) {
    val members: Map<String, JsonValue>

    init {
        val obj = json as? JsonValue.Obj ?: throw CirclePostEncodingException.InvalidJson("$type: not an object")
        val unknown = obj.members.keys - allowed
        if (unknown.isNotEmpty()) throw CirclePostEncodingException.InvalidJson("$type: unknown members ${unknown.sorted()}")
        members = obj.members
    }

    fun fail(key: String) = CirclePostEncodingException.InvalidJson("$type.$key")

    fun has(key: String) = members.containsKey(key)

    fun string(key: String): String = (members[key] as? JsonValue.Str)?.value ?: throw fail(key)

    fun optionalString(key: String): String? = if (has(key)) string(key) else null

    fun integer(key: String, max: Long = JsonValue.MAX_SAFE_INTEGER): Long {
        val v = (members[key] as? JsonValue.Integer)?.value ?: throw fail(key)
        if (v > max) throw fail(key)
        return v
    }

    fun optionalInteger(key: String, max: Long = JsonValue.MAX_SAFE_INTEGER): Long? = if (has(key)) integer(key, max) else null

    fun bool(key: String): Boolean = (members[key] as? JsonValue.Bool)?.value ?: throw fail(key)

    fun decimal(key: String, positive: Boolean = false): ULong {
        val v = CanonicalDecimal.parse(string(key))
        if (positive && v == 0uL) throw fail(key)
        return v
    }

    fun optionalDecimal(key: String, positive: Boolean = false): ULong? = if (has(key)) decimal(key, positive) else null

    fun state(key: String): CircleState = CircleState.entries.firstOrNull { it.rawValue == string(key) } ?: throw fail(key)

    fun timestamp(key: String): String {
        val s = string(key)
        if (UtcTimestamp.unixSeconds(s) == null) throw fail(key)
        return s
    }

    fun obj(key: String, type: String, allowed: Set<String>) = WireReader(members[key] ?: JsonValue.Null, type, allowed)
}

/**
 * RFC 3339 UTC timestamps in the exact 20-character CirclePost form
 * `YYYY-MM-DDTHH:MM:SSZ` (CP-0001 G.1): proleptic Gregorian calendar, no
 * leap second, offsets, fractions or lowercase designators.
 */
public object UtcTimestamp {
    private val pattern = Regex("([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})Z")

    /** Unix seconds for a valid timestamp, or `null`. */
    public fun unixSeconds(text: String): Long? {
        val m = pattern.matchEntire(text) ?: return null
        val (y, mo, d, h, mi, s) = m.destructured.toList().map(String::toInt)
        if (y < 1970 || mo !in 1..12 || h >= 24 || mi >= 60 || s >= 60) return null
        val leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
        val monthDays = intArrayOf(31, if (leap) 29 else 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31)
        if (d !in 1..monthDays[mo - 1]) return null
        // Days from civil (Howard Hinnant), exact for the proleptic Gregorian calendar.
        val yy = if (mo <= 2) y - 1 else y
        val era = yy / 400
        val yoe = yy - era * 400
        val doy = (153 * (mo + if (mo > 2) -3 else 9) + 2) / 5 + d - 1
        val doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
        val days = era.toLong() * 146_097 + doe - 719_468
        return days * 86_400 + h * 3_600 + mi * 60 + s
    }

    private operator fun <T> List<T>.component6(): T = this[5]
}

public data class LogHead(
    val state: CircleState,
    val head: ULong,
    val retentionFloor: ULong,
    val minimumRetentionSeconds: Long,
    val closedAt: Long?,
) {
    public companion object {
        public fun fromJson(json: JsonValue): LogHead {
            val r = WireReader(json, "LogHead", setOf("state", "head", "retentionFloor", "minimumRetentionSeconds", "closedAt"))
            val state = r.state("state")
            val minimum = r.integer("minimumRetentionSeconds", 7_776_000)
            if (minimum < 86_461) throw r.fail("minimumRetentionSeconds")
            val closedAt = r.optionalInteger("closedAt", MAX_UNIX_SECOND)
            if ((state == CircleState.CLOSED) != (closedAt != null)) throw r.fail("closedAt")
            return LogHead(state, r.decimal("head"), r.decimal("retentionFloor", positive = true), minimum, closedAt)
        }
    }
}

public data class AppendReceipt(
    val messageId: MessageId,
    val sequence: ULong,
    /** Raw 32-octet SHA-256 of the stored payload. */
    val payloadSha256: Octets,
    val storedAt: String,
) {
    public companion object {
        public fun fromJson(json: JsonValue): AppendReceipt {
            val r = WireReader(json, "AppendReceipt", setOf("messageID", "sequence", "payloadDigest", "storedAt"))
            val messageId = MessageId.parse(r.string("messageID"))
            val sequence = r.decimal("sequence", positive = true)
            val d = r.obj("payloadDigest", "AppendReceipt.payloadDigest", setOf("algorithm", "value"))
            if (d.string("algorithm") != "sha-256") throw r.fail("payloadDigest")
            val digest = Base64Url.decodeCanonical(d.string("value"), 32) ?: throw r.fail("payloadDigest")
            return AppendReceipt(messageId, sequence, digest, r.timestamp("storedAt"))
        }
    }
}

public data class LogMessage(
    val messageId: MessageId,
    val senderMemberId: MemberId,
    val sequence: ULong,
    val storedAt: String,
    /** Exact opaque payload bytes (one TLS-serialized MLS PrivateMessage for conforming clients). */
    val payload: Octets,
) {
    public companion object {
        public fun fromJson(json: JsonValue): LogMessage {
            val r = WireReader(json, "LogMessage", setOf("messageID", "senderMemberID", "sequence", "storedAt", "payload"))
            val messageId = MessageId.parse(r.string("messageID"))
            val sender = MemberId.parse(r.string("senderMemberID"))
            val sequence = r.decimal("sequence", positive = true)
            val storedAt = r.timestamp("storedAt")
            val payload = Base64Url.decodeCanonical(r.string("payload"))
            if (payload == null || payload.size !in 1..65_536) throw r.fail("payload")
            return LogMessage(messageId, sender, sequence, storedAt, payload)
        }
    }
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
    public companion object {
        public fun fromJson(json: JsonValue): MessagePage {
            val r = WireReader(
                json, "MessagePage",
                setOf("messages", "nextCursor", "headAtRead", "retentionFloorAtRead", "hasMore", "stateAtRead", "closedAt"),
            )
            val items = (r.members["messages"] as? JsonValue.Arr)?.items
            if (items == null || items.size > 100) throw r.fail("messages")
            val messages = items.map(LogMessage::fromJson)
            val nextCursor = r.decimal("nextCursor")
            val headAtRead = r.decimal("headAtRead")
            val floor = r.decimal("retentionFloorAtRead", positive = true)
            val hasMore = r.bool("hasMore")
            val state = r.state("stateAtRead")
            val closedAt = r.optionalInteger("closedAt", MAX_UNIX_SECOND)
            if ((state == CircleState.CLOSED) != (closedAt != null)) throw r.fail("closedAt")
            // Returned entries must be one contiguous run ending at nextCursor.
            for (i in 1 until messages.size) {
                if (messages[i].sequence != messages[i - 1].sequence + 1uL) throw r.fail("messages.sequence")
            }
            if (messages.isNotEmpty() && messages.last().sequence != nextCursor) throw r.fail("nextCursor")
            return MessagePage(messages, nextCursor, headAtRead, floor, hasMore, state, closedAt)
        }
    }
}

public data class LeaveReceipt(
    val circleId: CircleId,
    val memberId: MemberId,
    val closedAt: Long,
    val finalHead: ULong,
    val departedAt: Long,
    val receiptExpiresAt: Long,
) {
    public companion object {
        public fun fromJson(json: JsonValue): LeaveReceipt {
            val r = WireReader(
                json, "LeaveReceipt",
                setOf("circleID", "memberID", "state", "closedAt", "finalHead", "departedAt", "receiptExpiresAt"),
            )
            val circleId = CircleId.parse(r.string("circleID"))
            val memberId = MemberId.parse(r.string("memberID"))
            if (r.string("state") != "closed") throw r.fail("state")
            val closedAt = r.integer("closedAt", MAX_UNIX_SECOND)
            val finalHead = r.decimal("finalHead")
            val departedAt = r.integer("departedAt", MAX_UNIX_SECOND)
            val expires = r.integer("receiptExpiresAt", MAX_UNIX_SECOND)
            if (departedAt < closedAt || expires != departedAt + 86_400) throw r.fail("departedAt")
            return LeaveReceipt(circleId, memberId, closedAt, finalHead, departedAt, expires)
        }
    }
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
    val isCursorExpired: Boolean get() = code == "circlepost.cursor_expired"

    public companion object {
        private val codePattern = Regex("circlepost\\.[a-z][a-z0-9_]*")
        private val requestIdPattern = Regex("[A-Za-z0-9_-]{1,64}")

        private fun length(s: String) = s.codePointCount(0, s.length)

        public fun fromJson(json: JsonValue): Problem {
            val r = WireReader(
                json, "Problem",
                setOf("type", "title", "status", "detail", "instance", "code", "requestID", "requestedCursor", "retentionFloor", "head"),
            )
            val type = r.string("type")
            if (length(type) !in 1..256) throw r.fail("type")
            val title = r.string("title")
            if (length(title) !in 1..256) throw r.fail("title")
            val status = r.integer("status", 599)
            if (status < 400) throw r.fail("status")
            val code = r.string("code")
            if (!codePattern.matches(code) || code.length > 64) throw r.fail("code")
            val detail = r.optionalString("detail")
            if (detail != null && length(detail) > 1024) throw r.fail("detail")
            val instance = r.optionalString("instance")
            if (instance != null && length(instance) > 256) throw r.fail("instance")
            val requestId = r.optionalString("requestID")
            if (requestId != null && !requestIdPattern.matches(requestId)) throw r.fail("requestID")
            val requestedCursor = r.optionalDecimal("requestedCursor")
            val retentionFloor = r.optionalDecimal("retentionFloor", positive = true)
            val head = r.optionalDecimal("head")
            // Only cursor_expired carries the cursor fields, and then all three.
            val cursorFields = listOfNotNull(requestedCursor, retentionFloor, head).size
            if (cursorFields != (if (code == "circlepost.cursor_expired") 3 else 0)) throw r.fail("cursor fields")
            return Problem(type, title, status.toInt(), code, detail, requestId, requestedCursor, retentionFloor, head)
        }
    }
}

/** The eleven fixed bounds and six configured values of a provider offer (CP-RL-001 §1). */
public data class CapabilityLimits(
    val maxRetainedMessages: Long,
    val maxRetainedPayloadBytes: Long,
    val dataRequestsPerMemberPerMinute: Long,
    val controlRequestsPerMemberPerMinute: Long,
    val newAppendsPerMemberPerDay: Long,
    /** Configured logical retention R in seconds. */
    val minimumRetentionSeconds: Long,
) {
    public companion object {
        /** Fixed protocol values; any other advertised value is incompatible. */
        public val FIXED: Map<String, Long> = mapOf(
            "maxMembers" to 8,
            "maxMessageBytes" to 65_536,
            "maxControlBodyBytes" to 16_384,
            "maxRequestTargetBytes" to 4_096,
            "maxRequestHeaderBytes" to 16_384,
            "maxPageSize" to 100,
            "maxPagePayloadBytes" to 524_288,
            "maxLifetimeKeysPerMember" to 64,
            "maxPushSubscriptionsPerMember" to 1,
            "maxPushTokenBytes" to 4_096,
            "pendingFormationSeconds" to 86_400,
        )

        internal fun fromJson(json: JsonValue): CapabilityLimits {
            val configured = setOf(
                "maxRetainedMessages", "maxRetainedPayloadBytes", "dataRequestsPerMemberPerMinute",
                "controlRequestsPerMemberPerMinute", "newAppendsPerMemberPerDay", "minimumRetentionSeconds",
            )
            val r = WireReader(json, "Capabilities.limits", FIXED.keys + configured)
            for ((name, value) in FIXED) if (r.integer(name) != value) throw r.fail(name)
            val messages = r.integer("maxRetainedMessages")
            if (messages < 1) throw r.fail("maxRetainedMessages")
            val payloadBytes = r.integer("maxRetainedPayloadBytes")
            if (payloadBytes < 65_536) throw r.fail("maxRetainedPayloadBytes")
            val data = r.integer("dataRequestsPerMemberPerMinute", 187_649_984_473_769)
            val control = r.integer("controlRequestsPerMemberPerMinute", 187_649_984_473_769)
            val appends = r.integer("newAppendsPerMemberPerDay", 1_125_899_906_842_623)
            if (data < 1 || control < 1 || appends < 1) throw r.fail("rates")
            // 8*6*(D+C) and 8*A must stay safe integers. Each operand is below
            // 2^53, so the products cannot overflow a signed 64-bit Long.
            if ((data + control) * 48 > JsonValue.MAX_SAFE_INTEGER || appends * 8 > JsonValue.MAX_SAFE_INTEGER) {
                throw r.fail("rate envelope")
            }
            val retention = r.integer("minimumRetentionSeconds", 7_776_000)
            if (retention < 86_461) throw r.fail("minimumRetentionSeconds")
            return CapabilityLimits(messages, payloadBytes, data, control, appends, retention)
        }
    }
}

/** Optional Push advertisement (CP-PM-001, CP-PT-001). */
public data class PushCapability(val platforms: Set<String>, val modes: Set<String>)

/**
 * Optional client admission advertisement (CP-CA-001 §2). Tokens are obtained
 * and spent by `org.circle.core.AdmissionWallet` (CSDK-CA-001, PROPOSED).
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
        /** Unpadded base64url DER SubjectPublicKeyInfo, as advertised. */
        val publicKey: String,
        val notAfter: Long,
    ) {
        /** The DER SubjectPublicKeyInfo (RSASSA-PSS 2048), not interpreted here. */
        val publicKeyDer: Octets get() = Base64Url.decodeCanonical(publicKey)!!
    }

    /** Whether the provider wants a token for each Member's activation too. */
    val requiredForActivation: Boolean get() = "activation" in required

    public companion object {
        public const val PROFILE: String = "circlepost-client-admission-v1"
        public const val FEATURE: String = "client-admission"
        private val requiredValues = listOf(listOf("provision"), listOf("provision", "activation"))
        private val attesterNames = setOf("apple-app-attest", "android-key-attestation", "enrollment-token")
        private val publicKeyPattern = Regex("[A-Za-z0-9_-]{1,1024}")

        public fun fromJson(json: JsonValue): ClientAdmissionCapability {
            val r = WireReader(
                json, "Capabilities.clientAdmission",
                setOf("profile", "required", "attesters", "tokenType", "issuerKeys", "issuance", "newCirclesPerHour"),
            )
            if (r.string("profile") != PROFILE) throw r.fail("profile")
            fun strings(key: String): List<String> =
                ((r.members[key] as? JsonValue.Arr)?.items ?: throw r.fail(key)).map { (it as? JsonValue.Str)?.value ?: throw r.fail(key) }
            val required = strings("required")
            if (required !in requiredValues) throw r.fail("required")
            val attesters = strings("attesters")
            if (attesters.size !in 1..3 || attesters.toSet().size != attesters.size || !attesterNames.containsAll(attesters)) {
                throw r.fail("attesters")
            }
            if (r.integer("tokenType") != 2L) throw r.fail("tokenType")
            val keyItems = (r.members["issuerKeys"] as? JsonValue.Arr)?.items
            if (keyItems == null || keyItems.size !in 1..2) throw r.fail("issuerKeys")
            val keys = keyItems.map { item ->
                val k = WireReader(item, "Capabilities.clientAdmission.issuerKeys", setOf("tokenKeyID", "publicKey", "notAfter"))
                val id = Base64Url.decodeCanonical(k.string("tokenKeyID"), 32) ?: throw k.fail("tokenKeyID")
                val publicKey = k.string("publicKey")
                if (!publicKeyPattern.matches(publicKey)) throw k.fail("publicKey")
                val der = Base64Url.decodeCanonical(publicKey) ?: throw k.fail("publicKey")
                // tokenKeyID = SHA-256(DER SPKI) (CP-CA-001 §2, RFC 9578 §6.5).
                if (der.isEmpty() || der.sha256() != id) throw k.fail("tokenKeyID")
                IssuerKey(id, publicKey, k.integer("notAfter", MAX_UNIX_SECOND))
            }
            // Ordered by notAfter; distinct key identifiers.
            for (i in 1 until keys.size) if (keys[i].notAfter < keys[i - 1].notAfter) throw r.fail("issuerKeys")
            if (keys.map { it.tokenKeyId }.toSet().size != keys.size) throw r.fail("issuerKeys")
            val issuance = r.obj(
                "issuance", "Capabilities.clientAdmission.issuance",
                setOf("maxTokensPerRequest", "tokensPerCredentialPerDay", "requestsPerMinute"),
            )
            fun positive(reader: WireReader, key: String): Long = reader.integer(key).also { if (it < 1) throw reader.fail(key) }
            return ClientAdmissionCapability(
                required, attesters.toSet(), keys,
                positive(issuance, "maxTokensPerRequest"), positive(issuance, "tokensPerCredentialPerDay"),
                positive(issuance, "requestsPerMinute"), positive(r, "newCirclesPerHour"),
            )
        }
    }
}

/** `POST /v1/admission/tokens` success (CP-CA-001 §4). */
public data class AdmissionTokenResponse(val tokenKeyId: Octets, val blindSignatures: List<Octets>) {
    public companion object {
        public fun fromJson(json: JsonValue): AdmissionTokenResponse {
            val r = WireReader(json, "AdmissionTokenResponse", setOf("tokenKeyID", "blindSignatures"))
            val id = Base64Url.decodeCanonical(r.string("tokenKeyID"), 32) ?: throw r.fail("tokenKeyID")
            val items = (r.members["blindSignatures"] as? JsonValue.Arr)?.items
            if (items == null || items.size !in 1..64) throw r.fail("blindSignatures")
            return AdmissionTokenResponse(id, items.map { item ->
                Base64Url.decodeCanonical((item as? JsonValue.Str)?.value ?: throw r.fail("blindSignatures"), 256)
                    ?: throw r.fail("blindSignatures")
            })
        }
    }
}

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
)

/**
 * Strictly validated discovery document (OpenAPI `Capabilities`, CP-0001 G.3).
 * Decoding succeeds only for a provider compatible with this SDK's edition.
 */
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

    public companion object {
        private val prohibitedFeatureNames = setOf(
            "welcome-delivery", "delivery-receipts", "delivery-receipt", "read-receipts", "read-receipt",
            "endpoint-receipts", "acknowledgements", "cursors",
        )
        private val featurePattern = Regex("[a-z][a-z0-9-]{0,63}")

        public fun fromJson(json: JsonValue): Capabilities {
            val r = WireReader(
                json, "Capabilities",
                setOf(
                    "protocol", "version", "limits", "retention", "welcomeDelivery", "push", "supportedCoreFeatures",
                    "supportedOptionalFeatures", "formationProfiles", "namespaceCapacity", "clientAdmission",
                ),
            )
            if (r.string("protocol") != "CirclePost") throw r.fail("protocol")
            if (r.string("version") != CirclePostEdition.CURRENT) throw r.fail("version")
            val limits = CapabilityLimits.fromJson(r.members["limits"] ?: JsonValue.Null)

            val retention = r.obj(
                "retention", "Capabilities.retention",
                setOf("policy", "minimumSeconds", "maximumSeconds", "firstAdmissionSeconds", "maximumFutureIssuedSeconds"),
            )
            if (retention.string("policy") != "time-based") throw retention.fail("policy")
            if (retention.integer("minimumSeconds") != limits.minimumRetentionSeconds ||
                retention.integer("maximumSeconds") != limits.minimumRetentionSeconds
            ) {
                throw retention.fail("minimumSeconds")
            }
            if (retention.integer("firstAdmissionSeconds") != 86_400L) throw retention.fail("firstAdmissionSeconds")
            if (retention.integer("maximumFutureIssuedSeconds") != 60L) throw retention.fail("maximumFutureIssuedSeconds")

            val welcome = r.obj("welcomeDelivery", "Capabilities.welcomeDelivery", setOf("supported"))
            if (welcome.bool("supported")) throw welcome.fail("supported")

            fun featureList(key: String, max: Int): List<String> {
                val items = (r.members[key] as? JsonValue.Arr)?.items
                if (items == null || items.size > max) throw r.fail(key)
                val names = items.map { item ->
                    val s = (item as? JsonValue.Str)?.value
                    if (s == null || !featurePattern.matches(s)) throw r.fail(key)
                    s
                }
                if (names.toSet().size != names.size || names.any { it in prohibitedFeatureNames }) throw r.fail(key)
                return names
            }
            val core = featureList("supportedCoreFeatures", 10)
            if (core.toSet() != WireContract.requiredCoreFeatures.toSet()) throw r.fail("supportedCoreFeatures")
            val optional = featureList("supportedOptionalFeatures", 32).toSet()
            if (optional.any { it in core }) throw r.fail("supportedOptionalFeatures")
            if (featureList("formationProfiles", 1) != listOf(CirclePostEdition.FORMATION_PROFILE)) throw r.fail("formationProfiles")

            var push: PushCapability? = null
            if (r.has("push")) {
                val p = r.obj("push", "Capabilities.push", setOf("supported", "platforms", "modes", "tokenProtectionProfile", "targetProfile"))
                if (p.bool("supported")) {
                    fun set(key: String, allowed: Set<String>): Set<String> {
                        val items = (p.members[key] as? JsonValue.Arr)?.items
                        if (items == null || items.size !in 1..2) throw p.fail(key)
                        val values = items.map { item ->
                            val s = (item as? JsonValue.Str)?.value
                            if (s == null || s !in allowed) throw p.fail(key)
                            s
                        }
                        if (values.toSet().size != values.size) throw p.fail(key)
                        return values.toSet()
                    }
                    val platforms = set("platforms", setOf("apns", "fcm"))
                    val modes = set("modes", setOf("generic-alert", "background-wakeup"))
                    if (p.string("tokenProtectionProfile") != "circlepost-push-token-v1") throw p.fail("tokenProtectionProfile")
                    if (p.string("targetProfile") != "circlepost-native-target-v1") throw p.fail("targetProfile")
                    push = PushCapability(platforms, modes)
                } else if (p.members.size != 1) {
                    throw p.fail("supported")
                }
            }
            // Positive Push requires the optional `push` name; negative/absent forbids it.
            if ((push != null) != ("push" in optional)) throw r.fail("push")

            // draft.22: only the live ceiling; no lifetime CircleID ceiling (E04).
            val ns = r.obj("namespaceCapacity", "Capabilities.namespaceCapacity", setOf("maxLiveCircles"))
            val live = ns.integer("maxLiveCircles")
            if (live < 1) throw ns.fail("maxLiveCircles")

            // The object is present if and only if the optional feature is advertised (CP-CA-001 §2).
            val admission = if (r.has("clientAdmission")) ClientAdmissionCapability.fromJson(r.members.getValue("clientAdmission")) else null
            if ((admission != null) != (ClientAdmissionCapability.FEATURE in optional)) throw r.fail("clientAdmission")
            return Capabilities(limits, optional, push, live, admission)
        }
    }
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

    public companion object {
        public fun fromJson(json: JsonValue): CircleStatus {
            val r = WireReader(
                json, "CircleStatus",
                setOf(
                    "circleID", "state", "rosterCommitment", "rosterSize", "confirmationsReceived",
                    "formationID", "expiresAt", "formationOutcome",
                ),
            )
            val circleId = CircleId.parse(r.string("circleID"))
            val state = State.entries.firstOrNull { it.rawValue == r.string("state") } ?: throw r.fail("state")
            val commitment = Base64Url.decodeCanonical(r.string("rosterCommitment"), 32) ?: throw r.fail("rosterCommitment")
            val rosterSize = r.integer("rosterSize", 8).toInt()
            if (rosterSize < 2) throw r.fail("rosterSize")
            val confirmations = r.integer("confirmationsReceived", 8).toInt()
            if (confirmations > rosterSize) throw r.fail("confirmationsReceived")
            val formationId = FormationId.parse(r.string("formationID"))
            val expiresAt = r.integer("expiresAt", MAX_UNIX_SECOND)
            val outcome = FormationOutcome.entries.firstOrNull { it.rawValue == r.string("formationOutcome") }
                ?: throw r.fail("formationOutcome")
            val consistent = when (state) {
                State.PENDING -> outcome == FormationOutcome.PENDING
                State.ACTIVE -> outcome == FormationOutcome.ACTIVATED
                State.CLOSED -> outcome != FormationOutcome.PENDING
            }
            if (!consistent) throw r.fail("formationOutcome")
            return CircleStatus(circleId, state, commitment, rosterSize, confirmations, formationId, expiresAt, outcome)
        }
    }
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

    public companion object {
        public fun fromJson(json: JsonValue): AuthorizationKeyRotationStatus {
            val r = WireReader(
                json, "AuthorizationKeyRotationStatus",
                setOf("memberID", "oldKeyID", "newKeyID", "state", "createdAt", "expiresAt", "confirmedAt"),
            )
            val memberId = MemberId.parse(r.string("memberID"))
            val oldKeyId = KeyId.parse(r.string("oldKeyID"))
            val newKeyId = KeyId.parse(r.string("newKeyID"))
            if (oldKeyId == newKeyId) throw r.fail("newKeyID")
            val state = State.entries.firstOrNull { it.rawValue == r.string("state") } ?: throw r.fail("state")
            val createdAt = r.timestamp("createdAt")
            val expiresAt = r.timestamp("expiresAt")
            val confirmedAt = if (r.has("confirmedAt")) r.timestamp("confirmedAt") else null
            if ((state == State.CONFIRMED) != (confirmedAt != null)) throw r.fail("confirmedAt")
            return AuthorizationKeyRotationStatus(memberId, oldKeyId, newKeyId, state, createdAt, expiresAt, confirmedAt)
        }
    }
}
