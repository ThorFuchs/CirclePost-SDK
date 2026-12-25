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
//
// Direct code pairing (CP-PC-001, SDK-D20) uses the same carrier. Its four
// messages (announce, C1, C2, C3) are opaque bytes as well; the hub tells
// them from envelopes with `codeMessageInfo` and keeps the code runs, which
// are not durable: a run lost with the process consumes its code (PC-4).
import CirclePost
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
    /// A code-pairing message for a code run on this device.
    case code(CodeEvent)
}

/// What a code-pairing message did on this device (CP-PC-001, SDK-D20).
public enum CodeEvent: Equatable, Sendable {
    /// Invitee: the typed code was waiting for this announce; C1 went out.
    case started(nameplate: String)
    /// Creator: the first C1 for a code was answered with C2.
    case answered(slotID: String)
    /// Invitee: right code; C3 went out. Show `sas` before consent (PC-15)
    /// and store the key under `formationID`.
    case joined(formationID: String, sas: String)
    /// Creator: the invitee proved the code. Show `sas` and let the person
    /// compare it with the other screen: `confirmCode` or `rejectCode`.
    case verified(slotID: String, sas: String)
    /// Wrong code. The creator side counts the slot's failed runs; after
    /// three, no code is offered until `continueCodePairing` (PC-5).
    case wrongCode(slotID: String?, failures: UInt32?)
}

public enum CodePairingError: Error, Equatable {
    /// Three runs for this slot failed: someone may have used a wrong or
    /// overheard code. Tell the person; only their explicit
    /// `continueCodePairing` allows another code (PC-5).
    case stoppedAfterFailures
}

/// A code the creator shows to one person.
public struct CodeOffer: Equatable, Sendable {
    /// `NNN-PPPP-PPPP`. Show it only on this device's screen.
    public let code: String
    public let slotID: String
    /// The code expires with its Q1 (PC-5).
    public let expiresAt: UInt64
    /// For `Rendezvous.tag(nameplate:)`.
    public let nameplate: String
}

/// One device's side of a formation. It passes envelopes between the core and a carrier.
public actor FormationHub {
    public let engine: CircleMls
    /// Most envelopes held for a later attempt.
    public static let maxDeferred = 64

    private let clock: @Sendable () -> UInt64
    private var outbound: @Sendable ([Data]) -> Void = { _ in }
    private var deferred: [Data] = []
    /// Most announces remembered for a code not typed yet.
    public static let maxAnnounces = 16

    /// Creator: live code offers by codeSessionID.
    private var offers: [String: FormationCodeOffer] = [:]
    /// Invitee: the typed code waiting for its announce.
    private var typed: (code: String, nameplate: String, key: AuthorizationPublicKey)?
    /// Invitee: running code entries by codeSessionID.
    private var entries: [String: (entry: FormationCodeEntry, key: AuthorizationPublicKey)] = [:]
    /// Invitee: the latest announce per nameplate, oldest first.
    private var announces: [(nameplate: String, message: Data)] = []

    /// `clock` must be close to the clock of the computer: the MLS engine
    /// checks the lifetime of a KeyPackage against that one.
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
        deliveryOrigin: String, ownLabel: String, otherLabels: [String], key: AuthorizationKey
    ) throws -> FormationStatus {
        try engine.formationCreate(
            deliveryOrigin: deliveryOrigin, ownLabel: ownLabel, otherLabels: otherLabels,
            authorizationKey: Self.public(key), now: clock())
    }

    /// Q1 for one open slot, to be shown to that person's device.
    /// A live code for the slot ends: the core retires its session (PC-13).
    public func pairingQR(formationID: String, slotID: String) throws -> String {
        let qr = try engine.formationPairingQr(formationId: formationID, slotId: slotID, now: clock())
        offers = offers.filter { (try? $0.value.slotId()) != slotID }
        return qr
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

    /// A new code for one open slot (CP-PC-001). The announce goes out on
    /// the carrier; show `code` to the person who joins. A new code for the
    /// same slot replaces the previous one.
    public func offerCode(formationID: String, slotID: String) throws -> CodeOffer {
        let offer: FormationCodeOffer
        do {
            offer = try engine.formationOfferCode(formationId: formationID, slotId: slotID, now: clock())
        } catch let CircleMlsError.NotPermitted(message) where message.contains("code pairing stopped for this slot") {
            throw CodePairingError.stoppedAfterFailures
        }
        let announce = try offer.announce()
        let info = try codeMessageInfo(message: announce)
        offers = offers.filter { (try? $0.value.slotId()) != slotID }
        offers[info.codeSessionId] = offer
        emit([announce])
        return CodeOffer(code: try offer.code(), slotID: slotID, expiresAt: try offer.expiresAt(), nameplate: info.nameplate ?? "")
    }

    /// Both screens show the same sas: the encrypted challenge goes out, and
    /// pairing continues as after `scanResponse`.
    @discardableResult
    public func confirmCode(slotID: String) throws -> FormationStatus {
        let (sid, offer) = try verifiedOffer(slotID: slotID)
        offers[sid] = nil
        let out = try engine.formationConfirmCode(offer: offer, now: clock())
        emit(out.outbound)
        return out.status
    }

    /// The sas differs: the run counts as failed. Returns the slot's failed runs.
    @discardableResult
    public func rejectCode(slotID: String) throws -> UInt32 {
        let (sid, offer) = try verifiedOffer(slotID: slotID)
        offers[sid] = nil
        return try engine.formationRejectCode(offer: offer)
    }

    /// The person explicitly continues code pairing after three failed runs.
    @discardableResult
    public func continueCodePairing(formationID: String, slotID: String) throws -> FormationStatus {
        try engine.formationContinueCodePairing(formationId: formationID, slotId: slotID)
    }

    private func verifiedOffer(slotID: String) throws -> (String, FormationCodeOffer) {
        guard let match = offers.first(where: { (try? $0.value.slotId()) == slotID }) else {
            throw CircleMlsError.NotPermitted(message: "no code run for this slot")
        }
        return (match.key, match.value)
    }

    // MARK: Invitee

    /// The person typed a code. Starts at once if its announce has arrived,
    /// otherwise when it arrives (`.code(.started)`). Returns whether C1 went out.
    /// The caller stores `key` under the FormationID of `.code(.joined)`.
    /// One entry at a time: an earlier typed code or run on this device ends.
    @discardableResult
    public func enterCode(_ code: String, key: AuthorizationKey) throws -> Bool {
        let nameplate = try codeNameplate(code: code)
        cancelCodeEntry()
        typed = (code, nameplate, Self.public(key))
        guard let announce = announces.last(where: { $0.nameplate == nameplate }) else { return false }
        try start(announce.message)
        return true
    }

    /// The person gave up on the typed code: nothing more is sent for it, and
    /// a late answer is `.notForThisDevice`.
    public func cancelCodeEntry() {
        typed = nil
        entries = [:]
    }

    private func start(_ announce: Data) throws {
        guard let pending = typed else { return }
        typed = nil
        let entry = try FormationCodeEntry(code: pending.code, announce: announce)
        let info = try codeMessageInfo(message: announce)
        entries[info.codeSessionId] = (entry, pending.key)
        emit([try entry.c1()])
    }

    /// The invitee scanned Q1; show `responseQr` to the creator's device.
    /// The caller stores `key` under `status.formationId` before anything else.
    public func scanInvitation(qrText: String, key: AuthorizationKey) throws -> InvitationScan {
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
        // Live codes are announced again; an invitee's C1 is sent again unchanged.
        let now = clock()
        emit(offers.values.filter { ((try? $0.expiresAt()) ?? 0) > now }.compactMap { try? $0.announce() })
        emit(entries.values.compactMap { try? $0.entry.c1() })
    }

    /// Hands one envelope or code message from the carrier to the core.
    @discardableResult
    public func receive(_ envelope: Data) -> EnvelopeDisposition {
        if let info = try? codeMessageInfo(message: envelope) { return code(envelope, info) }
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

    /// One code message. A message for no run on this device is
    /// `.notForThisDevice`, so a mesh forwards it like an envelope.
    private func code(_ message: Data, _ info: CodeMessageInfo) -> EnvelopeDisposition {
        let sid = info.codeSessionId
        do {
            switch info.kind {
            case .announce:
                let nameplate = info.nameplate ?? ""
                announces.removeAll { $0.nameplate == nameplate }
                if announces.count == Self.maxAnnounces { announces.removeFirst() }
                announces.append((nameplate, message))
                guard typed?.nameplate == nameplate else { return .notForThisDevice }
                try start(message)
                return .code(.started(nameplate: nameplate))
            case .one:
                guard let offer = offers[sid] else { return .notForThisDevice }
                guard let c2 = try offer.onC1(c1: message, now: clock()) else { return .duplicate }
                emit([c2])
                return .code(.answered(slotID: try offer.slotId()))
            case .two:
                guard let run = entries.removeValue(forKey: sid) else { return .notForThisDevice }
                switch try engine.formationCodeJoin(entry: run.entry, c2: message, authorizationKey: run.key, now: clock()) {
                case let .joined(c3, sas, status):
                    emit([c3])
                    return .code(.joined(formationID: status.formationId, sas: sas))
                case .wrongCode:
                    return .code(.wrongCode(slotID: nil, failures: nil))
                }
            case .three:
                guard let offer = offers[sid] else { return .notForThisDevice }
                let slotID = try offer.slotId()
                switch try engine.formationCodeCheck(offer: offer, c3: message, now: clock()) {
                case let .verified(sas):
                    return .code(.verified(slotID: slotID, sas: sas))
                case let .wrongCode(failures):
                    offers[sid] = nil
                    return .code(.wrongCode(slotID: slotID, failures: failures))
                }
            }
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

    static func `public`(_ key: AuthorizationKey) -> AuthorizationPublicKey {
        AuthorizationPublicKey(keyId: key.keyID.text, publicKey: key.privateKey.publicKey.rawRepresentation)
    }
}
