// CP-FP-001 §6: carries the provider requests that the circlepost-mls core
// schedules (provision, own activation confirmation, provider abort) over the
// typed CirclePost client, and hands every answer back to the core unchanged in
// meaning. All decisions — which request, when, how often, what an answer
// means, pinning the provider-assigned CircleID, local activation — stay in
// the core; this driver only transports. Requests go to the formation routes
// `/v1/formations/{formationID}` (CirclePost edition 0.1.0-draft.23, erratum E04);
// the client never sends a CircleID.
import CircleMLS
import CircleSDK
import Foundation

/// How a driver run ended.
public enum FormationProviderRun: Equatable {
    /// The core has nothing to send: activated, terminal, paused, budget used
    /// up, waiting for G03, stopped, or the deadline passed. `reason` is the
    /// core's own explanation.
    case idle(reason: String, status: FormationStatus)
    /// The next attempt is due at `notBefore` (UTC Unix seconds), later than
    /// the run may wait. Schedule a later run; it never sends early.
    case deferred(notBefore: UInt64, status: FormationStatus)
}

/// A request the driver refuses to send.
public enum FormationProviderError: Error, Equatable {
    /// The core asks for a request signed by a member or key other than the
    /// driver's credential (the one bound in this member's acceptance).
    case credentialMismatch
    /// The core's request names a FormationID the client cannot address.
    case invalidFormationID(String)
}

/// Drives one formation's provider interaction (CP-FP-001 §6.1–6.3).
///
/// The core persists each request's exposure flag and attempt count before it
/// returns the request, so a crash between `formationProviderStep` and the
/// network never loses an exposure. A request whose outcome is not known
/// (transport failure, untrusted or inconsistent response) is reported as
/// `ProviderOutcome.unknown`; the core then counts it as exposed and possibly
/// applied.
public struct FormationProviderDriver: Sendable {
    public let engine: CircleMls
    public let client: CirclePostClient
    public let credential: MemberCredential
    /// Longest single wait the run performs before returning `.deferred`.
    public let maxWait: UInt64
    /// CP-CA-001: tokens for provision (and activation, if required). `nil`
    /// for a provider without client admission.
    public let admission: AdmissionWallet?
    let clock: @Sendable () -> UInt64
    let sleep: @Sendable (UInt64) async throws -> Void

    public init(
        engine: CircleMls,
        client: CirclePostClient,
        credential: MemberCredential,
        maxWait: UInt64 = 60,
        admission: AdmissionWallet? = nil,
        clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) },
        sleep: @escaping @Sendable (UInt64) async throws -> Void = { try await Task.sleep(nanoseconds: $0 * 1_000_000_000) }
    ) {
        self.engine = engine
        self.client = client
        self.credential = credential
        self.maxWait = maxWait
        self.admission = admission
        self.clock = clock
        self.sleep = sleep
    }

    /// Sends due requests until the core is idle or the next attempt lies
    /// more than `maxWait` seconds ahead. Cancellation stops between steps;
    /// an interrupted request is retried only as the core schedules it.
    public func run(formationID: String) async throws -> FormationProviderRun {
        while true {
            try Task.checkCancellation()
            switch try engine.formationProviderStep(formationId: formationID, now: clock()) {
            case let .idle(reason):
                return .idle(reason: reason, status: try engine.formationStatus(formationId: formationID))
            case let .wait(notBefore):
                let now = clock()
                if notBefore > now {
                    guard notBefore - now <= maxWait else {
                        return .deferred(notBefore: notBefore, status: try engine.formationStatus(formationId: formationID))
                    }
                    try await sleep(notBefore - now)
                }
            case let .send(request):
                let outcome = try await send(request)
                _ = try engine.formationProviderOutcome(
                    formationId: formationID, dispatch: request.dispatch, outcome: outcome, now: clock())
            }
        }
    }

    /// One request over the CirclePost client, mapped to the core's outcome type.
    /// Throws, without sending, when the request cannot be signed as asked;
    /// the core then still counts it as possibly exposed (conservative).
    func send(_ request: ProviderRequest) async throws -> ProviderOutcome {
        guard let formationID = try? FormationID(request.formationId) else {
            throw FormationProviderError.invalidFormationID(request.formationId)
        }
        guard request.memberId == credential.memberID.text, request.keyId == credential.key.keyID.text else {
            throw FormationProviderError.credentialMismatch
        }
        let binding: AdmissionBinding? = switch request.operation {
        case .provision where admission != nil: .provision(formationID: request.formationId)
        case .activate where admission?.requiredForActivation == true:
            .activation(formationID: request.formationId, memberID: request.memberId)
        default: nil
        }
        // CSDK-CA-001 CA-6/7: the token stays bound to this request across
        // retries. Without one the request is not sent (the core already
        // counts it as possibly exposed); the error reaches the app.
        var token: String?
        if let binding, let admission { token = try await admission.token(for: binding) }
        var retried = false
        while true {
            let outcome = await exchange(request, formationID, token)
            guard let binding, let admission else { return outcome }
            switch outcome {
            case let .status(httpStatus, _) where (200..<300).contains(httpStatus):
                if token != nil { try await admission.release(binding) }
            case let .problem(403, code, _) where code == "circlepost.admission_required":
                // CA-8: a definite refusal, so nothing was reserved: discard
                // the token and try once with a fresh one. The second 403
                // goes to the core, which pauses (`admissionRejected`).
                guard token != nil else { break }
                try await admission.discard(binding)
                if !retried {
                    retried = true
                    token = try await admission.token(for: binding)
                    continue
                }
            default:
                // Not reserved (definite problem) or unknown: the same token
                // goes with every retry of this request.
                break
            }
            return outcome
        }
    }

    private func exchange(_ request: ProviderRequest, _ formationID: FormationID, _ token: String?) async -> ProviderOutcome {
        do {
            // No pinnedCircleID here: the core compares every status with its
            // pin and halts on a different CircleID itself (sticky conflict).
            let result: CircleStatusResult
            switch request.operation {
            case .provision:
                result = try await client.provisionCircle(formationID, body: request.body, as: credential, admissionToken: token)
            case .activate:
                result = try await client.confirmActivation(formationID, body: request.body, as: credential, admissionToken: token)
            case .abort:
                result = try await client.abortFormation(formationID, body: request.body, as: credential)
            }
            return .status(httpStatus: UInt16(result.httpStatus), status: Self.status(result.status))
        } catch let CirclePostError.problem(problem, retryAfter) {
            return .problem(httpStatus: UInt16(problem.status), code: problem.code, retryAfter: retryAfter)
        } catch {
            return .unknown(reason: String(describing: error))
        }
    }

    static func status(_ s: CircleSDK.CircleStatus) -> ProviderCircleStatus {
        ProviderCircleStatus(
            circleId: s.circleID.text,
            formationId: s.formationID.text,
            rosterCommitment: Base64URL.encode(s.rosterCommitment),
            rosterSize: UInt64(s.rosterSize),
            confirmationsReceived: UInt64(s.confirmationsReceived),
            expiresAt: s.expiresAt,
            state: s.state.rawValue,
            formationOutcome: s.formationOutcome.rawValue
        )
    }
}
