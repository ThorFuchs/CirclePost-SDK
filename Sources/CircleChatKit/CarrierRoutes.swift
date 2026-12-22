// A device may be reached over more than one link (nearby radio, local
// network). Each envelope must reach it once: the core answers every exact
// repeat with its cached response, so two copies per hop would double with
// every step of a formation. The links therefore use one random device name,
// and this table picks one link per device.

public struct CarrierRoutes<Link: Hashable & Sendable>: Sendable {
    /// Links in order of preference.
    private let order: [Link]
    private var peers: [Link: Set<String>] = [:]

    public init(preferring order: [Link]) { self.order = order }

    /// Every device reached over any link.
    public var devices: Set<String> { peers.values.reduce(into: []) { $0.formUnion($1) } }

    /// Takes over the peers of one link. True when a device became reachable,
    /// or lost the link it was served by while another one remains: envelopes
    /// may be missing there, so it is time to retransmit.
    public mutating func update(_ link: Link, peers new: Set<String>) -> Bool {
        let before = routes()
        let lost = (peers[link] ?? []).subtracting(new)
        peers[link] = new
        return routes().contains { device, _ in
            before[device] == nil || (before[device] == link && lost.contains(device))
        }
    }

    /// The devices to serve over each link, without `source`.
    public func targets(except source: String? = nil) -> [Link: Set<String>] {
        var targets: [Link: Set<String>] = [:]
        for (device, link) in routes() where device != source { targets[link, default: []].insert(device) }
        return targets
    }

    private func routes() -> [String: Link] {
        var routes: [String: Link] = [:]
        for link in order {
            for device in peers[link] ?? [] where routes[device] == nil { routes[device] = link }
        }
        return routes
    }
}
