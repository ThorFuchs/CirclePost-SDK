//! The discovery of this crate as a program, for tests of other carriers
//! that have none on a computer: `dns-sd NAME PORT TAGS` announces a device
//! and prints a line "NAME ADDRESS PORT TAGS" for every address of every
//! device it finds. Ends with its standard input.

use std::io::Read;

use circlepost_lan::SERVICE_TYPE;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [name, port, tags] = &arguments[..] else { return Err("usage: dns-sd NAME PORT TAGS".into()) };
    let domain = format!("{SERVICE_TYPE}.local.");
    let daemon = ServiceDaemon::new()?;
    let own = ServiceInfo::new(&domain, name, &format!("{name}.local."), "", port.parse()?, &[("t", tags)][..])?;
    daemon.register(own.enable_addr_auto())?;
    let events = daemon.browse(&domain)?;
    std::thread::spawn(move || {
        while let Ok(event) = events.recv() {
            let ServiceEvent::ServiceResolved(found) = event else { continue };
            let instance = mdns_sd::instance_name_unescaped(&found.fullname);
            for address in found.get_addresses_v4() {
                println!("{instance} {address} {} {}", found.port, found.txt_properties.get_property_val_str("t").unwrap_or_default());
            }
        }
    });
    std::io::stdin().read_to_end(&mut Vec::new())?;
    daemon.shutdown()?.recv()?;
    Ok(())
}
