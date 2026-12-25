// The carrier of formation envelopes between devices on the same local
// network (CP-FP-001 §5.3: direct, no file service, no CirclePost mailbox).
// It connects iPhone and Android; MultipeerConnectivity exists only on
// Apple's platforms.
//
// Discovery is DNS-SD: a device registers and looks for `_circle-lan._tcp`
// only while it has a formation in progress. Its instance name is random and
// its TXT entry `t` holds the rendezvous tags of those attempts. Of two
// devices the one with the smaller name connects. `LanFrame` has the format.
//
// The connection itself is not encrypted: an envelope's content is, but
// somebody in the same network can see that two devices take part in one
// attempt, and the routing members of the envelopes. The carrier never reads,
// changes or stores an envelope: the core admits or refuses it.
#if canImport(Network)
import Foundation
import Network

/// One found instance of the service.
struct LanService: Sendable {
    let instance: String
    let endpoint: NWEndpoint
    let announced: String
}

/// DNS-SD. All calls and `found` run on the carrier's queue.
protocol LanDiscovery: AnyObject {
    /// Announces the running listener, also again with new tags. `found`
    /// gets the complete current list whenever it changes.
    func start(name: String, listener: NWListener, announced: String, queue: DispatchQueue, found: @escaping @Sendable ([LanService]) -> Void)
    func stop()
}

/// Thread-safe. The callbacks run on the carrier's queue.
public final class LanCarrier: @unchecked Sendable {
    public let name: String

    private let queue = DispatchQueue(label: "org.circlepost.chat.lan")
    private let discovery: any LanDiscovery
    private let loopbackOnly: Bool
    private let onEnvelope: @Sendable (Data, String) -> Void
    private let onPeers: @Sendable (Set<String>) -> Void

    // On the queue.
    private var tags: Set<String> = []
    private var listener: NWListener?
    /// Every open connection, also before its hello.
    private var links: [ObjectIdentifier: Link] = [:]
    private var peers: [String: Link] = [:]
    /// Peers this device dials, by name, as last found. An old entry of the
    /// same device may linger, so each attempt takes the next one.
    private var services: [String: [LanService]] = [:]
    /// Pause before the next attempt, by name. An entry means that a
    /// connection or its retry is under way.
    private var dialing: [String: TimeInterval] = [:]

    static let maxConnections = 16
    private static let maxQueued = 256
    private static let timeout: TimeInterval = 10
    private static let retry: TimeInterval = 0.5
    private static let maxRetry: TimeInterval = 15

    /// `onEnvelope` gets each received envelope with the name of its peer,
    /// `onPeers` the names of all connected peers whenever they change.
    public convenience init(
        name: String = LanFrame.randomName(), onEnvelope: @escaping @Sendable (Data, String) -> Void,
        onPeers: @escaping @Sendable (Set<String>) -> Void
    ) {
        self.init(name: name, discovery: BonjourDiscovery(), loopbackOnly: false, onEnvelope: onEnvelope, onPeers: onPeers)
    }

    init(name: String, discovery: any LanDiscovery, loopbackOnly: Bool, onEnvelope: @escaping @Sendable (Data, String) -> Void,
         onPeers: @escaping @Sendable (Set<String>) -> Void) {
        precondition(LanFrame.isName(name))
        self.name = name
        self.discovery = discovery
        self.loopbackOnly = loopbackOnly
        self.onEnvelope = onEnvelope
        self.onPeers = onPeers
    }

    /// Announces and looks for exactly these attempts; an empty set stops everything.
    public func setTags(_ new: Set<String>) {
        queue.async { [self] in
            guard new != tags else { return }
            tags = new
            if tags.isEmpty {
                stopListening()
                links.values.forEach(close)
            } else if listener == nil {
                listen()
            } else {
                discover()
            }
        }
    }

    /// Sends one envelope to these connected peers.
    public func send(_ envelope: Data, to names: Set<String>) {
        queue.async { [self] in
            let frame = LanFrame.envelope(envelope).encoded()
            for name in names { if let link = peers[name] { write(frame, to: link) } }
        }
    }

    /// Tests: any octets to one peer.
    func sendRaw(_ octets: Data, to name: String) {
        queue.async { [self] in if let link = peers[name] { write(octets, to: link) } }
    }

    // MARK: Discovery

    private func parameters() -> NWParameters {
        let tcp = NWProtocolTCP.Options()
        tcp.noDelay = true
        tcp.connectionTimeout = Int(Self.timeout)
        // A peer that left the network without a word is noticed in about 25 s.
        tcp.enableKeepalive = true
        tcp.keepaliveIdle = 10
        tcp.keepaliveInterval = 5
        tcp.keepaliveCount = 3
        let parameters = NWParameters(tls: nil, tcp: tcp)
        if loopbackOnly { parameters.requiredInterfaceType = .loopback }
        return parameters
    }

    private func listen() {
        guard let listener = try? NWListener(using: parameters()) else { return listenLater() }
        self.listener = listener
        listener.newConnectionHandler = { [weak self] in self?.open($0, expected: nil) }
        listener.stateUpdateHandler = { [weak self, weak listener] state in
            guard let self, let listener, listener === self.listener else { return }
            switch state {
            case .ready: discover()
            case .failed:
                // For example after the app was suspended.
                stopListening()
                listenLater()
            default: break
            }
        }
        listener.start(queue: queue)
    }

    private func listenLater() {
        queue.asyncAfter(deadline: .now() + 1) { [weak self] in
            guard let self, listener == nil, !tags.isEmpty else { return }
            listen()
        }
    }

    private func stopListening() {
        discovery.stop()
        listener?.cancel()
        listener = nil
        services = [:]
    }

    private func discover() {
        guard let listener, listener.state == .ready else { return }
        discovery.start(name: name, listener: listener, announced: Rendezvous.announce(tags), queue: queue) { [weak self] in self?.found($0) }
    }

    private func found(_ all: [LanService]) {
        guard !tags.isEmpty else { return }
        services = [:]
        for service in all {
            guard let peer = LanFrame.deviceName(instance: service.instance), peer > name else { continue }
            services[peer, default: []].append(service)
        }
        for peer in services.keys.sorted() where dialing[peer] == nil {
            dialing[peer] = Self.retry
            dial(peer)
        }
    }

    /// Connects; `closed` tries again after a lost connection. Ends when the
    /// service is gone or shares no attempt any more.
    private func dial(_ peer: String) {
        guard let next = services[peer]?.firstIndex(where: { Rendezvous.matches($0.announced, tags) }),
              let service = services[peer]?.remove(at: next) else {
            dialing[peer] = nil
            return
        }
        services[peer]?.append(service)
        if !open(NWConnection(to: service.endpoint, using: parameters()), expected: peer) { dialAgain(peer) }
    }

    private func dialAgain(_ peer: String) {
        guard let pause = dialing[peer] else { return }
        dialing[peer] = min(pause * 2, Self.maxRetry)
        queue.asyncAfter(deadline: .now() + pause) { [weak self] in self?.dial(peer) }
    }

    // MARK: Connections

    /// Used only on the carrier's queue.
    private final class Link: @unchecked Sendable {
        let connection: NWConnection
        /// The dialed peer; nil for an accepted connection.
        let expected: String?
        /// The peer's name after its hello.
        var peer: String?
        var queued = 0

        init(_ connection: NWConnection, expected: String?) {
            self.connection = connection
            self.expected = expected
        }
    }

    @discardableResult
    private func open(_ connection: NWConnection, expected: String?) -> Bool {
        guard !tags.isEmpty, links.count < Self.maxConnections else {
            connection.cancel()
            return false
        }
        let link = Link(connection, expected: expected)
        let id = ObjectIdentifier(link)
        links[id] = link
        connection.stateUpdateHandler = { [weak self] state in
            guard let self, let link = links[id] else { return }
            switch state {
            case .ready:
                write(LanFrame.hello(name: name, announced: Rendezvous.announce(tags)).encoded(), to: link)
                read(link)
            // Waiting: not reachable now. Dialing again also takes over a new address.
            case .failed, .cancelled, .waiting: close(link)
            default: break
            }
        }
        connection.start(queue: queue)
        queue.asyncAfter(deadline: .now() + Self.timeout) { [weak self] in
            if let self, let link = links[id], link.peer == nil { close(link) }
        }
        return true
    }

    private func close(_ link: Link) {
        guard links.removeValue(forKey: ObjectIdentifier(link)) != nil else { return }
        link.connection.stateUpdateHandler = nil
        link.connection.cancel()
        if let peer = link.peer {
            peers[peer] = nil
            onPeers(Set(peers.keys))
        }
        if let expected = link.expected { dialAgain(expected) }
    }

    private func write(_ frame: Data, to link: Link) {
        // A peer that stopped reading is disconnected; it gets everything
        // again after it reconnects.
        guard link.queued < Self.maxQueued else { return close(link) }
        link.queued += 1
        let id = ObjectIdentifier(link)
        link.connection.send(content: frame, completion: .contentProcessed { [weak self] error in
            guard let self, let link = links[id] else { return }
            link.queued -= 1
            if error != nil { close(link) }
        })
    }

    private func read(_ link: Link) {
        let first = link.peer == nil
        receive(LanFrame.headerLength, on: link) { [weak self] link, header in
            let length = try LanFrame.length(header: header, first: first)
            self?.receive(length, on: link) { [weak self] link, payload in
                guard let self else { return }
                switch try LanFrame.decode(payload, first: first) {
                case let .hello(peer, announced): try welcome(link, peer, announced)
                case let .envelope(envelope): if let peer = link.peer { onEnvelope(envelope, peer) }
                }
                if links[ObjectIdentifier(link)] != nil { read(link) }
            }
        }
    }

    /// Exactly `count` octets, or the connection ends.
    private func receive(_ count: Int, on link: Link, then: @escaping @Sendable (Link, Data) throws -> Void) {
        let id = ObjectIdentifier(link)
        link.connection.receive(minimumIncompleteLength: count, maximumLength: count) { [weak self] data, _, _, _ in
            guard let self, let link = links[id] else { return }
            do {
                guard let data, data.count == count else { throw LanFrame.FormatError() }
                try then(link, data)
            } catch {
                close(link)
            }
        }
    }

    private func welcome(_ link: Link, _ peer: String, _ announced: String) throws {
        // Only the smaller name dials.
        guard link.expected.map({ $0 == peer }) ?? (peer < name), Rendezvous.matches(announced, tags)
        else { throw LanFrame.FormatError() }
        // A peer that dials again has lost its old connection, perhaps before
        // this device noticed: the new one replaces it, as on Android.
        if let old = peers[peer] {
            guard link.expected == nil else { throw LanFrame.FormatError() }
            close(old)
        }
        link.peer = peer
        peers[peer] = link
        if link.expected != nil { dialing[peer] = Self.retry }
        onPeers(Set(peers.keys))
    }
}

/// DNS-SD through the Network framework. Used only on the carrier's queue.
final class BonjourDiscovery: LanDiscovery, @unchecked Sendable {
    private var browser: NWBrowser?

    func start(name: String, listener: NWListener, announced: String, queue: DispatchQueue, found: @escaping @Sendable ([LanService]) -> Void) {
        listener.service = NWListener.Service(name: name, type: LanFrame.serviceType, txtRecord: NWTXTRecord(["t": announced]))
        browser?.cancel()
        browse(queue, found)
    }

    private func browse(_ queue: DispatchQueue, _ found: @escaping @Sendable ([LanService]) -> Void) {
        let browser = NWBrowser(for: .bonjourWithTXTRecord(type: LanFrame.serviceType, domain: nil), using: NWParameters())
        self.browser = browser
        browser.browseResultsChangedHandler = { results, _ in
            found(results.compactMap { result in
                guard case let .service(instance, _, _, _) = result.endpoint, case let .bonjour(txt) = result.metadata,
                      let announced = txt["t"] else { return nil }
                return LanService(instance: instance, endpoint: result.endpoint, announced: announced)
            })
        }
        browser.stateUpdateHandler = { [weak self, weak browser] state in
            guard case .failed = state else { return }
            queue.asyncAfter(deadline: .now() + 1) { [weak self, weak browser] in
                guard let self, let browser, self.browser === browser else { return }
                self.browse(queue, found)
            }
        }
        browser.start(queue: queue)
    }

    func stop() {
        browser?.cancel()
        browser = nil
    }
}
#endif
