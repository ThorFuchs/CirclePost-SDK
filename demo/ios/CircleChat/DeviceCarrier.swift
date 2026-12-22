// The carrier of the formation envelopes (CP-FP-001 §5.3: direct from device
// to device, no file service, no CirclePost mailbox) over two links: nearby
// radio between Apple devices and the local network, which also reaches
// Android. Both links use the same random name, so a device reached over both
// gets each envelope once, over the nearby link (CarrierRoutes).
//
// Every envelope goes to every connected device; a device without the
// recipient key forwards it once to its other peers over either link, so a
// member that reaches only the creator still gets the readiness of the others.
import CircleChatKit
import Foundation

@MainActor
final class DeviceCarrier: ObservableObject {
    private enum Link { case nearby, lan }

    /// Names of the connected devices.
    @Published private(set) var connectedPeers: [String] = []
    /// Each received envelope and the device it came from.
    var onEnvelope: (Data, String) -> Void = { _, _ in }
    /// A device became reachable or changed its link: time to retransmit.
    var onConnected: () -> Void = {}

    private var nearby: NearbyCarrier?
    private var lan: LanCarrier?
    private var routes = CarrierRoutes<Link>(preferring: [.nearby, .lan])
    private var forwarded = EnvelopeMemory()

    init() {
        let name = LanFrame.randomName()
        #if DEBUG
        // UI tests check the local network alone.
        let lanOnly = ProcessInfo.processInfo.arguments.contains("-CircleChatLanOnly")
        #else
        let lanOnly = false
        #endif
        lan = LanCarrier(
            name: name,
            onEnvelope: { [weak self] envelope, peer in DispatchQueue.main.async { self?.onEnvelope(envelope, peer) } },
            onPeers: { [weak self] peers in DispatchQueue.main.async { self?.update(.lan, peers) } })
        if !lanOnly {
            let nearby = NearbyCarrier(name: name)
            nearby.onEnvelope = { [weak self] envelope, peer in MainActor.assumeIsolated { self?.onEnvelope(envelope, peer) } }
            nearby.onPeers = { [weak self] peers in MainActor.assumeIsolated { self?.update(.nearby, peers) } }
            self.nearby = nearby
        }
    }

    /// Announces and looks for exactly these attempts; stops when empty.
    func setTags(_ tags: Set<String>) {
        nearby?.setTags(tags)
        lan?.setTags(tags)
    }

    /// Sends envelopes to every connected device.
    func send(_ envelopes: [Data]) {
        for envelope in envelopes {
            _ = forwarded.insert(envelope)
            deliver(envelope, except: nil)
        }
    }

    /// Passes an envelope this device cannot open on to the other devices, once.
    func forward(_ envelope: Data, from peer: String) {
        guard forwarded.insert(envelope) else { return }
        deliver(envelope, except: peer)
    }

    private func deliver(_ envelope: Data, except source: String?) {
        for (link, names) in routes.targets(except: source) {
            switch link {
            case .nearby: nearby?.send(envelope, to: names)
            case .lan: lan?.send(envelope, to: names)
            }
        }
    }

    private func update(_ link: Link, _ peers: Set<String>) {
        let retransmit = routes.update(link, peers: peers)
        connectedPeers = routes.devices.sorted()
        if retransmit { onConnected() }
    }
}
