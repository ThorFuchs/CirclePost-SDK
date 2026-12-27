//! Over real TCP connections, with a simulated discovery: the cases of
//! `LanCarrierTest.kt`.

use std::time::Instant;

use tokio::io::AsyncReadExt;

use super::*;

type Announced = HashMap<String, (Service, mpsc::Sender<Found>)>;

/// DNS-SD of one test network.
#[derive(Clone, Default)]
struct Network(Arc<Mutex<Announced>>);

struct Simulated {
    network: Network,
    name: String,
}

impl Discovery for Simulated {
    fn start(&mut self, name: &str, port: u16, announced: &str) -> io::Result<mpsc::Receiver<Found>> {
        self.name = name.to_string();
        let own = Service { instance: name.to_string(), addresses: vec![([127, 0, 0, 1], port).into()], announced: announced.to_string() };
        let (found, receiver) = mpsc::channel(64);
        let mut all = self.network.0.lock().unwrap();
        for (other, (service, others_found)) in all.iter() {
            if other != name {
                let _ = others_found.try_send(Found::Service(own.clone()));
                let _ = found.try_send(Found::Service(service.clone()));
            }
        }
        all.insert(name.to_string(), (own, found));
        Ok(receiver)
    }

    fn stop(&mut self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
        let mut all = self.network.0.lock().unwrap();
        all.remove(&self.name);
        for (_, found) in all.values() {
            let _ = found.try_send(Found::Gone(self.name.clone()));
        }
        Box::pin(async {})
    }
}

/// Reports these services, and nothing about the device itself but its port.
struct Fixed {
    services: Vec<Service>,
    port: Arc<Mutex<u16>>,
    open: Option<mpsc::Sender<Found>>,
}

impl Discovery for Fixed {
    fn start(&mut self, _: &str, port: u16, _: &str) -> io::Result<mpsc::Receiver<Found>> {
        *self.port.lock().unwrap() = port;
        let (found, receiver) = mpsc::channel(64);
        for service in &self.services {
            found.try_send(Found::Service(service.clone())).unwrap();
        }
        self.open = Some(found);
        Ok(receiver)
    }

    fn stop(&mut self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async {})
    }
}

struct Node {
    carrier: LanCarrier,
    events: mpsc::Receiver<LanEvent>,
}

impl Node {
    fn new(network: &Network, name: &str) -> Self {
        let discovery = Simulated { network: network.clone(), name: name.into() };
        let (carrier, events) = LanCarrier::with(name.into(), Box::new(discovery)).unwrap();
        Node { carrier, events }
    }

    fn fixed(name: &str, services: Vec<Service>) -> (Self, Arc<Mutex<u16>>) {
        let port = Arc::default();
        let (carrier, events) = LanCarrier::with(name.into(), Box::new(Fixed { services, port: Arc::clone(&port), open: None })).unwrap();
        (Node { carrier, events }, port)
    }

    fn tags(&self, tags: &[&str]) {
        self.carrier.set_tags(tags.iter().map(|t| t.to_string()).collect()).unwrap();
    }

    async fn next(&mut self) -> LanEvent {
        timeout(Duration::from_secs(10), self.events.recv()).await.expect("an event in time").unwrap()
    }

    async fn peers(&self, expected: &[&str]) {
        let end = Instant::now() + Duration::from_secs(10);
        while self.carrier.connected_peers().iter().ne(expected.iter()) {
            assert!(Instant::now() < end, "{} has {:?}, not {expected:?}", self.carrier.name(), self.carrier.connected_peers());
            sleep(Duration::from_millis(5)).await;
        }
    }
}

const A: &str = "cc-aaaaaaaa";
const B: &str = "cc-bbbbbbbb";
const C: &str = "cc-cccccccc";

fn connected(peer: &str) -> LanEvent {
    LanEvent::Connected { peer: peer.into() }
}

fn disconnected(peer: &str) -> LanEvent {
    LanEvent::Disconnected { peer: peer.into() }
}

fn envelope(text: &str, peer: &str) -> LanEvent {
    LanEvent::Envelope { envelope: text.into(), peer: peer.into() }
}

fn raw(kind: u8, body: &[u8], length: u32) -> Vec<u8> {
    [&length.to_be_bytes()[..], &[kind], body].concat()
}

fn frame_of(kind: u8, body: &str) -> Vec<u8> {
    raw(kind, body.as_bytes(), body.len() as u32 + 1)
}

async fn connect(port: &Mutex<u16>) -> TcpStream {
    let port = *port.lock().unwrap();
    TcpStream::connect(("127.0.0.1", port)).await.unwrap()
}

#[tokio::test]
async fn only_devices_of_the_same_attempt_connect() {
    let network = Network::default();
    let (mut a, mut b, c) = (Node::new(&network, A), Node::new(&network, B), Node::new(&network, C));
    a.tags(&["one", "two"]);
    b.tags(&["two"]);
    c.tags(&["three"]);
    assert_eq!(a.next().await, connected(B));
    assert_eq!(b.next().await, connected(A));
    a.carrier.send(b"x").unwrap();
    a.carrier.send(b"y").unwrap();
    b.carrier.send(b"z").unwrap();
    assert_eq!([b.next().await, b.next().await], [envelope("x", A), envelope("y", A)]);
    assert_eq!(a.next().await, envelope("z", B));
    c.peers(&[]).await;

    // The last attempt ends, and a new one connects again.
    b.tags(&[]);
    assert_eq!(a.next().await, disconnected(B));
    assert_eq!(b.next().await, disconnected(A));
    b.tags(&["one"]);
    assert_eq!(a.next().await, connected(B));
}

#[tokio::test]
async fn devices_connect_when_their_tags_change() {
    let network = Network::default();
    let (mut a, b) = (Node::new(&network, A), Node::new(&network, B));
    a.tags(&["one"]);
    b.tags(&["two"]);
    a.peers(&[]).await;
    // Once on the side that connects, once on the other.
    a.tags(&["one", "two"]);
    assert_eq!(a.next().await, connected(B));
    b.tags(&[]);
    assert_eq!(a.next().await, disconnected(B));
    b.tags(&["three"]);
    b.tags(&["three", "one"]);
    assert_eq!(a.next().await, connected(B));
}

/// What a device sees that starts within a second after the others announced
/// themselves: they are there, but their tags are not.
#[tokio::test]
async fn a_device_with_unknown_tags_is_asked_for_them() {
    let network = Network::default();
    let (mut b, c) = (Node::new(&network, B), Node::new(&network, C));
    b.tags(&["one"]);
    c.tags(&["two"]);
    let services = network.0.lock().unwrap().values().map(|(s, _)| Service { announced: String::new(), ..s.clone() }).collect();
    let (mut a, _) = Node::fixed(A, services);
    a.tags(&["one"]);
    assert_eq!(a.next().await, connected(B));
    assert_eq!(b.next().await, connected(A));
    // The other one is asked too, and refused.
    sleep(Duration::from_millis(300)).await;
    a.peers(&[B]).await;
    c.peers(&[]).await;
}

#[tokio::test]
async fn an_envelope_is_forwarded_once_and_not_back() {
    let network = Network::default();
    let (mut a, b, mut c) = (Node::new(&network, A), Node::new(&network, B), Node::new(&network, C));
    for node in [&a, &b, &c] {
        node.tags(&["t"]);
    }
    a.peers(&[B, C]).await;
    b.peers(&[A, C]).await;
    c.peers(&[A, B]).await;
    b.carrier.forward(b"e", A).unwrap();
    b.carrier.forward(b"e", A).unwrap();
    b.carrier.send(b"end").unwrap();
    let mut received = Vec::new();
    for node in [&mut a, &mut c] {
        let mut texts = Vec::new();
        while texts.last().is_none_or(|t| t != b"end") {
            if let LanEvent::Envelope { envelope, .. } = node.next().await {
                texts.push(envelope);
            }
        }
        received.push(texts);
    }
    assert_eq!(received, [vec![b"end".to_vec()], vec![b"e".to_vec(), b"end".to_vec()]]);
}

/// What a stranger in the network sends closes the connection and reaches nobody.
#[tokio::test]
async fn strangers_and_broken_frames_are_disconnected() {
    let (mut node, port) = Node::fixed("cc-88888888", vec![]);
    node.tags(&["t"]);
    let hello = frame_of(0, "cc-00000000\nt");
    let after_hello = |frame: Vec<u8>| [hello.clone(), frame].concat();
    for (frames, is_peer) in [
        (frame_of(1, "envelope without hello"), false),
        (frame_of(0, "cc-00000000\nother"), false),
        (frame_of(0, "nobody\nt"), false),
        (frame_of(0, "cc-ffffffff\nt"), false),
        (frame_of(0, "cc-88888888\nt"), false),
        (raw(0, b"", 5000), false),
        (after_hello(hello.clone()), true),
        (after_hello(frame_of(7, "x")), true),
        (after_hello(raw(1, b"x", frame::MAX_ENVELOPE as u32 + 2)), true),
        (after_hello(raw(1, b"", 1)), true),
        (after_hello(raw(1, b"x", u32::MAX)), true),
    ] {
        let mut stream = connect(&port).await;
        stream.write_all(&frames).await.unwrap();
        // Ends only when the carrier closes, perhaps with a reset.
        let _ = timeout(Duration::from_secs(5), stream.read_to_end(&mut Vec::new())).await.expect("closed");
        if is_peer {
            assert_eq!([node.next().await, node.next().await], [connected("cc-00000000"), disconnected("cc-00000000")]);
        }
    }
    assert!(node.events.try_recv().is_err());
}

#[tokio::test]
async fn a_lost_connection_is_dialed_again_at_every_address() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // Nobody listens at the first address.
    let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    // The system has appended something to the instance name.
    let service = Service {
        instance: "cc-ffffffff (2)".into(),
        addresses: vec![unused, server.local_addr().unwrap()],
        announced: "s,t".into(),
    };
    let (mut node, _) = Node::fixed(A, vec![service]);
    node.tags(&["t"]);
    drop(server.accept().await.unwrap());
    let (mut stream, _) = timeout(Duration::from_secs(5), server.accept()).await.unwrap().unwrap();
    stream.write_all(&frame_of(0, "cc-ffffffff\nt")).await.unwrap();
    assert_eq!(node.next().await, connected("cc-ffffffff"));
}

/// The peer has started again somewhere else, while its old address still
/// takes a connection and says nothing.
#[tokio::test]
async fn a_new_announcement_ends_the_attempts_at_the_old_address() {
    let (old, new) = (TcpListener::bind("127.0.0.1:0").await.unwrap(), TcpListener::bind("127.0.0.1:0").await.unwrap());
    let service = |addresses| Found::Service(Service { instance: B.into(), addresses, announced: "t".into() });
    let old_address = old.local_addr().unwrap();
    let (found, receiver) = mpsc::channel(4);
    struct Later(Option<mpsc::Receiver<Found>>);
    impl Discovery for Later {
        fn start(&mut self, _: &str, _: u16, _: &str) -> io::Result<mpsc::Receiver<Found>> {
            Ok(self.0.take().unwrap())
        }
        fn stop(&mut self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
            Box::pin(async {})
        }
    }
    let (carrier, events) = LanCarrier::with(A.into(), Box::new(Later(Some(receiver)))).unwrap();
    let mut node = Node { carrier, events };
    node.tags(&["t"]);
    found.send(service(vec![old_address])).await.unwrap();
    let (mut silent, _) = old.accept().await.unwrap();
    frame::read_hello(&mut silent).await.unwrap();

    // One more address of the same announcement does not disturb the attempt.
    found.send(service(vec![old_address, ([127, 0, 0, 1], 1).into()])).await.unwrap();
    assert!(timeout(Duration::from_millis(300), silent.read(&mut [0])).await.is_err());

    found.send(service(vec![new.local_addr().unwrap()])).await.unwrap();
    let (mut stream, _) = timeout(Duration::from_secs(3), new.accept()).await.expect("dialed at once").unwrap();
    stream.write_all(&frame_of(0, "cc-bbbbbbbb\nt")).await.unwrap();
    assert_eq!(node.next().await, connected(B));
}

/// The peer vanished without closing and is back: its new connection
/// replaces the dead one.
#[tokio::test]
async fn a_newer_connection_replaces_the_old_one() {
    let (mut node, port) = Node::fixed(A, vec![]);
    node.tags(&["t"]);
    let hello = frame_of(0, "cc-00000000\nt");
    let mut old = connect(&port).await;
    old.write_all(&hello).await.unwrap();
    assert_eq!(node.next().await, connected("cc-00000000"));
    let mut new = connect(&port).await;
    new.write_all(&hello).await.unwrap();
    assert_eq!(node.next().await, connected("cc-00000000"));
    let _ = timeout(Duration::from_secs(5), old.read_to_end(&mut Vec::new())).await.expect("the old connection is closed");
    node.peers(&["cc-00000000"]).await;
    node.carrier.send(b"x").unwrap();
    assert_eq!(frame::read_hello(&mut new).await.unwrap().0, A);
    assert_eq!(frame::read_envelope(&mut new).await.unwrap(), b"x");
    drop(new);
    assert_eq!(node.next().await, disconnected("cc-00000000"));
}

#[tokio::test]
async fn a_peer_that_stops_reading_is_disconnected() {
    let (mut node, port) = Node::fixed(A, vec![]);
    node.tags(&["t"]);
    let mut stream = connect(&port).await;
    stream.write_all(&frame_of(0, "cc-00000000\nt")).await.unwrap();
    assert_eq!(node.next().await, connected("cc-00000000"));
    let envelope = vec![0; frame::MAX_ENVELOPE];
    for _ in 0..=2 * MAX_QUEUED {
        node.carrier.send(&envelope).unwrap();
        tokio::task::yield_now().await;
    }
    assert_eq!(node.next().await, disconnected("cc-00000000"));
}

#[tokio::test]
async fn more_connections_than_allowed_are_refused() {
    let (node, port) = Node::fixed(A, vec![]);
    node.tags(&["t"]);
    let mut silent = Vec::new();
    for _ in 0..MAX_CONNECTIONS {
        let mut stream = connect(&port).await;
        frame::read_hello(&mut stream).await.unwrap();
        silent.push(stream);
    }
    assert_eq!(connect(&port).await.read(&mut [0]).await.unwrap_or(0), 0);
    silent.pop();
    let end = Instant::now() + Duration::from_secs(5);
    while frame::read_hello(&mut connect(&port).await).await.is_err() {
        assert!(Instant::now() < end, "a place is free again");
    }
}

#[tokio::test]
async fn an_envelope_nobody_would_take_is_refused() {
    let (node, _) = Node::fixed(A, vec![]);
    assert_eq!(node.carrier.send(b"").unwrap_err().kind(), ErrorKind::InvalidInput);
    assert_eq!(node.carrier.forward(&vec![0; frame::MAX_ENVELOPE + 1], B).unwrap_err().kind(), ErrorKind::InvalidInput);
}

/// Nothing stays behind that could announce or accept.
#[tokio::test]
async fn a_closed_carrier_sends_what_is_queued() {
    let network = Network::default();
    let (a, mut b) = (Node::new(&network, A), Node::new(&network, B));
    a.tags(&["t"]);
    b.tags(&["t"]);
    assert_eq!(b.next().await, connected(A));
    a.peers(&[B]).await;
    // More than the buffers of a connection hold, and something on its way back.
    let large = vec![7; frame::MAX_ENVELOPE];
    for _ in 0..40 {
        a.carrier.send(&large).unwrap();
    }
    b.carrier.send(b"back").unwrap();
    let closed = tokio::spawn(a.carrier.close());
    for _ in 0..40 {
        assert_eq!(b.next().await, LanEvent::Envelope { envelope: large.clone(), peer: A.into() });
    }
    assert_eq!(b.next().await, disconnected(A));
    closed.await.unwrap();
}

#[tokio::test]
async fn a_dropped_carrier_ends_everything() {
    let network = Network::default();
    let (mut a, b) = (Node::new(&network, A), Node::new(&network, B));
    a.tags(&["t"]);
    b.tags(&["t"]);
    assert_eq!(a.next().await, connected(B));
    let Node { carrier, mut events } = b;
    drop(carrier);
    assert_eq!(a.next().await, disconnected(B));
    timeout(Duration::from_secs(5), async { while events.recv().await.is_some() {} }).await.expect("no task holds the events");
    assert!(!network.0.lock().unwrap().contains_key(B));
}

/// Over multicast DNS in the real network of this computer. Each side once
/// connects because its own tags changed, and once because the other's did.
#[tokio::test]
async fn devices_in_a_real_network_notice_changed_tags() {
    for a_changes in [true, false] {
        // Random, because other computers remember names for a while.
        let suffix = &frame::random_name().unwrap()[4..];
        let node = |first: char| {
            let (carrier, events) = LanCarrier::with(format!("cc-{first}{suffix}"), Box::new(Mdns::default())).unwrap();
            Node { carrier, events }
        };
        let (mut a, mut b) = (node('a'), node('b'));
        let (one, two) = (format!("1{suffix}"), format!("2{suffix}"));
        a.tags(&[&one]);
        b.tags(&[&two]);
        assert!(timeout(Duration::from_secs(3), a.events.recv()).await.is_err(), "no shared attempt");
        if a_changes { &a } else { &b }.tags(&[&one, &two]);
        assert_eq!(a.next().await, connected(b.carrier.name()), "a changes: {a_changes}");
        assert_eq!(b.next().await, connected(a.carrier.name()));
    }
}

#[test]
fn the_memory_of_envelopes_is_bounded() {
    let mut memory = EnvelopeMemory::default();
    assert!(memory.insert(&[0, 0]));
    assert!(!memory.insert(&[0, 0]));
    for i in 1..=MAX_FORWARDED as u16 {
        assert!(memory.insert(&i.to_be_bytes()));
    }
    assert!(memory.insert(&[0, 0]), "forgotten beyond the limit");
    assert_eq!(memory.seen.len(), MAX_FORWARDED);
}
