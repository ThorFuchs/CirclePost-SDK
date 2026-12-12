// CSDK-CA-001 §3–4 (PROPOSED): the client side of CP-CA-001 client admission.
// The wallet obtains type-2 Privacy Pass tokens (RFC 9578) from the pinned
// provider's issuer, keeps them per (local profile, origin, tokenKeyID), and
// binds one token durably to each provision or activation that needs one.
// Blinding, finalization and verification run in the Rust core (CA-4); this
// file only orchestrates and stores.
import CircleMLS
import CircleSDK
import Foundation

/// Produces the attestation evidence of one CP-CA-001 attester for a request
/// digest (CSDK-CA-001 §4). The SDK computes the digest; the attester only
/// signs or attests it.
public protocol AdmissionAttester: Sendable {
    /// `apple-app-attest`, `android-key-attestation` or `enrollment-token`.
    var name: String { get }
    /// The `evidence` JSON object for an issuance request, as UTF-8 JSON text.
    func evidence(requestDigest: Data, origin: DeliveryOrigin) async throws -> String
}

/// CA-11: an enrollment token the app or the user provided. The app keeps the
/// token in the profile's secret store; the SDK never logs it.
public struct EnrollmentTokenAttester: AdmissionAttester, CustomStringConvertible {
    public let name = "enrollment-token"
    private let token: Data

    /// `token` is the 32-octet enrollment token.
    public init(token: Data) throws {
        guard token.count == 32 else { throw AdmissionError.invalidEnrollmentToken }
        self.token = token
    }

    /// Accepts the base64url form (43 characters, no padding) a user pastes.
    public init(base64URL text: String) throws {
        guard let token = Base64URL.decodeCanonical(text.trimmingCharacters(in: .whitespacesAndNewlines), length: 32) else {
            throw AdmissionError.invalidEnrollmentToken
        }
        self.token = token
    }

    public func evidence(requestDigest: Data, origin: DeliveryOrigin) async throws -> String {
        "{\"token\":\"\(Base64URL.encode(token))\"}"
    }

    /// Never the token itself.
    public var description: String { "EnrollmentTokenAttester(<redacted>)" }
}

public enum AdmissionError: Error, Equatable, Sendable {
    /// CA-2: the provider requires admission and no registered attester is
    /// one it accepts.
    case admissionUnavailable
    /// CA-8: the provider refused a fresh token too.
    case admissionRejected
    /// The wallet is empty and issuance may not be asked before `notBefore`
    /// (UTC Unix seconds, from a `429` Retry-After).
    case rateLimited(notBefore: UInt64)
    /// No advertised issuer key is valid now.
    case noIssuerKey
    /// The issuer answered with something that is not a valid issuance for
    /// the request; `discarded` tokens did not verify (CA-4).
    case invalidIssuance(String)
    case invalidEnrollmentToken
}

/// Which request a token is bound to (CA-6, CA-7).
public enum AdmissionBinding: Hashable, Sendable {
    case provision(formationID: String)
    case activation(formationID: String, memberID: String)

    var key: String {
        switch self {
        case let .provision(f): "provision/\(f)"
        case let .activation(f, m): "activation/\(f)/\(m)"
        }
    }
}

/// The token wallet of one local profile for one pinned origin.
///
/// State lives in one file in `directory`, which must be the profile's own
/// directory (CSDK-LP-001); tokens are never shared across profiles (CA-3).
/// The file is written atomically, owner-only. Refills happen only when a
/// formation step asks for a token (CA-5), never on a timer.
public actor AdmissionWallet {
    public let origin: DeliveryOrigin
    public let capability: ClientAdmissionCapability
    let attester: any AdmissionAttester
    let client: CirclePostClient
    let file: URL
    let clock: @Sendable () -> UInt64

    struct State: Codable, Equatable {
        /// base64url tokenKeyID → base64url tokens, oldest first.
        var unspent: [String: [String]] = [:]
        /// binding key → base64url token.
        var bound: [String: String] = [:]
        /// Binding keys whose token the provider accepted: later sends of the
        /// same request are identical retries and carry no token.
        var admitted: Set<String> = []
        /// No issuance request before this time (429 Retry-After).
        var notBefore: UInt64 = 0
    }

    /// Throws `AdmissionError.admissionUnavailable` (CA-2) when none of
    /// `attesters` is advertised; the first advertised one is used (CA-12).
    public init(
        directory: URL,
        client: CirclePostClient,
        capability: ClientAdmissionCapability,
        attesters: [any AdmissionAttester],
        clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }
    ) throws {
        guard let attester = attesters.first(where: { capability.attesters.contains($0.name) }) else {
            throw AdmissionError.admissionUnavailable
        }
        self.origin = client.origin
        self.capability = capability
        self.attester = attester
        self.client = client
        self.clock = clock
        // Hosts are [a-z0-9.-] and ':' separates the port, so this is injective.
        let name = client.origin.authority.replacingOccurrences(of: ":", with: "_")
        self.file = directory.appendingPathComponent("admission-\(name).json")
    }

    /// Whether the provider wants a token for this member's activation too.
    public nonisolated var requiredForActivation: Bool { capability.requiredForActivation }

    /// Unspent tokens usable now (bound tokens not counted).
    public func available() throws -> Int {
        let state = try load()
        return usableKeys().reduce(0) { $0 + (state.unspent[$1]?.count ?? 0) }
    }

    /// CA-5: refill when fewer than two tokens are left. Call when the
    /// profile is about to form or join a Circle; `token(for:)` calls it too.
    /// A 429 is recorded and not an error while tokens remain.
    public func prepare() async throws {
        var state = try load()
        let keys = usableKeys()
        state.unspent = state.unspent.filter { keys.contains($0.key) }
        try save(state)
        let count = keys.reduce(0) { $0 + (state.unspent[$1]?.count ?? 0) }
        guard count < 2 else { return }
        do {
            try await refill()
        } catch AdmissionError.rateLimited where count > 0 {
            // Spend what is left; the next refill waits for Retry-After.
        }
    }

    /// The token bound to `binding`, or a fresh one bound to it now (CA-6/7).
    /// Every retry of the same request gets the same token until
    /// `release` or `discard`. Returns the header value, or `nil` once the
    /// provider accepted this binding's token: the provider answers later
    /// sends of the same request as identical retries without evaluating a
    /// token, so none is spent on them.
    public func token(for binding: AdmissionBinding) async throws -> String? {
        let current = try load()
        if current.admitted.contains(binding.key) { return nil }
        if let bound = current.bound[binding.key] { return bound }
        try await prepare()
        var state = try load()
        for key in usableKeys() {
            guard var tokens = state.unspent[key], !tokens.isEmpty else { continue }
            let token = tokens.removeFirst()
            state.unspent[key] = tokens
            state.bound[binding.key] = token
            try save(state)
            return token
        }
        if state.notBefore > clock() { throw AdmissionError.rateLimited(notBefore: state.notBefore) }
        throw AdmissionError.invalidIssuance("the issuer returned no usable token")
    }

    /// The provider accepted the request: the token is spent; delete it
    /// and remember that the binding is admitted.
    public func release(_ binding: AdmissionBinding) throws {
        var state = try load()
        guard state.bound.removeValue(forKey: binding.key) != nil else { return }
        state.admitted.insert(binding.key)
        try save(state)
    }

    /// CA-8: the provider refused the token; it is never sent again.
    public func discard(_ binding: AdmissionBinding) throws {
        var state = try load()
        guard state.bound.removeValue(forKey: binding.key) != nil else { return }
        try save(state)
    }

    /// Drops every record of `formationID` once its formation has ended
    /// (activated, aborted or expired). A token still bound is lost, never
    /// reused for another request (CA-6).
    public func forget(formationID: String) throws {
        var state = try load()
        let prefixes = ["provision/\(formationID)", "activation/\(formationID)/"]
        func matches(_ key: String) -> Bool { key == prefixes[0] || key.hasPrefix(prefixes[1]) }
        state.bound = state.bound.filter { !matches($0.key) }
        state.admitted = state.admitted.filter { !matches($0) }
        try save(state)
    }

    /// One issuance request for at most `maxTokensPerRequest` tokens with the
    /// longest-valid advertised key.
    func refill() async throws {
        var state = try load()
        let now = clock()
        if state.notBefore > now { throw AdmissionError.rateLimited(notBefore: state.notBefore) }
        guard let key = capability.issuerKeys.filter({ $0.notAfter > now }).max(by: { $0.notAfter < $1.notAfter }) else {
            throw AdmissionError.noIssuerKey
        }
        let count = UInt32(min(capability.maxTokensPerRequest, 64))
        let authority = origin.authority
        let pending = try admissionBlind(publicKeySpki: key.publicKey, originAuthority: authority, count: count)
        let blinded = pending.map(\.blindedMessage)
        let digest = try admissionRequestDigest(
            attester: attester.name, issuedAt: now, tokenKeyId: key.tokenKeyID, blindedMessages: blinded)
        let evidence = try await attester.evidence(requestDigest: digest, origin: origin)
        let body = try admissionIssuanceBody(
            attester: attester.name, issuedAt: now, tokenKeyId: key.tokenKeyID, blindedMessages: blinded, evidenceJson: evidence)
        let response: AdmissionTokenResponse
        do {
            response = try await client.issueAdmissionTokens(body: body)
        } catch let CirclePostError.problem(problem, retryAfter) where problem.status == 429 {
            state = try load()
            state.notBefore = clock() + (retryAfter ?? 60)
            try save(state)
            throw AdmissionError.rateLimited(notBefore: state.notBefore)
        }
        guard response.tokenKeyID == key.tokenKeyID, response.blindSignatures.count == pending.count else {
            throw AdmissionError.invalidIssuance("response does not match the request")
        }
        var tokens: [String] = []
        var discarded = 0
        for (p, signature) in zip(pending, response.blindSignatures) {
            if let token = try? admissionFinalize(
                publicKeySpki: key.publicKey, originAuthority: authority, pending: p, blindSignature: signature) {
                tokens.append(try admissionTokenHeader(token: token))
            } else {
                discarded += 1
            }
        }
        state = try load()
        state.unspent[Base64URL.encode(key.tokenKeyID), default: []] += tokens
        try save(state)
        if discarded > 0 { throw AdmissionError.invalidIssuance("\(discarded) tokens did not verify and were discarded") }
    }

    private func usableKeys() -> [String] {
        let now = clock()
        return capability.issuerKeys.filter { $0.notAfter > now }.sorted { $0.notAfter < $1.notAfter }
            .map { Base64URL.encode($0.tokenKeyID) }
    }

    private func load() throws -> State {
        guard FileManager.default.fileExists(atPath: file.path) else { return State() }
        return try JSONDecoder().decode(State.self, from: Data(contentsOf: file))
    }

    private func save(_ state: State) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys
        #if os(iOS) || os(watchOS) || os(tvOS) || os(visionOS)
        try encoder.encode(state).write(to: file, options: [.atomic, .completeFileProtection])
        #else
        try encoder.encode(state).write(to: file, options: .atomic)
        #endif
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
    }
}
