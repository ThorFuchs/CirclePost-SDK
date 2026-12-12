// The app's state on the main actor: the device (engine, hub, archive,
// keychain), the nearby carrier and the settings. Formation and activation
// run here; each open chat has its own ChatModel.
import CircleChatKit
import CircleMLS
import CircleSDK
import Foundation
import MultipeerConnectivity
import SwiftUI

@MainActor
final class AppModel: ObservableObject {
    @Published private(set) var records: [CircleRecord] = []
    @Published private(set) var statuses: [String: FormationStatus] = [:]
    @Published private(set) var activation: [String: String] = [:]
    @Published var error: String?
    @AppStorage("deliveryOrigin") var deliveryOrigin = "https://delivery.example:8443"
    @AppStorage("loopbackPort") var loopbackPort = 8787

    let carrier = NearbyCarrier()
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
            let port = UInt16(clamping: loopbackPort)
            let device = try ChatDevice(
                directory: directory, keys: KeychainAuthorizationKeyStore(service: "org.circle.demo.chat.authorization-key"),
                makeClient: { origin in
                    // Development: every request goes to the local provider on
                    // this Mac's loopback, signed for the pinned HTTPS origin.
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

    func pairingQR(_ record: CircleRecord, slotID: String) async -> String? {
        await run { device in try await device.hub.pairingQR(formationID: record.formationID, slotID: slotID) }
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

    // MARK: -

    private func received(_ envelope: Data, from peer: MCPeerID) async {
        guard let device else { return }
        let disposition = await device.hub.receive(envelope)
        if disposition == .notForThisDevice { carrier.forward(envelope, from: peer) }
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
        carrier.setTags(Set(((try? await device.formingIDs()) ?? []).map { Rendezvous.tag(formationID: $0) }))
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
