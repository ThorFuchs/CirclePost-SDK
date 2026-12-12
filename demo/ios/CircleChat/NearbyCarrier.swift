// The nearby carrier of the formation envelopes (CP-FP-001 §5.3: a direct
// device-to-device carrier, no file service, no CirclePost mailbox).
//
// MultipeerConnectivity with encryption required. A device announces and
// looks for peers only while it has a formation in progress, under the
// rendezvous tags of those attempts (Rendezvous.tag). Every envelope goes to
// every connected peer; a peer without the recipient key forwards it once to
// its other peers, so a member that reaches only the creator still gets the
// readiness of the others. The carrier never reads, changes or stores an
// envelope: the core admits or refuses it.
import CircleChatKit
import Foundation
import MultipeerConnectivity

final class NearbyCarrier: NSObject, ObservableObject {
    static let serviceType = "circle-chat"
    /// Frame type of an envelope frame (one envelope per MPC message).
    private static let envelopeFrame: UInt8 = 1

    @Published private(set) var connectedPeers: [String] = []
    /// Called on the main queue with each received envelope and its peer.
    var onEnvelope: (Data, MCPeerID) -> Void = { _, _ in }
    /// Called on the main queue when a peer connected (time to retransmit).
    var onConnected: () -> Void = {}

    private let me: MCPeerID
    private let session: MCSession
    private var advertiser: MCNearbyServiceAdvertiser?
    private var browser: MCNearbyServiceBrowser?
    private let lock = NSLock()
    private var _tags: Set<String> = []
    private var tags: Set<String> {
        get { lock.withLock { _tags } }
        set { lock.withLock { _tags = newValue } }
    }
    private var forwarded = EnvelopeMemory()

    override init() {
        // A random peer name: never the person's label.
        me = MCPeerID(displayName: "cc-" + UUID().uuidString.prefix(8).lowercased())
        session = MCSession(peer: me, securityIdentity: nil, encryptionPreference: .required)
        super.init()
        session.delegate = self
    }

    /// Announces and browses for exactly these attempts; stops when empty.
    func setTags(_ new: Set<String>) {
        guard new != tags else { return }
        tags = new
        advertiser?.stopAdvertisingPeer()
        browser?.stopBrowsingForPeers()
        advertiser = nil
        browser = nil
        guard !tags.isEmpty else {
            session.disconnect()
            return
        }
        let advertiser = MCNearbyServiceAdvertiser(peer: me, discoveryInfo: ["t": Rendezvous.announce(tags)], serviceType: Self.serviceType)
        advertiser.delegate = self
        advertiser.startAdvertisingPeer()
        self.advertiser = advertiser
        let browser = MCNearbyServiceBrowser(peer: me, serviceType: Self.serviceType)
        browser.delegate = self
        browser.startBrowsingForPeers()
        self.browser = browser
    }

    /// Sends envelopes to every connected peer.
    func send(_ envelopes: [Data]) {
        for envelope in envelopes {
            _ = forwarded.insert(envelope)
            deliver(envelope, to: session.connectedPeers)
        }
    }

    /// Passes an envelope this device cannot open on to the other peers, once.
    func forward(_ envelope: Data, from peer: MCPeerID) {
        guard forwarded.insert(envelope) else { return }
        deliver(envelope, to: session.connectedPeers.filter { $0 != peer })
    }

    private func deliver(_ envelope: Data, to peers: [MCPeerID]) {
        guard !peers.isEmpty else { return }
        var frame = Data([Self.envelopeFrame])
        frame.append(envelope)
        try? session.send(frame, toPeers: peers, with: .reliable)
    }

    private func publishPeers() {
        let names = session.connectedPeers.map(\.displayName).sorted()
        DispatchQueue.main.async { self.connectedPeers = names }
    }
}

extension NearbyCarrier: MCSessionDelegate {
    func session(_ session: MCSession, peer peerID: MCPeerID, didChange state: MCSessionState) {
        publishPeers()
        if state == .connected { DispatchQueue.main.async { self.onConnected() } }
    }

    func session(_ session: MCSession, didReceive data: Data, fromPeer peerID: MCPeerID) {
        guard data.first == Self.envelopeFrame, data.count > 1 else { return }
        let envelope = Data(data.dropFirst())
        DispatchQueue.main.async { self.onEnvelope(envelope, peerID) }
    }

    func session(_ session: MCSession, didReceive stream: InputStream, withName streamName: String, fromPeer peerID: MCPeerID) {}
    func session(_ session: MCSession, didStartReceivingResourceWithName resourceName: String, fromPeer peerID: MCPeerID, with progress: Progress) {}
    func session(_ session: MCSession, didFinishReceivingResourceWithName resourceName: String, fromPeer peerID: MCPeerID, at localURL: URL?, withError error: Error?) {}
}

extension NearbyCarrier: MCNearbyServiceBrowserDelegate {
    func browser(_ browser: MCNearbyServiceBrowser, foundPeer peerID: MCPeerID, withDiscoveryInfo info: [String: String]?) {
        // Same attempt, not yet connected, and only one side invites.
        guard let announced = info?["t"], Rendezvous.matches(announced, tags),
              !session.connectedPeers.contains(peerID), me.displayName < peerID.displayName,
              let tag = tags.first(where: { Rendezvous.matches(announced, [$0]) })
        else { return }
        browser.invitePeer(peerID, to: session, withContext: Data(tag.utf8), timeout: 20)
    }

    func browser(_ browser: MCNearbyServiceBrowser, lostPeer peerID: MCPeerID) {}
}

extension NearbyCarrier: MCNearbyServiceAdvertiserDelegate {
    func advertiser(_ advertiser: MCNearbyServiceAdvertiser, didReceiveInvitationFromPeer peerID: MCPeerID,
                    withContext context: Data?, invitationHandler: @escaping (Bool, MCSession?) -> Void) {
        let tag = context.map { String(decoding: $0, as: UTF8.self) } ?? ""
        let accept = tags.contains(tag)
        invitationHandler(accept, accept ? session : nil)
    }
}
