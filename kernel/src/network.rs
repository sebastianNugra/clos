//! Connects the network card, the protocols and the keys for AI services.

use alloc::format;
use alloc::string::ToString;
use core::net::Ipv4Addr;

use clos_core::credentials::{Credentials, MAX_LENGTH, Secret};
use clos_core::grants::{Credential, is_public};
use clos_core::system::NetworkInfo;
use clos_net::{FixedHost, Network};

use crate::arch::timer;
use crate::boot::BootInfo;
use crate::drivers::fw_cfg;
use crate::drivers::virtio::NetworkCard;
use crate::{log, random};

pub type Link = Network<NetworkCard>;

/// Finds the network card and starts to ask for an address.
pub fn start(info: &BootInfo) -> Result<Link, &'static str> {
    let card = NetworkCard::find().ok_or("no network card that CLOS knows")?;
    let mut seed = [0; 8];
    random::fill(&mut seed).map_err(|_| "no secure source of randomness")?;
    let mac = card.mac_address();
    let seed = u64::from_le_bytes(seed);
    let mut network = Network::new(card, mac, seed, is_public, timer::uptime_ms());
    if let Some(host) = info.option("clos.test.host").and_then(fixed_host) {
        log!("net", "for tests, {} leads to {}", host.name, host.address);
        network.add_fixed_host(host);
    }
    Ok(network)
}

/// Parses `name=address:port`.
fn fixed_host(text: &str) -> Option<FixedHost> {
    let (name, target) = text.split_once('=')?;
    let (address, port) = target.split_once(':')?;
    Some(FixedHost {
        name: name.to_string(),
        address: address.parse::<Ipv4Addr>().ok()?,
        port: port.parse().ok()?,
    })
}

/// Reads the keys that were passed to the virtual machine.
pub fn credentials() -> Credentials {
    let mut credentials = Credentials::default();
    for which in Credential::ALL {
        let Some(content) = fw_cfg::read_file(which.file(), MAX_LENGTH) else {
            continue;
        };
        match Secret::from_file(content) {
            Some(secret) => {
                credentials.add(which, secret);
                log!("keys", "found a key: {which:?}");
            }
            None => log!("keys", "ignored a file that is not a key: {which:?}"),
        }
    }
    credentials
}

/// Describes the network for people.
pub fn describe(network: &Link) -> NetworkInfo {
    let [a, b, c, d, e, f] = network.mac();
    let lease = network.lease();
    NetworkInfo {
        card: "virtio",
        hardware_address: format!("{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}"),
        address: lease.map(|lease| format!("{}/{}", lease.address, lease.prefix)),
        gateway: lease.and_then(|lease| Some(lease.gateway?.to_string())),
        name_server: lease.and_then(|lease| Some(lease.name_servers.first()?.to_string())),
    }
}
