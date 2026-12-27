//! Finds and connects the devices of the same attempts.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use sha2::{Digest, Sha256};
use socket2::{Domain, SockRef, Socket, TcpKeepalive, Type};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch, Notify, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::{sleep, timeout};

use crate::discovery::{Discovery, Found, Mdns, Service};
use crate::frame;
use crate::rendezvous::{announce, matches, may_match};

/// Connections at a time, also before their hello.
const MAX_CONNECTIONS: usize = 16;
/// Envelopes that wait for one peer.
const MAX_QUEUED: usize = 256;
/// Envelopes remembered as forwarded.
const MAX_FORWARDED: usize = 512;
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// For one of the addresses of a peer.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_millis(500);
const MAX_RETRY: Duration = Duration::from_secs(15);

/// What happens on a [`LanCarrier`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanEvent {
    /// A peer connected, perhaps again: send what it may have missed.
    Connected { peer: String },
    /// An envelope or code message. Hand it to the engine; if that has no key
    /// for it, pass it on with [`LanCarrier::forward`].
    Envelope { envelope: Vec<u8>, peer: String },
    /// A connected peer is gone. When it is back at once, this may come late:
    /// [`LanCarrier::connected_peers`] is always current.
    Disconnected { peer: String },
}

/// Connects this device with the others that take part in the same attempts.
///
/// It needs a tokio runtime. Keep taking its events: a carrier whose events
/// nobody takes stops reading from its peers. Dropping it ends everything.
pub struct LanCarrier {
    shared: Arc<Shared>,
    discovery: Mutex<Box<dyn Discovery>>,
    runtime: Handle,
}

struct Shared {
    name: String,
    state: Mutex<State>,
    connections: Arc<Semaphore>,
    events: mpsc::Sender<LanEvent>,
}

#[derive(Default)]
struct State {
    /// While there are tags.
    session: Option<Session>,
    peers: HashMap<String, Peer>,
    forwarded: EnvelopeMemory,
    /// Counts sessions and connections.
    last_id: u64,
}

struct Session {
    id: u64,
    port: u16,
    tags: BTreeSet<String>,
    /// Devices this one connects to, the oldest first, as last reported.
    services: VecDeque<(String, Service)>,
    /// The running dials by name, and what tells them that the services changed.
    dialing: HashMap<String, Arc<Notify>>,
    search: Option<AbortHandle>,
    /// Dropped with the session, which ends all of its tasks.
    stop: watch::Sender<()>,
}

struct Peer {
    id: u64,
    /// None once this device says goodbye: what is queued still goes out.
    queue: Option<mpsc::Sender<Arc<[u8]>>>,
    /// Dropped or taken, it closes the connection.
    open: Option<oneshot::Sender<()>>,
}

impl Peer {
    /// A peer that stopped reading is disconnected; it gets everything again
    /// after it reconnects.
    fn offer(&mut self, envelope: &Arc<[u8]>) {
        if self.queue.as_ref().is_some_and(|q| q.try_send(envelope.clone()).is_err()) {
            self.open = None;
        }
    }
}

/// Envelopes that were sent or passed on, so that a mesh never loops.
#[derive(Default)]
struct EnvelopeMemory {
    order: VecDeque<[u8; 32]>,
    seen: HashSet<[u8; 32]>,
}

impl EnvelopeMemory {
    /// Whether the envelope is new.
    fn insert(&mut self, envelope: &[u8]) -> bool {
        let digest = Sha256::digest(envelope).into();
        if !self.seen.insert(digest) {
            return false;
        }
        self.order.push_back(digest);
        if self.order.len() > MAX_FORWARDED {
            if let Some(oldest) = self.order.pop_front() {
                self.seen.remove(&oldest);
            }
        }
        true
    }
}

impl LanCarrier {
    /// A carrier that does nothing until [`LanCarrier::set_tags`].
    ///
    /// # Panics
    ///
    /// Outside of a tokio runtime.
    pub fn new() -> io::Result<(Self, mpsc::Receiver<LanEvent>)> {
        Self::with(frame::random_name()?, Box::new(Mdns::default()))
    }

    pub(crate) fn with(name: String, discovery: Box<dyn Discovery>) -> io::Result<(Self, mpsc::Receiver<LanEvent>)> {
        let (events, receiver) = mpsc::channel(64);
        let shared = Shared { name, state: Mutex::default(), connections: Arc::new(Semaphore::new(MAX_CONNECTIONS)), events };
        Ok((LanCarrier { shared: Arc::new(shared), discovery: Mutex::new(discovery), runtime: Handle::current() }, receiver))
    }

    /// The random name of this device in the network.
    pub fn name(&self) -> &str {
        &self.shared.name
    }

    pub fn connected_peers(&self) -> BTreeSet<String> {
        self.shared.state().peers.keys().cloned().collect()
    }

    /// Announces and looks for exactly these attempts. An empty set stops
    /// everything. After an error nothing is announced.
    pub fn set_tags(&self, tags: BTreeSet<String>) -> io::Result<()> {
        let mut discovery = self.discovery.lock().unwrap();
        let result = self.change(&mut **discovery, tags);
        if result.is_err() {
            drop(self.shared.state().session.take());
            drop(discovery.stop());
        }
        result
    }

    fn change(&self, discovery: &mut dyn Discovery, tags: BTreeSet<String>) -> io::Result<()> {
        let _runtime = self.runtime.enter();
        if tags.is_empty() {
            drop(self.shared.state().session.take());
            drop(discovery.stop());
            return Ok(());
        }
        let announced = announce(&tags);
        let (id, port) = {
            let mut state = self.shared.state();
            match &mut state.session {
                Some(session) if session.tags == tags => return Ok(()),
                Some(session) => {
                    session.tags = tags;
                    (session.id, session.port)
                }
                None => {
                    let listener = listen()?;
                    let port = listener.local_addr()?.port();
                    let (stop, stopped) = watch::channel(());
                    let id = state.next_id();
                    state.session = Some(Session {
                        id,
                        port,
                        tags,
                        services: VecDeque::new(),
                        dialing: HashMap::new(),
                        search: None,
                        stop,
                    });
                    spawn_until(stopped.clone(), self.shared.clone().accept(id, listener, stopped));
                    (id, port)
                }
            }
        };
        let mut found = discovery.start(&self.shared.name, port, &announced)?;
        let shared = self.shared.clone();
        let search = tokio::spawn(async move {
            while let Some(found) = found.recv().await {
                shared.found(id, found);
            }
        });
        if let Some(session) = &mut self.shared.state().session {
            if let Some(previous) = session.search.replace(search.abort_handle()) {
                previous.abort();
            }
        }
        Ok(())
    }

    /// Sends an envelope to every connected peer.
    pub fn send(&self, envelope: &[u8]) -> io::Result<()> {
        check(envelope)?;
        let mut state = self.shared.state();
        state.forwarded.insert(envelope);
        let envelope = Arc::from(envelope);
        state.peers.values_mut().for_each(|peer| peer.offer(&envelope));
        Ok(())
    }

    /// Passes an envelope for somebody else on to the other peers, once.
    pub fn forward(&self, envelope: &[u8], from: &str) -> io::Result<()> {
        check(envelope)?;
        let mut state = self.shared.state();
        if state.forwarded.insert(envelope) {
            let envelope = Arc::from(envelope);
            state.peers.iter_mut().filter(|(name, _)| *name != from).for_each(|(_, peer)| peer.offer(&envelope));
        }
        Ok(())
    }

    /// Ends everything, which a program should do before it exits: sends what
    /// is still queued and tells the others. Waits 2 seconds at most for each.
    pub async fn close(self) {
        self.shared.state().peers.values_mut().for_each(|peer| peer.queue = None);
        let _ = timeout(Duration::from_secs(2), async {
            while self.shared.state().peers.values().any(|peer| peer.queue.is_none()) {
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        drop(self.shared.state().session.take());
        let told = self.discovery.lock().unwrap().stop();
        let _ = timeout(Duration::from_secs(2), told).await;
    }
}

impl Drop for LanCarrier {
    fn drop(&mut self) {
        let _ = self.set_tags(BTreeSet::new());
    }
}

fn check(envelope: &[u8]) -> io::Result<()> {
    if envelope.is_empty() || envelope.len() > frame::MAX_ENVELOPE {
        return Err(io::Error::new(ErrorKind::InvalidInput, "an envelope has 1 to MAX_ENVELOPE octets"));
    }
    Ok(())
}

/// On every address of this computer, with a free port.
fn listen() -> io::Result<TcpListener> {
    let bind = |domain, address: SocketAddr| {
        let socket = Socket::new(domain, Type::STREAM, None)?;
        if domain == Domain::IPV6 {
            socket.set_only_v6(false)?;
        }
        socket.bind(&address.into())?;
        socket.listen(MAX_CONNECTIONS as i32)?;
        socket.set_nonblocking(true)?;
        TcpListener::from_std(socket.into())
    };
    // Without IPv6 on this computer, IPv4 alone.
    bind(Domain::IPV6, (Ipv6Addr::UNSPECIFIED, 0).into()).or_else(|_| bind(Domain::IPV4, (Ipv4Addr::UNSPECIFIED, 0).into()))
}

/// Runs a task of a session until it ends or the session does.
fn spawn_until(mut stopped: watch::Receiver<()>, task: impl Future<Output = ()> + Send + 'static) {
    tokio::spawn(async move {
        tokio::select! {
            _ = stopped.changed() => {}
            _ = task => {}
        }
    });
}

impl State {
    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn session(&mut self, id: u64) -> Option<&mut Session> {
        self.session.as_mut().filter(|s| s.id == id)
    }
}

impl Session {
    /// Where a peer may be, the latest instance first: an old one of the same
    /// device may linger. None if it is gone or shares no attempt any more.
    fn addresses(&self, peer: &str) -> Vec<SocketAddr> {
        let services = self.services.iter().rev();
        services.filter(|(name, s)| name == peer && may_match(&s.announced, &self.tags)).flat_map(|(_, s)| s.addresses.clone()).collect()
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn found(self: &Arc<Self>, session_id: u64, found: Found) {
        log::debug!("LAN {} found {found:?}", self.name);
        let mut state = self.state();
        let Some(session) = state.session(session_id) else { return };
        let instance = match &found {
            Found::Gone(instance) => instance,
            Found::Service(service) => &service.instance,
        };
        // Only the device with the smaller name connects.
        let Some(peer) = frame::device_name(instance).filter(|peer| *peer > self.name.as_str()).map(str::to_string) else { return };
        session.services.retain(|(_, s)| s.instance != *instance);
        if let Found::Service(service) = found {
            if may_match(&service.announced, &session.tags) {
                if session.services.len() == MAX_CONNECTIONS {
                    session.services.pop_front();
                }
                session.services.push_back((peer.clone(), service));
            }
        }
        if let Some(changed) = session.dialing.get(&peer) {
            changed.notify_one();
        } else if session.services.iter().any(|(name, _)| *name == peer) {
            let changed = Arc::new(Notify::new());
            session.dialing.insert(peer.clone(), changed.clone());
            spawn_until(session.stop.subscribe(), self.clone().dial(session_id, peer, changed));
        }
    }

    /// Connects, and again after a lost connection: discovery does not report
    /// an unchanged service twice. Ends when the peer is gone or shares no
    /// attempt any more.
    async fn dial(self: Arc<Self>, session_id: u64, peer: String, changed: Arc<Notify>) {
        let mut pause = RETRY;
        loop {
            let addresses = {
                let mut state = self.state();
                let Some(session) = state.session(session_id) else { return };
                let addresses = session.addresses(&peer);
                if addresses.is_empty() {
                    session.dialing.remove(&peer);
                    return;
                }
                addresses
            };
            for address in addresses {
                let Ok(_permit) = self.connections.clone().try_acquire_owned() else { break };
                let greeted = tokio::select! {
                    greeted = self.reach(session_id, address, &peer) => greeted,
                    // A peer that has started again is somewhere else. The
                    // old address may take long to fail, above all on Windows.
                    _ = self.outdated(session_id, address, &peer, &changed) => break,
                };
                log::debug!("LAN {} reach {address} {peer}: {greeted:?}", self.name);
                let Ok(stream) = greeted else { continue };
                if self.talk(session_id, stream, &peer).await {
                    pause = RETRY;
                    break;
                }
            }
            tokio::select! {
                _ = sleep(pause) => pause = (pause * 2).min(MAX_RETRY),
                _ = changed.notified() => pause = RETRY,
            }
        }
    }

    async fn reach(&self, session_id: u64, address: SocketAddr, peer: &str) -> io::Result<TcpStream> {
        let mut stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(address)).await??;
        self.greet(session_id, &mut stream, Some(peer)).await?;
        Ok(stream)
    }

    /// Ends when the peer no longer announces this address.
    async fn outdated(&self, session_id: u64, address: SocketAddr, peer: &str, changed: &Notify) {
        loop {
            changed.notified().await;
            let known = self.state().session(session_id).is_some_and(|s| s.addresses(peer).contains(&address));
            if !known {
                // For the pause before the next attempt.
                changed.notify_one();
                return;
            }
        }
    }

    async fn accept(self: Arc<Self>, session_id: u64, listener: TcpListener, stopped: watch::Receiver<()>) {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                // For example too many open files.
                sleep(RETRY).await;
                continue;
            };
            let Ok(permit) = self.connections.clone().try_acquire_owned() else { continue };
            let shared = self.clone();
            log::debug!("LAN {} accepted {:?}", self.name, stream.peer_addr());
            spawn_until(stopped.clone(), async move {
                let mut stream = stream;
                let greeted = shared.greet(session_id, &mut stream, None).await;
                log::debug!("LAN {} greeted {greeted:?}", shared.name);
                if let Ok(peer) = greeted {
                    shared.talk(session_id, stream, &peer).await;
                }
                drop(permit);
            });
        }
    }

    /// Envelopes until the connection ends. Returns whether the peer was connected.
    async fn talk(self: &Arc<Self>, session_id: u64, mut stream: TcpStream, peer: &str) -> bool {
        let peer = peer.to_string();
        let (queue, mut queued) = mpsc::channel::<Arc<[u8]>>(MAX_QUEUED);
        let (open, mut closed) = oneshot::channel();
        let id = {
            let mut state = self.state();
            if state.session(session_id).is_none() {
                return false;
            }
            let id = state.next_id();
            // A peer connects again only after it lost its connection, which
            // this side may not have noticed: the newer one counts.
            state.peers.insert(peer.clone(), Peer { id, queue: Some(queue), open: Some(open) });
            id
        };
        // Also when the session ends and drops this future.
        let _connected = Connected { shared: self.clone(), peer: peer.clone(), id };
        let (input, mut output) = stream.split();
        let mut input = tokio::io::BufReader::new(input);
        let receive = async {
            let mut event = LanEvent::Connected { peer: peer.clone() };
            loop {
                if self.events.send(event).await.is_err() {
                    return;
                }
                let Ok(envelope) = frame::read_envelope(&mut input).await else { return };
                event = LanEvent::Envelope { envelope, peer: peer.clone() };
            }
        };
        let send = async {
            while let Some(envelope) = queued.recv().await {
                if frame::write_envelope(&mut output, &envelope).await.is_err() {
                    return;
                }
            }
            // Goodbye. The peer reads to the end and closes, which ends
            // `receive`; closing first could destroy what is on its way.
            if output.shutdown().await.is_ok() {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            _ = receive => {}
            _ = send => {}
            _ = &mut closed => {}
        }
        true
    }

    /// Hello in both directions. Returns the name of a peer that shares an attempt.
    async fn greet(&self, session_id: u64, stream: &mut TcpStream, expected: Option<&str>) -> io::Result<String> {
        stream.set_nodelay(true)?;
        // A peer that left the network without a word is noticed in about 25 s.
        let keepalive = TcpKeepalive::new().with_time(Duration::from_secs(10)).with_interval(Duration::from_secs(5)).with_retries(3);
        SockRef::from(&*stream).set_tcp_keepalive(&keepalive)?;
        let announced = self.state().session(session_id).map(|s| announce(&s.tags)).ok_or(ErrorKind::NotConnected)?;
        let (peer, announced) = timeout(HELLO_TIMEOUT, async {
            frame::write_hello(stream, &self.name, &announced).await?;
            frame::read_hello(stream).await
        })
        .await??;
        let right = expected.map_or(peer < self.name, |expected| peer == expected);
        let shared = self.state().session(session_id).is_some_and(|s| matches(&announced, &s.tags));
        if right && shared {
            Ok(peer)
        } else {
            Err(ErrorKind::ConnectionRefused.into())
        }
    }
}

/// A connection in the list of peers.
struct Connected {
    shared: Arc<Shared>,
    peer: String,
    id: u64,
}

impl Drop for Connected {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        // Not if a newer connection has taken its place.
        if state.peers.get(&self.peer).is_none_or(|p| p.id != self.id) {
            return;
        }
        state.peers.remove(&self.peer);
        drop(state);
        let event = LanEvent::Disconnected { peer: std::mem::take(&mut self.peer) };
        if let Err(mpsc::error::TrySendError::Full(event)) = self.shared.events.try_send(event) {
            let events = self.shared.events.clone();
            if let Ok(runtime) = Handle::try_current() {
                runtime.spawn(async move { events.send(event).await });
            }
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
