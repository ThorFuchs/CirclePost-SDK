// The app's state on the main actor: the device (engine, hub, archive,
// keychain), the carrier and the settings. Formation and activation
// run here; each open chat has its own ChatModel.
import CircleChatKit
import CirclePost
import Foundation
import SwiftUI

@MainActor
final class AppModel: ObservableObject {
    @Published private(set) var records: [CircleRecord] = []
    @Published private(set) var statuses: [String: FormationStatus] = [:]
    @Published private(set) var activation: [String: String] = [:]
    /// Creator: running code pairings by slot. In memory only (CP-PC-001 PC-3).
    @Published private(set) var codeOffers: [String: CodeOfferState] = [:]
    /// Invitee: the typed code's run.
    @Published private(set) var codeEntry: CodeEntryState?
    /// Invitee: the four digits by FormationID until the consent (PC-9, PC-15).
    @Published private(set) var sas: [String: String] = [:]
    @Published var error: String?
    @AppStorage("deliveryOrigin") var deliveryOrigin = "https://delivery.example:8443"
    /// The provider runs on this Mac (simulator) and answers over plain HTTP.
    /// Off on a real iPhone: the requests go to the origin over HTTPS.
    @AppStorage("usesLoopback") var usesLoopback = true
    @AppStorage("loopbackPort") var loopbackPort = 8787

    let carrier = DeviceCarrier()
    private(set) var device: ChatDevice?
    private var activationTasks: [String: Task<Void, Never>] = [:]

    func start() async {
        guard device == nil else { return }
        do {
            let directory = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
                .appendingPathComponent("CircleChat", isDirectory: true)
            #if DEBUG
            // UI tests start from an empty device (keys of old Circles stay
            // in the keychain unused).
            if ProcessInfo.processInfo.arguments.contains("-CircleChatReset") {
                try? FileManager.default.removeItem(at: directory)
            }
            #endif
            let port = usesLoopback ? UInt16(clamping: loopbackPort) : nil
            let device = try ChatDevice(
                directory: directory, keys: KeychainAuthorizationKeyStore(service: "org.circle.demo.chat.authorization-key"),
                makeClient: { origin in
                    guard let port else { return CirclePostClient(origin: try DeliveryOrigin(origin)) }
                    // Every request goes to the local provider on this Mac's
                    // loopback, signed for the pinned HTTPS origin.
                    guard let transport = URLSessionTransport(loopbackPort: port) else { throw URLError(.badURL) }
                    return CirclePostClient(origin: try DeliveryOrigin(origin), transport: transport)
                })
            self.device = device
            let carrier = carrier
            await device.hub.connect { envelopes in
                DispatchQueue.main.async { carrier.send(envelopes) }
            }
            carrier.onEnvelope = { [weak self] envelope, peer in
                Task { await self?.received(envelope, from: peer) }
            }
            carrier.onConnected = { [weak self] in
                Task { await self?.retransmit() }
            }
            await reload()
        } catch {
            self.error = describe(error)
        }
    }

    // MARK: Formation

    func createCircle(ownLabel: String, otherLabels: [String]) async -> CircleRecord? {
        await run { device in
            try await device.createCircle(ownLabel: ownLabel, otherLabels: otherLabels, deliveryOrigin: self.deliveryOrigin)
        }
    }

    /// Q1 for one slot. A code shown for it ends.
    func pairingQR(_ record: CircleRecord, slotID: String) async -> String? {
        let qr = await run { device in try await device.hub.pairingQR(formationID: record.formationID, slotID: slotID) }
        if qr != nil { codeOffers[slotID] = nil }
        return qr
    }

    func scanResponse(_ record: CircleRecord, qrText: String) async {
        _ = await run { device in try await device.hub.scanResponse(formationID: record.formationID, qrText: qrText) }
    }

    func scanInvitation(_ qrText: String) async -> (CircleRecord, String)? {
        await run { device in try await device.scanInvitation(qrText) }
    }

    func consent(_ record: CircleRecord) async {
        _ = await run { device in try await device.hub.consent(formationID: record.formationID) }
    }

    func finalize(_ record: CircleRecord) async {
        _ = await run { device in try await device.hub.finalize(formationID: record.formationID) }
    }

    func cancel(_ record: CircleRecord) async {
        _ = await run { device in try await device.stop(record.formationID) }
    }

    func chat(_ record: CircleRecord) async -> CircleChat? {
        await run { device in try await device.chat(record.formationID) }
    }

    func markClosed(_ record: CircleRecord) async {
        _ = await run { device in try await device.markClosed(record.formationID) }
    }

    // MARK: Code pairing (CP-PC-001)

    /// Creator: a new code for one slot; the previous one ends.
    func offerCode(_ record: CircleRecord, slotID: String) async {
        guard let device else { return }
        do {
            codeOffers[slotID] = .shown(try await device.hub.offerCode(formationID: record.formationID, slotID: slotID))
        } catch CodePairingError.stoppedAfterFailures {
            codeOffers[slotID] = .stopped
        } catch {
            self.error = describe(error)
        }
        await reload()
    }

    /// Creator: both screens show the same four digits.
    func confirmCode(slotID: String) async -> Bool {
        let status = await run { device in try await device.hub.confirmCode(slotID: slotID) }
        codeOffers[slotID] = nil
        return status != nil
    }

    /// Creator: the digits differ; the code is used up.
    func rejectCode(slotID: String) async {
        let failures = await run { device in try await device.hub.rejectCode(slotID: slotID) }
        codeOffers[slotID] = failures.map(Self.failed)
    }

    /// Creator: the person goes on after three failed runs (PC-5).
    func continueCodePairing(_ record: CircleRecord, slotID: String) async {
        let status = await run { device in try await device.hub.continueCodePairing(formationID: record.formationID, slotID: slotID) }
        if status != nil { await offerCode(record, slotID: slotID) }
    }

    /// Invitee: runs the typed code. False when it is not a code at all.
    func enterCode(_ code: String) async -> Bool {
        guard let device else { return false }
        do {
            let nameplate = try codeNameplate(code: code)
            // Set first: events of this run may arrive before enterCode returns.
            codeEntry = .searching(nameplate: nameplate)
            if try await device.enterCode(code), codeEntry == .searching(nameplate: nameplate) {
                codeEntry = .checking(nameplate: nameplate)
            }
            await reload()
            return true
        } catch {
            codeEntry = nil
            self.error = "Das ist kein gültiger Code. Er hat die Form NNN-PPPP-PPPP."
            return false
        }
    }

    /// Invitee: gives up on the typed code, or leaves the finished run's screen.
    func cancelCodeEntry() async {
        if codeEntry?.nameplate != nil { await device?.cancelCodeEntry() }
        codeEntry = nil
        await reload()
    }

    /// Invitee: this attempt was paired by code. Only the fact is stored,
    /// never the code or the digits.
    func pairedByCode(_ record: CircleRecord) -> Bool {
        UserDefaults.standard.bool(forKey: Self.codeMarker(record.formationID))
    }

    private static func codeMarker(_ formationID: String) -> String { "codePaired." + formationID }

    private static func failed(_ failures: UInt32) -> CodeOfferState {
        failures >= 3 ? .stopped : .failed(failures: failures)
    }

    private func received(code event: CodeEvent, on device: ChatDevice) async {
        switch event {
        case let .started(nameplate):
            codeEntry = .checking(nameplate: nameplate)
        case let .answered(slotID):
            if case let .shown(offer) = codeOffers[slotID] { codeOffers[slotID] = .answered(offer) }
        case let .joined(formationID, digits):
            do {
                // Before the record exists: a restart must not lose that the
                // digits still have to be compared.
                UserDefaults.standard.set(true, forKey: Self.codeMarker(formationID))
                try await device.codeJoined(formationID)
                sas[formationID] = digits
                codeEntry = .joined(formationID: formationID)
            } catch {
                codeEntry = .failed(describe(error))
            }
        case let .verified(slotID, digits):
            codeOffers[slotID] = .verified(sas: digits)
        case let .wrongCode(slotID, failures):
            if let slotID { codeOffers[slotID] = Self.failed(failures ?? 0) } else { codeEntry = .wrongCode }
        }
    }

    // MARK: -

    private func received(_ envelope: Data, from peer: String) async {
        guard let device else { return }
        let disposition = await device.hub.receive(envelope)
        switch disposition {
        case .notForThisDevice: carrier.forward(envelope, from: peer)
        case let .code(event): await received(code: event, on: device)
        case let .rejected(reason):
            // The core refused the creator's answer: this run is over.
            if (try? codeMessageInfo(message: envelope))?.kind == .two, codeEntry?.nameplate != nil { codeEntry = .failed(reason) }
        default: break
        }
        await reload()
    }

    private func retransmit() async {
        guard let device else { return }
        await device.hub.retransmit(formationIDs: (try? await device.formingIDs()) ?? [])
    }

    /// Reads records and statuses, updates the carrier's attempts and starts
    /// activation where readiness is complete.
    func reload() async {
        guard let device else { return }
        var statuses: [String: FormationStatus] = [:]
        let current = (try? await device.records()) ?? []
        for record in current where !record.activated || self.statuses[record.formationID]?.stage != .activated {
            if let status = try? await device.status(record.formationID) { statuses[record.formationID] = status }
        }
        self.statuses.merge(statuses) { $1 }
        records = ((try? await device.records()) ?? records).sorted { $0.createdAt > $1.createdAt }
        for (id, status) in statuses where status.stopped != nil || status.stage.isPastConsent {
            sas[id] = nil
            UserDefaults.standard.removeObject(forKey: Self.codeMarker(id))
        }
        let forming = ((try? await device.formingIDs()) ?? []).map { Rendezvous.tag(formationID: $0) }
        // Before a code run the invitee knows only the code's nameplate.
        let codes = (codeOffers.values.map(\.nameplate) + [codeEntry?.nameplate]).compactMap { $0 }.map { Rendezvous.tag(nameplate: $0) }
        carrier.setTags(Set(forming + codes))
        for (id, status) in statuses where status.stage == .readinessComplete && activationTasks[id] == nil {
            startActivation(id)
        }
    }

    private func startActivation(_ formationID: String) {
        guard let device else { return }
        activation[formationID] = "Anbieter wird bestätigt …"
        activationTasks[formationID] = Task { [weak self] in
            do {
                let result = try await device.activateUntilSettled(formationID)
                switch result {
                case .activated: self?.activation[formationID] = nil
                case let .stopped(reason): self?.activation[formationID] = "Gestoppt: \(reason)"
                case let .waiting(reason, _): self?.activation[formationID] = "Wartet: \(reason)"
                }
            } catch {
                self?.activation[formationID] = "Fehler: \(self?.describe(error) ?? "")"
            }
            self?.activationTasks[formationID] = nil
            await self?.reload()
        }
    }

    private func run<T>(_ body: (ChatDevice) async throws -> T) async -> T? {
        guard let device else { return nil }
        do {
            let value = try await body(device)
            await reload()
            return value
        } catch {
            self.error = describe(error)
            await reload()
            return nil
        }
    }

    func describe(_ error: Error) -> String {
        switch error {
        case let CircleMlsError.InvalidInput(m): "Ungültig: \(m)"
        case let CircleMlsError.NotPermitted(m): "Nicht erlaubt: \(m)"
        case let CircleMlsError.Formation(m): "Formation: \(m)"
        default: String(describing: error)
        }
    }
}
