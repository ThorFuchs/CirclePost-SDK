// The nearby link of the device carrier (DeviceCarrier) for formation envelopes (CP-FP-001 §5.3: a direct
// device-to-device carrier, no file service, no CirclePost mailbox).
//
// MultipeerConnectivity with encryption required. A device announces and
// looks for peers only while it has a formation in progress, under the
// rendezvous tags of those attempts (Rendezvous.tag). It exists only on
// Apple's platforms; LanCarrier also reaches Android. The link never reads,
// changes or stores an envelope: the core admits or refuses it.
import CircleChatKit
import Foundation
import MultipeerConnectivity

final class NearbyCarrier: NSObject {
    static let serviceType = "circle-chat"
    /// Frame type of an envelope frame (one envelope per MPC message).
    private static let envelopeFrame: UInt8 = 1

    /// Called on the main queue with each received envelope and its peer's name.
    var onEnvelope: (Data, String) -> Void = { _, _ in }
    /// Called on the main queue with the names of all connected peers.
    var onPeers: (Set<String>) -> Void = { _ in }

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

    /// `name` is random (LanFrame.randomName): never the person's label.
    init(name: String) {
        me = MCPeerID(displayName: name)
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

    /// Sends one envelope to these connected peers.
    func send(_ envelope: Data, to names: Set<String>) {
        let peers = session.connectedPeers.filter { names.contains($0.displayName) }
        guard !peers.isEmpty else { return }
        var frame = Data([Self.envelopeFrame])
        frame.append(envelope)
        try? session.send(frame, toPeers: peers, with: .reliable)
    }

    private func publishPeers() {
        let names = Set(session.connectedPeers.map(\.displayName))
        DispatchQueue.main.async { self.onPeers(names) }
    }
}

extension NearbyCarrier: MCSessionDelegate {
    func session(_ session: MCSession, peer peerID: MCPeerID, didChange state: MCSessionState) {
        publishPeers()
    }

    func session(_ session: MCSession, didReceive data: Data, fromPeer peerID: MCPeerID) {
        guard data.first == Self.envelopeFrame, data.count > 1 else { return }
        let envelope = Data(data.dropFirst())
        DispatchQueue.main.async { self.onEnvelope(envelope, peerID.displayName) }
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
