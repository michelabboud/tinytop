//! Looks for a hub on the local network (mDNS).

use std::{net::IpAddr, time::Duration};

use mdns_sd::{ServiceDaemon, ServiceEvent};

use crate::{DISCOVERY_PIN, DISCOVERY_SERVICE, discovery_pin};

const LISTEN: Duration = Duration::from_secs(3);

/// Where a hub with one of these fingerprints says it is. Anyone on the network
/// can say so: the caller must still check the certificate.
pub async fn find(pins: &[String]) -> Option<(String, u16)> {
    let daemon = Daemon(ServiceDaemon::new().ok()?);
    tokio::time::timeout(LISTEN, listen(&daemon.0, pins))
        .await
        .ok()
        .flatten()
}

/// Ends its thread also when the search is given up half-way.
struct Daemon(ServiceDaemon);

impl Drop for Daemon {
    fn drop(&mut self) {
        // An error means that it has already ended.
        let _ = self.0.shutdown();
    }
}

async fn listen(daemon: &ServiceDaemon, pins: &[String]) -> Option<(String, u16)> {
    let events = daemon.browse(DISCOVERY_SERVICE).ok()?;
    while let Ok(event) = events.recv_async().await {
        let ServiceEvent::ServiceResolved(service) = event else {
            continue;
        };
        let is_ours = service
            .get_property_val_str(DISCOVERY_PIN)
            .is_some_and(|said| pins.iter().any(|pin| discovery_pin(pin) == said));
        if !is_ours {
            continue;
        }
        let mut addresses: Vec<IpAddr> = service
            .get_addresses()
            .iter()
            .map(|address| address.to_ip_addr())
            // An address that needs an interface name can't be saved.
            .filter(|address| !matches!(address, IpAddr::V6(v6) if v6.is_unicast_link_local()))
            .collect();
        // IPv4 first: it is what most home networks can reach.
        addresses.sort_by_key(|address| (address.is_loopback(), address.is_ipv6(), *address));
        if let Some(address) = addresses.first() {
            return Some((address.to_string(), service.get_port()));
        }
    }
    None
}
