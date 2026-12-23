//! DNS-SD with the crate `mdns-sd`, which speaks mDNS itself.

use std::future::Future;
use std::io;
use std::net::{SocketAddr, SocketAddrV6};
use std::pin::Pin;

use mdns_sd::{ResolvedService, ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo};
use tokio::sync::mpsc;

/// The DNS-SD service type.
pub const SERVICE_TYPE: &str = "_circle-lan._tcp";

/// A device in the network, as last announced.
#[derive(Clone, Debug, PartialEq)]
pub struct Service {
    /// The instance name.
    pub instance: String,
    /// Where it may be reached, the most likely first.
    pub addresses: Vec<SocketAddr>,
    pub announced: String,
}

#[derive(Debug, PartialEq)]
pub enum Found {
    /// New or changed.
    Service(Service),
    /// This instance is gone.
    Gone(String),
}

pub trait Discovery: Send {
    /// Announces the device, also again with other tags, and reports every
    /// device in the network. A new call ends the previous report.
    fn start(&mut self, name: &str, port: u16, announced: &str) -> io::Result<mpsc::Receiver<Found>>;

    /// Ends both. The future ends when the others have been told.
    fn stop(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

#[derive(Default)]
pub struct Mdns {
    daemon: Option<ServiceDaemon>,
}

fn domain() -> String {
    format!("{SERVICE_TYPE}.local.")
}

fn service(resolved: &ResolvedService) -> Service {
    let mut addresses: Vec<SocketAddr> = resolved
        .addresses
        .iter()
        .filter_map(|address| match address {
            ScopedIp::V4(v4) => Some((*v4.addr(), resolved.port).into()),
            ScopedIp::V6(v6) => {
                // Only a link-local address depends on the interface.
                let scope = if v6.addr().is_unicast_link_local() { v6.scope_id().index } else { 0 };
                Some(SocketAddrV6::new(*v6.addr(), resolved.port, 0, scope).into())
            }
            _ => None,
        })
        .collect();
    // Loopback addresses come from the same computer.
    addresses.sort_by_key(|a| (a.ip().is_loopback(), a.is_ipv6(), *a));
    Service {
        instance: mdns_sd::instance_name_unescaped(&resolved.fullname),
        addresses,
        announced: resolved.txt_properties.get_property_val_str("t").unwrap_or_default().to_string(),
    }
}

impl Discovery for Mdns {
    fn start(&mut self, name: &str, port: u16, announced: &str) -> io::Result<mpsc::Receiver<Found>> {
        let daemon = match &self.daemon {
            Some(daemon) => daemon,
            None => self.daemon.insert(ServiceDaemon::new().map_err(io::Error::other)?),
        };
        // The host name is the random name too: that of the computer is private.
        let info = ServiceInfo::new(&domain(), name, &format!("{name}.local."), "", port, &[("t", announced)][..])
            .map_err(io::Error::other)?
            .enable_addr_auto();
        daemon.register(info).map_err(io::Error::other)?;
        // Another call replaces the previous one and reports everything known again.
        let events = daemon.browse(&domain()).map_err(io::Error::other)?;
        let (found, receiver) = mpsc::channel(64);
        tokio::spawn(async move {
            while let Ok(event) = events.recv_async().await {
                let sent = match event {
                    ServiceEvent::ServiceResolved(resolved) => found.send(Found::Service(service(&resolved))).await,
                    ServiceEvent::ServiceRemoved(_, fullname) => found.send(Found::Gone(mdns_sd::instance_name_unescaped(&fullname))).await,
                    _ => Ok(()),
                };
                if sent.is_err() {
                    break;
                }
            }
        });
        Ok(receiver)
    }

    fn stop(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let ended = self.daemon.take().and_then(|daemon| daemon.shutdown().ok());
        Box::pin(async move {
            if let Some(ended) = ended {
                let _ = ended.recv_async().await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::net::{TcpListener, TcpStream};
    use tokio::time::timeout;

    use super::*;

    /// In the real network of this computer: discovery alone, and whether an
    /// announced address can be reached.
    #[tokio::test]
    async fn a_service_is_found_with_an_address_that_works() {
        let (mut a, mut b) = (Mdns::default(), Mdns::default());
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let tag = format!("discovery-{}", std::process::id());
        let mut found = a.start("cc-00000001", 9, "other").unwrap();
        let _b_found = b.start("cc-00000002", listener.local_addr().unwrap().port(), &tag).unwrap();
        let mut seen = Vec::new();
        let mut reached = false;
        let _ = timeout(Duration::from_secs(20), async {
            while !reached {
                let event = found.recv().await.unwrap();
                if let Found::Service(service) = &event {
                    if service.announced == tag {
                        for address in &service.addresses {
                            let result = timeout(Duration::from_secs(2), TcpStream::connect(address)).await;
                            reached |= matches!(result, Ok(Ok(_)));
                            seen.push(format!("{address}: {result:?}"));
                        }
                    }
                }
                seen.push(format!("{event:?}"));
            }
        })
        .await;
        let status = a.daemon.as_ref().unwrap().status().unwrap().recv_async().await;
        assert!(reached, "seen: {seen:#?}, {status:#?}");
        a.stop().await;
        b.stop().await;
    }
}
