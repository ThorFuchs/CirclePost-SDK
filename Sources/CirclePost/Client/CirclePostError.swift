import Foundation

/// Errors surfaced by `CirclePostClient`. Only `.problem` is a trusted CirclePost answer;
/// every other case is untrusted and, for a mutating operation, leaves the
/// provider-side outcome unknown (stop and reconcile, CP-0001 G.4).
public enum CirclePostError: Error, Equatable, Sendable {
    /// A conforming CirclePost Problem Details response from the pinned origin.
    case problem(Problem, retryAfterSeconds: UInt64?)
    /// The response does not satisfy the CirclePost wire contract (intermediary,
    /// redirect, cache artifact, unknown status/code or invalid body).
    case untrustedResponse(String)
    /// The request could not complete; no response was interpreted.
    case transport(TransportError)
    /// A success response contradicts the request it answers.
    case inconsistentResponse(String)
    /// The request violates a CirclePost client-side bound and was not sent.
    case invalidRequest(String)
    /// A formation response carries a CircleID different from the one pinned
    /// for this formation: a sticky safety conflict, handled like
    /// `409 circlepost.circle_conflict` (CP-FP-001 §6.4, erratum E04 §1.3).
    case circleIDConflict(pinned: CircleID, received: CircleID)

    /// Whether the provider may or may not have applied a mutating request.
    public var outcomeUnknown: Bool {
        switch self {
        case .problem, .invalidRequest, .circleIDConflict: false
        case .untrustedResponse, .transport, .inconsistentResponse: true
        }
    }
}


extension CirclePostError {
    /// The core's `CirclePostError`, case by case.
    init(_ failure: CirclePostFailure) {
        switch failure {
        case let .problem(p, retryAfter):
            self = .problem(Problem(p), retryAfterSeconds: retryAfter)
        case let .untrustedResponse(reason):
            self = .untrustedResponse(reason)
        case let .transport(failure):
            let transport: TransportError = switch failure {
            case let .network(message): .network(message)
            case let .responseTooLarge(limit): .responseTooLarge(limit: Int(clamping: limit))
            case .responseHeadersTooLarge: .responseHeadersTooLarge
            case let .invalidRequest(message): .invalidRequest(message)
            }
            self = .transport(transport)
        case let .inconsistentResponse(reason):
            self = .inconsistentResponse(reason)
        case let .invalidRequest(reason):
            self = .invalidRequest(reason)
        case let .circleIdConflict(pinned, received):
            if let pinned = try? CircleID(pinned), let received = try? CircleID(received) {
                self = .circleIDConflict(pinned: pinned, received: received)
            } else {
                self = .inconsistentResponse("CircleID conflict: \(pinned), \(received)")
            }
        }
    }

    /// The core client's error as this SDK names it.
    static func from(_ error: CoreClientError) -> CirclePostError {
        switch error {
        case let .CirclePost(_, failure, _): CirclePostError(failure)
        case let .InvalidInput(detail): .invalidRequest(detail)
        }
    }
}
