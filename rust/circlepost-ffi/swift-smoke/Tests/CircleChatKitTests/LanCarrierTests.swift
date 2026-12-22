#if canImport(Network)
@testable import CircleChatKit
import CirclePost
import Foundation
import Network
import XCTest

/// Real TCP on the loopback interface; only DNS-SD is replaced.
final class LanCarrierTests: XCTestCase {
    private var carriers: [LanCarrier] = []

    override func tearDown() {
        carriers.forEach { $0.setTags([]) }
        carriers = []
    }

    private func node(_ name: String, _ network: TestNetwork, discovery: TestDiscovery? = nil, onPeer: @escaping @Sendable () -> Void = {},
                      onEnvelope: @escaping @Sendable (Data, String) -> Void = { _, _ in }) -> Node {
        let log = Log()
        let carrier = LanCarrier(
            name: name, discovery: discovery ?? TestDiscovery(network), loopbackOnly: true,
            onEnvelope: { log.add($0, $1); onEnvelope($0, $1) },
            onPeers: { if log.setPeers($0) { onPeer() } })
        carriers.append(carrier)
        return Node(carrier: carrier, log: log)
    }

    private func eventually(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ condition: () async throws -> Bool) async throws {
        let end = Date().addingTimeInterval(15)
        while try await !condition() {
            guard Date() < end else { return XCTFail("timed out: \(what)", file: file, line: line) }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
    }

    func testOnlyDevicesOfTheSameAttemptConnectAndOnce() async throws {
        let network = TestNetwork()
        let a = node("cc-0000000a", network), b = node("cc-0000000b", network), c = node("cc-0000000c", network)
        a.carrier.setTags(["one", "two"])
        b.carrier.setTags(["two"])
        c.carrier.setTags(["three"])
        try await eventually("a and b connect") { a.log.peers == ["cc-0000000b"] && b.log.peers == ["cc-0000000a"] }
        let large = Data(repeating: 9, count: LanFrame.maxEnvelope)
        a.carrier.send(Data("x".utf8), to: ["cc-0000000b"])
        a.carrier.send(large, to: ["cc-0000000b"])
        b.carrier.send(Data("z".utf8), to: ["cc-0000000a", "cc-0000000c"])
        try await eventually("envelopes arrive") { b.log.received == [Data("x".utf8), large] && a.log.received == [Data("z".utf8)] }
        XCTAssertEqual(c.log.peers, [])

        // The last attempt ends: connections close; a new one connects again.
        b.carrier.setTags([])
        try await eventually("b leaves") { a.log.peers.isEmpty }
        b.carrier.setTags(["one"])
        try await eventually("b is back") { a.log.peers == ["cc-0000000b"] }
    }

    /// What a stranger in the network sends closes the connection and reaches nobody.
    func testStrangersAndBrokenFramesAreDisconnected() async throws {
        let network = TestNetwork()
        let a = node("cc-55555555", network)
        a.carrier.setTags(["t"])
        try await eventually("a listens") { network.port(of: "cc-55555555") != nil }
        let port = try XCTUnwrap(network.port(of: "cc-55555555"))
        func hello(_ name: String, _ tags: String) -> Data { LanFrame.hello(name: name, announced: tags).encoded() }
        let good = hello("cc-00000000", "t")
        try await withThrowingTaskGroup(of: Void.self) { group in
            for bytes in [
                LanFrame.envelope(Data("no hello".utf8)).encoded(), hello("cc-00000000", "other"), hello("nobody", "t"),
                hello("cc-ffffffff", "t"), good + good, good + Data([0, 0, 0, 2, 7, 1]), good + Data([0, 0, 0, 1, 1]),
                good + Data([0xFF, 0xFF, 0xFF, 0xFF]), good + Data([0, 5, 0x80, 2]),
            ] { group.addTask { try await Self.sendUntilClosed(bytes, port: port) } }
            try await group.waitForAll()
        }
        try await eventually("nobody is left") { a.log.peers.isEmpty }
        XCTAssertEqual(a.log.received, [])
    }

    func testALostConnectionIsDialedAgain() async throws {
        let network = TestNetwork()
        let b = node("cc-0000000b", network)
        b.carrier.setTags(["t"])
        try await eventually("b listens") { network.port(of: "cc-0000000b") != nil }
        let a = node("cc-0000000a", network)
        a.carrier.setTags(["t"])
        try await eventually("connected") { a.log.peers == ["cc-0000000b"] }
        // b breaks the connection with a frame a does not accept.
        let connects = a.log.connects
        b.carrier.sendRaw(Data([0, 0, 0, 2, 7, 1]), to: "cc-0000000a")
        try await eventually("connected again") { a.log.connects > connects && a.log.peers == ["cc-0000000b"] && b.log.peers == ["cc-0000000a"] }
    }

    /// A peer that lost its connection unnoticed dials again: the new connection replaces the old one.
    func testANewConnectionOfTheSamePeerReplacesTheOldOne() async throws {
        let network = TestNetwork()
        let a = node("cc-55555555", network)
        a.carrier.setTags(["t"])
        try await eventually("a listens") { network.port(of: "cc-55555555") != nil }
        let port = try XCTUnwrap(network.port(of: "cc-55555555"))
        let hello = LanFrame.hello(name: "cc-00000000", announced: "t").encoded()
        async let first: Void = Self.sendUntilClosed(hello, port: port)
        try await eventually("the first connection counts") { a.log.connects == 1 }
        let second = NWConnection(host: "127.0.0.1", port: port, using: .tcp)
        defer { second.cancel() }
        second.start(queue: .global())
        second.send(content: hello, completion: .contentProcessed { _ in })
        // The peer counts as newly connected, so the app sends everything again.
        try await eventually("the second connection counts") { a.log.connects == 2 }
        try await first
        XCTAssertEqual(a.log.peers, ["cc-00000000"])

        let envelope = LanFrame.envelope(Data("again".utf8)).encoded()
        a.carrier.send(Data("again".utf8), to: ["cc-00000000"])
        let expected = LanFrame.hello(name: "cc-55555555", announced: Rendezvous.announce(["t"])).encoded() + envelope
        let received: Data? = await withCheckedContinuation { done in
            second.receive(minimumIncompleteLength: expected.count, maximumLength: expected.count) { data, _, _, _ in done.resume(returning: data) }
        }
        XCTAssertEqual(received, expected)
    }

    /// Three devices form a Circle over TCP although Ben and Cleo never see each other.
    func testACircleFormsOverTheNetworkThroughTheCreator() async throws {
        let dir = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }
        let network = TestNetwork(hidden: ["cc-0000000b", "cc-0000000c"])
        let devices = try (0 ..< 3).map { i in
            let home = dir.appendingPathComponent("device\(i)")
            return try ChatDevice(directory: home, keys: try FileAuthorizationKeyStore(directory: home.appendingPathComponent("keys")),
                                  makeClient: { _ in throw URLError(.notConnectedToInternet) })
        }
        var nodes: [Node] = []
        for (device, name) in zip(devices, ["cc-0000000a", "cc-0000000b", "cc-0000000c"]) {
            let box = Box()
            let node = node(name, network, onPeer: {
                Task { await device.hub.retransmit(formationIDs: (try? await device.formingIDs()) ?? []) }
            }, onEnvelope: { envelope, peer in
                Task { if await device.hub.receive(envelope) == .notForThisDevice { box.forward(envelope, from: peer) } }
            })
            box.node = node
            await device.hub.connect { envelopes in envelopes.forEach(box.send) }
            nodes.append(node)
        }
        func stage(_ i: Int, _ id: String) async throws -> FormationStage { try await devices[i].status(id).stage }

        let id = try await devices[0].createCircle(ownLabel: "Anna", otherLabels: ["Ben", "Cleo"], deliveryOrigin: "https://provider.circle.test").formationID
        nodes[0].carrier.setTags([Rendezvous.tag(formationID: id)])
        for (i, label) in [(1, "Ben"), (2, "Cleo")] {
            let slots = try await devices[0].status(id).slots
            let slot = try XCTUnwrap(slots.first { $0.displayLabel == label }).slotId
            let (_, q2) = try await devices[i].scanInvitation(try await devices[0].hub.pairingQR(formationID: id, slotID: slot))
            // The challenge goes out before the devices are connected.
            try await devices[0].hub.scanResponse(formationID: id, qrText: q2)
            nodes[i].carrier.setTags([Rendezvous.tag(formationID: id)])
            try await eventually("\(label) got the challenge") { try await stage(i, id) == .awaitingConsent }
            try await devices[i].hub.consent(formationID: id)
            try await eventually("\(label) is bound") { try await stage(i, id) == .bound }
        }
        try await eventually("all are bound") { try await stage(0, id) == .allBound }
        try await devices[0].hub.finalize(formationID: id)
        for i in 0 ..< 3 { try await eventually("device \(i) is ready") { try await stage(i, id) == .readinessComplete } }
        XCTAssertEqual(nodes[1].log.peers, ["cc-0000000a"])
    }

    private static func sendUntilClosed(_ bytes: Data, port: NWEndpoint.Port) async throws {
        let connection = NWConnection(host: "127.0.0.1", port: port, using: .tcp)
        let closed = XCTestExpectation(description: "closed after \(bytes.count) octets")
        @Sendable func read() {
            connection.receive(minimumIncompleteLength: 1, maximumLength: 4096) { _, _, complete, error in
                if complete || error != nil { closed.fulfill() } else { read() }
            }
        }
        connection.start(queue: .global())
        connection.send(content: bytes, completion: .contentProcessed { _ in })
        read()
        // Well below the 10 s in which the carrier drops a silent connection.
        let result = await XCTWaiter().fulfillment(of: [closed], timeout: 5)
        connection.cancel()
        XCTAssertEqual(result, .completed, "\(bytes.count) octets")
    }
}

private struct Node: Sendable {
    let carrier: LanCarrier
    let log: Log
}

/// The mesh side of an app: send to all, forward once and not back.
private final class Box: @unchecked Sendable {
    private let lock = NSLock()
    private var memory = EnvelopeMemory()
    var node: Node!

    func send(_ envelope: Data) {
        lock.withLock { _ = memory.insert(envelope) }
        node.carrier.send(envelope, to: node.log.peers)
    }

    func forward(_ envelope: Data, from peer: String) {
        guard lock.withLock({ memory.insert(envelope) }) else { return }
        node.carrier.send(envelope, to: node.log.peers.subtracting([peer]))
    }
}

private final class Log: @unchecked Sendable {
    private let lock = NSLock()
    private var _received: [Data] = []
    private var _peers: Set<String> = []
    private var _connects = 0
    var received: [Data] { lock.withLock { _received } }
    var peers: Set<String> { lock.withLock { _peers } }
    var connects: Int { lock.withLock { _connects } }

    func add(_ envelope: Data, _ peer: String) { lock.withLock { _received.append(envelope) } }

    /// True when a peer is new.
    func setPeers(_ new: Set<String>) -> Bool {
        lock.withLock {
            let added = !new.subtracting(_peers).isEmpty
            _peers = new
            if added { _connects += 1 }
            return added
        }
    }
}

/// DNS-SD of one test network. The devices in `hidden` never see each other.
private final class TestNetwork: @unchecked Sendable {
    fileprivate struct Entry {
        let service: LanService
        let port: NWEndpoint.Port
        let queue: DispatchQueue
        let found: @Sendable ([LanService]) -> Void
    }

    private let lock = NSLock()
    private let hidden: Set<String>
    private var entries: [String: Entry] = [:]

    init(hidden: Set<String> = []) { self.hidden = hidden }

    func port(of name: String) -> NWEndpoint.Port? { lock.withLock { entries[name]?.port } }

    func set(_ name: String, _ entry: Entry?) {
        let updates = lock.withLock {
            entries[name] = entry
            return entries.map { me, entry in
                (entry, entries.filter { !(hidden.contains(me) && hidden.contains($0.key)) }.map(\.value.service))
            }
        }
        for (entry, services) in updates { entry.queue.async { entry.found(services) } }
    }
}

private final class TestDiscovery: LanDiscovery {
    private let network: TestNetwork
    private var name: String?

    init(_ network: TestNetwork) { self.network = network }

    func start(name: String, listener: NWListener, announced: String, queue: DispatchQueue, found: @escaping @Sendable ([LanService]) -> Void) {
        guard let port = listener.port else { return XCTFail("no port") }
        self.name = name
        // Android sometimes appends a counter to the instance name.
        let service = LanService(instance: name + " (2)", endpoint: .hostPort(host: "127.0.0.1", port: port), announced: announced)
        network.set(name, .init(service: service, port: port, queue: queue, found: found))
    }

    func stop() {
        if let name { network.set(name, nil) }
    }
}
#endif
