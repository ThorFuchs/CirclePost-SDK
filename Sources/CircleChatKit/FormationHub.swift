// One device's formation side (CP-FP-001 §3, §5) for a chat app: it calls
// the circlepost-mls core for every step and hands each protected envelope the
// core produces to a carrier, and every envelope a carrier brings back to the
// core. The core decides everything: admission, order, replay, deadlines.
//
// The carrier only moves opaque circlepost-oob-v1 bytes. It may deliver an envelope
// to every device it reaches: a device without the recipient key reports
// `.notForThisDevice` and nothing changes. An envelope that arrives before
// its prerequisites (`(deferred)` from the core) is held here, bounded, and
// offered again after the next accepted one; the sender can also re-present
// it (`retransmit`).
import CircleMLS
import CircleSDK
import Foundation

/// What the core made of one received envelope.
public enum EnvelopeDisposition: Equatable, Sendable {
    case accepted
    /// The exact envelope was admitted before; any cached response went out again.
    case duplicate
    /// Same envelope ID, different bytes: the core halted this attempt.
    case conflict
    /// No formation on this device holds the recipient key.
    case notForThisDevice
    /// It came before its prerequisites; held and offered again later.
    case deferred
    /// The core refused it (invalid, expired, unauthorized or terminal).
    case rejected(String)
}

public actor FormationHub {
    public let engine: CircleMls
    /// Most envelopes held for a later attempt.
    public static let maxDeferred = 64

    private let clock: @Sendable () -> UInt64
    private var outbound: @Sendable ([Data]) -> Void = { _ in }
    private var deferred: [Data] = []

    public init(engine: CircleMls, clock: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) }) {
        self.engine = engine
        self.clock = clock
    }

    /// Where the core's outbound envelopes go (the carrier).
    public func connect(outbound: @escaping @Sendable ([Data]) -> Void) {
        self.outbound = outbound
    }

    private func emit(_ envelopes: [Data]) {
        if !envelopes.isEmpty { outbound(envelopes) }
    }

    // MARK: Creator

    /// Starts a formation for the intended roster (own label first). The
    /// caller stores `key` under the returned FormationID before anything else.
    public func create(
        deliveryOrigin: String, ownLabel: String, otherLabels: [String], key: CircleSDK.AuthorizationKey
    ) throws -> FormationStatus {
        try engine.formationCreate(
            deliveryOrigin: deliveryOrigin, ownLabel: ownLabel, otherLabels: otherLabels,
            authorizationKey: Self.public(key), now: clock())
    }

    /// Q1 for one open slot, to be shown to that person's device.
    public func pairingQR(formationID: String, slotID: String) throws -> String {
        try engine.formationPairingQr(formationId: formationID, slotId: slotID, now: clock())
    }

    /// The creator scanned the invitee's Q2: the encrypted challenge goes out.
    @discardableResult
    public func scanResponse(formationID: String, qrText: String) throws -> FormationStatus {
        let out = try engine.formationScanResponse(formationId: formationID, qrText: qrText, now: clock())
        emit(out.outbound)
        return out.status
    }

    /// Once every slot is bound: starts finalization (KeyPackages, Welcome,
    /// readiness) over the carrier.
    @discardableResult
    public func finalize(formationID: String) throws -> FormationStatus {
        let out = try engine.formationFinalize(formationId: formationID, now: clock())
        emit(out.outbound)
        return out.status
    }

    // MARK: Invitee

    /// The invitee scanned Q1; show `responseQr` to the creator's device.
    /// The caller stores `key` under `status.formationId` before anything else.
    public func scanInvitation(qrText: String, key: CircleSDK.AuthorizationKey) throws -> InvitationScan {
        try engine.formationScanInvitation(qrText: qrText, authorizationKey: Self.public(key), now: clock())
    }

    /// The person agreed to join after the verified challenge exchange.
    @discardableResult
    public func consent(formationID: String) throws -> FormationStatus {
        let out = try engine.formationConsent(formationId: formationID, now: clock())
        emit(out.outbound)
        return out.status
    }

    // MARK: Both

    public func status(formationID: String) throws -> FormationStatus {
        try engine.formationStatus(formationId: formationID)
    }

    /// The person cancels: a bound attempt stops with signed advisory stops
    /// to the bound counterparts; before the own binding the stop is local.
    @discardableResult
    public func stop(formationID: String, reason: String) throws -> FormationStatus {
        do {
            let out = try engine.formationAbort(formationId: formationID, reason: reason, providerAbort: false, now: clock())
            emit(out.outbound)
            return out.status
        } catch CircleMlsError.NotPermitted {
            return try engine.formationStop(formationId: formationID, reason: reason)
        }
    }

    /// Erases a stopped attempt's formation keys and unfinished MLS state.
    @discardableResult
    public func discard(formationID: String) throws -> FormationStatus {
        try engine.formationDiscard(formationId: formationID)
    }

    /// Re-presents the exact prepared envelopes the core still may send, for
    /// a peer that just (re)connected.
    public func retransmit(formationIDs: [String]) {
        for id in formationIDs {
            if let envelopes = try? engine.formationRetransmit(formationId: id, now: clock()) {
                emit(envelopes)
            }
        }
    }

    /// Hands one envelope from the carrier to the core.
    @discardableResult
    public func receive(_ envelope: Data) -> EnvelopeDisposition {
        let disposition = admit(envelope)
        if disposition == .accepted { retryDeferred() }
        return disposition
    }

    public var deferredCount: Int { deferred.count }

    private func admit(_ envelope: Data) -> EnvelopeDisposition {
        do {
            let out = try engine.formationReceive(envelope: envelope, now: clock())
            emit(out.outbound)
            switch out.disposition {
            case .accepted: return .accepted
            case .duplicate: return .duplicate
            case .conflict: return .conflict
            }
        } catch let CircleMlsError.InvalidInput(message) where message.contains("no local formation key") {
            return .notForThisDevice
        } catch let CircleMlsError.NotPermitted(message) where message.contains("(deferred)") {
            if !deferred.contains(envelope) {
                if deferred.count == Self.maxDeferred { deferred.removeFirst() }
                deferred.append(envelope)
            }
            return .deferred
        } catch {
            return .rejected(String(describing: error))
        }
    }

    /// Offers held envelopes again until none makes progress.
    private func retryDeferred() {
        var progress = true
        while progress, !deferred.isEmpty {
            progress = false
            let held = deferred
            deferred = []
            for envelope in held {
                switch admit(envelope) {
                case .accepted: progress = true
                case .deferred: break // admit() held it again
                default: break // settled one way or another
                }
            }
        }
    }

    static func `public`(_ key: CircleSDK.AuthorizationKey) -> CircleMLS.AuthorizationKey {
        CircleMLS.AuthorizationKey(keyId: key.keyID.text, publicKey: key.privateKey.publicKey.rawRepresentation)
    }
}
