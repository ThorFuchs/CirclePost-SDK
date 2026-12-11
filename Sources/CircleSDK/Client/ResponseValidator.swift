import Foundation

/// Errors surfaced by `CDAClient`. Only `.problem` is a trusted CDA answer;
/// every other case is untrusted and, for a mutating operation, leaves the
/// provider-side outcome unknown (stop and reconcile, CDA-0001 G.4).
public enum CDAError: Error, Equatable, Sendable {
    /// A conforming CDA Problem Details response from the pinned origin.
    case problem(Problem, retryAfterSeconds: UInt64?)
    /// The response does not satisfy the CDA wire contract (intermediary,
    /// redirect, cache artifact, unknown status/code or invalid body).
    case untrustedResponse(String)
    /// The request could not complete; no response was interpreted.
    case transport(TransportError)
    /// A success response contradicts the request it answers.
    case inconsistentResponse(String)
    /// The request violates a CDA client-side bound and was not sent.
    case invalidRequest(String)
    /// A formation response carries a CircleID different from the one pinned
    /// for this formation: a sticky safety conflict, handled like
    /// `409 cda.circle_conflict` (CDA-FP-001 §6.4, erratum E04 §1.3).
    case circleIDConflict(pinned: CircleID, received: CircleID)

    /// Whether the provider may or may not have applied a mutating request.
    public var outcomeUnknown: Bool {
        switch self {
        case .problem, .invalidRequest, .circleIDConflict: false
        case .untrustedResponse, .transport, .inconsistentResponse: true
        }
    }
}

/// A response that passed the operation's wire contract.
public struct ValidatedResponse: Sendable, Equatable {
    public let status: Int
    /// Parsed JSON body, or `nil` for a bodyless success.
    public let body: JSONValue?
}

/// Applies the CDA response contract of one operation (CDA-0001 §8, G.2, G.4;
/// CDA-AP-001 §14) to a raw HTTP response.
public enum ResponseValidator {
    public static let challenge = "CDA-Signature realm=\"cda-v1\""

    /// Byte bound for the operation's response bodies.
    public static func responseLimit(for operation: CDAOperation) -> Int {
        operation.operationID == "fetchMessages" ? WireContract.maxPageResponseBytes : WireContract.maxOtherResponseBytes
    }

    /// Returns the validated success, or throws `CDAError.problem` for a
    /// conforming problem and `CDAError.untrustedResponse` otherwise.
    public static func validate(_ response: HTTPResponse, for operation: CDAOperation) throws -> ValidatedResponse {
        let contract = operation.contract
        func untrusted(_ reason: String) -> CDAError {
            .untrustedResponse("\(contract.id) \(response.status): \(reason)")
        }

        guard let expected = contract.responses[response.status] else {
            if (300...399).contains(response.status) { throw untrusted("redirect refused") }
            throw untrusted("status not in contract")
        }
        guard let cacheControl = response.header("cache-control"),
              cacheControl.trimmingCharacters(in: .whitespaces).lowercased() == "no-store"
        else { throw untrusted("missing or invalid Cache-Control") }
        if response.header("content-encoding") != nil { throw untrusted("content coding") }
        if response.body.count > responseLimit(for: operation) { throw untrusted("body exceeds bound") }

        let challenge = response.header("www-authenticate")
        if response.status == 401 {
            guard let challenge, isExpectedChallenge(challenge) else { throw untrusted("invalid challenge") }
        } else if challenge != nil {
            throw untrusted("unexpected challenge")
        }

        guard let media = expected.media else {
            guard response.body.isEmpty else { throw untrusted("body on bodyless status") }
            return ValidatedResponse(status: response.status, body: nil)
        }
        guard let contentType = response.header("content-type"),
              contentType.trimmingCharacters(in: .whitespaces).lowercased() == media
        else { throw untrusted("content type") }

        let json: JSONValue
        do {
            json = try StrictJSON.parse(response.body)
        } catch {
            throw untrusted("invalid JSON")
        }

        if expected.schema == "Problem" || expected.schema == "CursorExpiredProblem" {
            let problem: Problem
            do {
                problem = try Problem(json: json)
            } catch {
                throw untrusted("invalid Problem")
            }
            guard problem.status == response.status else { throw untrusted("Problem status mismatch") }
            guard expected.codes.contains(problem.code) else { throw untrusted("code \(problem.code) not allowed") }
            let retryAfter = try retryAfter(response, untrusted: untrusted)
            throw CDAError.problem(problem, retryAfterSeconds: retryAfter)
        }
        return ValidatedResponse(status: response.status, body: json)
    }

    static func isExpectedChallenge(_ value: String) -> Bool {
        // Scheme token is case-insensitive; the realm parameter is fixed.
        let prefix = "cda-signature "
        guard value.lowercased().hasPrefix(prefix) else { return false }
        return value.dropFirst(prefix.count) == "realm=\"cda-v1\""
    }

    /// 429 requires a positive canonical decimal Retry-After; 503 may carry one.
    static func retryAfter(_ response: HTTPResponse, untrusted: (String) -> CDAError) throws -> UInt64? {
        let raw = response.header("retry-after")
        switch response.status {
        case 429:
            guard let raw, let v = try? CanonicalDecimal.parse(raw), v > 0 else { throw untrusted("Retry-After") }
            return v
        case 503:
            guard let raw else { return nil }
            guard let v = try? CanonicalDecimal.parse(raw), v > 0 else { throw untrusted("Retry-After") }
            return v
        default:
            return nil
        }
    }
}
