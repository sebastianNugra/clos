//! The network of CLOS: one interface, configured by DHCP, with one outgoing
//! connection at a time.
//!
//! `smoltcp` implements the protocols. Nothing here blocks: operations that need
//! time return `None` until they are done and are simply called again. There are
//! no listening sockets, so nobody can connect to CLOS.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::net::Ipv4Addr;

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::Device;
use smoltcp::socket::{dhcpv4, dns, tcp};
use smoltcp::time::Duration;
use smoltcp::wire::{DnsQueryType, EthernetAddress, HardwareAddress, IpAddress, IpCidr, Ipv4Cidr};

pub use smoltcp::{phy, time::Instant};

/// How long to wait for an address, for a name and for a server to answer.
const CONNECT_TIMEOUT_MS: u64 = 20_000;
/// How long a server can stay silent. Models may think for a while, but they
/// send signs of life in the meantime.
const SILENCE_TIMEOUT_MS: u64 = 120_000;
const BUFFER: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetError {
    /// The network did not give this machine an address.
    NoAddress,
    UnknownHost,
    /// The name leads to an address that must not be used.
    Forbidden,
    /// The server refused the connection or broke it.
    Refused,
    TimedOut,
    NotConnected,
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NetError::NoAddress => "the network does not answer",
            NetError::UnknownHost => "there is no server with that name",
            NetError::Forbidden => "that name leads to a local address",
            NetError::Refused => "the server refused the connection",
            NetError::TimedOut => "the server does not answer",
            NetError::NotConnected => "there is no connection",
        })
    }
}

/// What the network told this machine about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Option<Ipv4Addr>,
    pub name_servers: Vec<Ipv4Addr>,
}

/// A name that leads to a fixed address, for tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedHost {
    pub name: String,
    pub address: Ipv4Addr,
    pub port: u16,
}

struct Lookup {
    host: String,
    query: Option<dns::QueryHandle>,
    deadline: u64,
}

enum State {
    Idle,
    Resolving(Lookup),
    Connecting { deadline: u64 },
    Open { last_heard: u64 },
}

pub struct Network<D: Device> {
    device: D,
    interface: Interface,
    sockets: SocketSet<'static>,
    dhcp: SocketHandle,
    dns: SocketHandle,
    tcp: SocketHandle,
    mac: [u8; 6],
    lease: Option<Lease>,
    state: State,
    lookup: Option<Lookup>,
    next_port: u16,
    /// Which addresses can be connected to.
    is_allowed: fn(Ipv4Addr) -> bool,
    fixed: Vec<FixedHost>,
}

fn instant(now_ms: u64) -> Instant {
    Instant::from_millis(now_ms as i64)
}

impl<D: Device> Network<D> {
    /// `seed` makes sequence numbers and ports hard to guess.
    pub fn new(
        mut device: D,
        mac: [u8; 6],
        seed: u64,
        is_allowed: fn(Ipv4Addr) -> bool,
        now_ms: u64,
    ) -> Self {
        let mut config = Config::new(HardwareAddress::Ethernet(EthernetAddress(mac)));
        config.random_seed = seed;
        let interface = Interface::new(config, &mut device, instant(now_ms));
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; BUFFER]),
            tcp::SocketBuffer::new(vec![0; BUFFER]),
        );
        // The timeout also ends connections that are merely quiet. Asking the
        // server for a sign of life now and then tells the two cases apart.
        socket.set_timeout(Some(Duration::from_secs(30)));
        socket.set_keep_alive(Some(Duration::from_secs(10)));
        let mut sockets = SocketSet::new(Vec::new());
        Self {
            dhcp: sockets.add(dhcpv4::Socket::new()),
            dns: sockets.add(dns::Socket::new(&[], vec![None, None])),
            tcp: sockets.add(socket),
            device,
            interface,
            sockets,
            mac,
            lease: None,
            state: State::Idle,
            lookup: None,
            next_port: 49152 + (seed >> 32) as u16 % 16000,
            is_allowed,
            fixed: Vec::new(),
        }
    }

    /// Makes a name lead to an address that is otherwise not allowed.
    pub fn add_fixed_host(&mut self, host: FixedHost) {
        self.fixed.push(host);
    }

    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }

    pub fn lease(&self) -> Option<&Lease> {
        self.lease.as_ref()
    }

    /// Sends and receives what is pending. Has to be called often. Returns
    /// whether the address changed.
    pub fn poll(&mut self, now_ms: u64) -> bool {
        self.interface
            .poll(instant(now_ms), &mut self.device, &mut self.sockets);
        let lease = match self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).poll() {
            None => return false,
            Some(dhcpv4::Event::Deconfigured) => None,
            Some(dhcpv4::Event::Configured(config)) => Some(Lease {
                address: config.address.address(),
                prefix: config.address.prefix_len(),
                gateway: config.router,
                name_servers: config.dns_servers.iter().copied().collect(),
            }),
        };
        let changed = self.lease != lease;
        self.configure(lease);
        changed
    }

    fn configure(&mut self, lease: Option<Lease>) {
        self.interface
            .update_ip_addrs(|addresses| addresses.clear());
        self.interface.routes_mut().remove_default_ipv4_route();
        let mut servers = Vec::new();
        if let Some(lease) = &lease {
            let own = IpCidr::Ipv4(Ipv4Cidr::new(lease.address, lease.prefix));
            self.interface.update_ip_addrs(|addresses| {
                // There is room, because the list was just emptied.
                let _ = addresses.push(own);
            });
            if let Some(gateway) = lease.gateway {
                let _ = self.interface.routes_mut().add_default_ipv4_route(gateway);
            }
            servers.extend(lease.name_servers.iter().copied().map(IpAddress::Ipv4));
        }
        // The socket has a fixed number of places for servers.
        servers.truncate(1);
        self.sockets
            .get_mut::<dns::Socket>(self.dns)
            .update_servers(&servers);
        self.lease = lease;
    }

    /// Finds the addresses of a name.
    pub fn lookup(&mut self, host: &str, now_ms: u64) -> Option<Result<Vec<Ipv4Addr>, NetError>> {
        let mut lookup = match self.lookup.take() {
            Some(lookup) if lookup.host == host => lookup,
            _ => Lookup::new(host, now_ms),
        };
        let result = self.resolve(&mut lookup, now_ms);
        if result.is_none() {
            self.lookup = Some(lookup);
        }
        result
    }

    /// Gives up on a lookup.
    pub fn cancel_lookup(&mut self) {
        if let Some(lookup) = self.lookup.take() {
            self.forget(&lookup);
        }
    }

    fn forget(&mut self, lookup: &Lookup) {
        if let Some(query) = lookup.query {
            self.sockets
                .get_mut::<dns::Socket>(self.dns)
                .cancel_query(query);
        }
    }

    fn resolve(
        &mut self,
        lookup: &mut Lookup,
        now_ms: u64,
    ) -> Option<Result<Vec<Ipv4Addr>, NetError>> {
        let expired = now_ms >= lookup.deadline;
        let Some(query) = lookup.query else {
            // The question can only be asked once there is an address.
            if self.lease.is_none() {
                return expired.then_some(Err(NetError::NoAddress));
            }
            let socket = self.sockets.get_mut::<dns::Socket>(self.dns);
            let context = self.interface.context();
            return match socket.start_query(context, &lookup.host, DnsQueryType::A) {
                Ok(query) => {
                    lookup.query = Some(query);
                    None
                }
                Err(_) => Some(Err(NetError::UnknownHost)),
            };
        };
        let socket = self.sockets.get_mut::<dns::Socket>(self.dns);
        match socket.get_query_result(query) {
            Ok(addresses) => {
                let found = addresses.iter().map(|IpAddress::Ipv4(address)| *address);
                Some(Ok(found.collect()))
            }
            Err(dns::GetQueryResultError::Failed) => Some(Err(NetError::UnknownHost)),
            Err(dns::GetQueryResultError::Pending) if expired => {
                socket.cancel_query(query);
                Some(Err(NetError::TimedOut))
            }
            Err(dns::GetQueryResultError::Pending) => None,
        }
    }

    /// Connects to a server. An older connection is closed first.
    pub fn connect(&mut self, host: &str, port: u16, now_ms: u64) -> Option<Result<(), NetError>> {
        match core::mem::replace(&mut self.state, State::Idle) {
            State::Resolving(mut lookup) if lookup.host == host => {
                let result = match self.fixed.iter().find(|fixed| fixed.name == host) {
                    Some(fixed) if self.lease.is_some() => Ok((fixed.address, fixed.port)),
                    _ => match self.resolve(&mut lookup, now_ms) {
                        None => {
                            self.state = State::Resolving(lookup);
                            return None;
                        }
                        Some(Ok(addresses)) => self.choose(&addresses).map(|a| (a, port)),
                        Some(Err(error)) => Err(error),
                    },
                };
                match result.and_then(|(address, port)| self.open(address, port)) {
                    Ok(()) => {
                        let deadline = now_ms + CONNECT_TIMEOUT_MS;
                        self.state = State::Connecting { deadline };
                        None
                    }
                    Err(error) => Some(Err(error)),
                }
            }
            State::Connecting { deadline } => {
                let socket = self.sockets.get_mut::<tcp::Socket>(self.tcp);
                if socket.may_send() {
                    self.state = State::Open { last_heard: now_ms };
                    return Some(Ok(()));
                }
                if !socket.is_active() {
                    return Some(Err(NetError::Refused));
                }
                if now_ms >= deadline {
                    socket.abort();
                    return Some(Err(NetError::TimedOut));
                }
                self.state = State::Connecting { deadline };
                None
            }
            other => {
                self.state = other;
                self.close();
                self.state = State::Resolving(Lookup::new(host, now_ms));
                None
            }
        }
    }

    fn choose(&self, addresses: &[Ipv4Addr]) -> Result<Ipv4Addr, NetError> {
        let allowed = addresses
            .iter()
            .find(|address| (self.is_allowed)(**address));
        match allowed {
            Some(address) => Ok(*address),
            None if addresses.is_empty() => Err(NetError::UnknownHost),
            None => Err(NetError::Forbidden),
        }
    }

    fn open(&mut self, address: Ipv4Addr, port: u16) -> Result<(), NetError> {
        self.next_port = if self.next_port == u16::MAX {
            49152
        } else {
            self.next_port + 1
        };
        self.sockets
            .get_mut::<tcp::Socket>(self.tcp)
            .connect(
                self.interface.context(),
                (IpAddress::Ipv4(address), port),
                self.next_port,
            )
            .map_err(|_| NetError::Refused)
    }

    /// Sends some of `data` and returns how much of it.
    pub fn send(&mut self, data: &[u8]) -> Option<Result<usize, NetError>> {
        if !matches!(self.state, State::Open { .. }) {
            return Some(Err(NetError::NotConnected));
        }
        let socket = self.sockets.get_mut::<tcp::Socket>(self.tcp);
        match socket.send_slice(data) {
            Ok(0) if !data.is_empty() => None,
            Ok(length) => Some(Ok(length)),
            Err(_) => Some(Err(NetError::Refused)),
        }
    }

    /// Receives up to a whole buffer. Zero bytes mean that the server has ended
    /// the connection properly.
    pub fn receive(&mut self, buffer: &mut [u8], now_ms: u64) -> Option<Result<usize, NetError>> {
        let State::Open { last_heard } = &mut self.state else {
            return Some(Err(NetError::NotConnected));
        };
        let socket = self.sockets.get_mut::<tcp::Socket>(self.tcp);
        match socket.recv_slice(buffer) {
            Ok(0) if now_ms >= *last_heard + SILENCE_TIMEOUT_MS => Some(Err(NetError::TimedOut)),
            Ok(0) => None,
            Ok(length) => {
                *last_heard = now_ms;
                Some(Ok(length))
            }
            Err(tcp::RecvError::Finished) => Some(Ok(0)),
            Err(tcp::RecvError::InvalidState) => Some(Err(NetError::Refused)),
        }
    }

    /// Starts to count the silence of the server from now on.
    pub fn expect_answer(&mut self, now_ms: u64) {
        if let State::Open { last_heard } = &mut self.state {
            *last_heard = now_ms;
        }
    }

    /// Ends the connection, or the attempt to make one.
    pub fn close(&mut self) {
        let state = core::mem::replace(&mut self.state, State::Idle);
        if let State::Resolving(lookup) = &state {
            self.forget(lookup);
        }
        self.sockets.get_mut::<tcp::Socket>(self.tcp).abort();
    }
}

impl Lookup {
    fn new(host: &str, now_ms: u64) -> Self {
        Self {
            host: host.to_string(),
            query: None,
            deadline: now_ms + CONNECT_TIMEOUT_MS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smoltcp::phy::{DeviceCapabilities, Medium, RxToken, TxToken};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    type Wire = Rc<RefCell<VecDeque<Vec<u8>>>>;

    /// One end of a cable.
    struct End {
        incoming: Wire,
        outgoing: Wire,
    }

    struct Received(Vec<u8>);
    struct Sender(Wire);

    impl RxToken for Received {
        fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
            f(&self.0)
        }
    }

    impl TxToken for Sender {
        fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
            let mut packet = vec![0; length];
            let result = f(&mut packet);
            self.0.borrow_mut().push_back(packet);
            result
        }
    }

    impl Device for End {
        type RxToken<'a> = Received;
        type TxToken<'a> = Sender;

        fn receive(&mut self, _: Instant) -> Option<(Received, Sender)> {
            let packet = self.incoming.borrow_mut().pop_front()?;
            Some((Received(packet), Sender(self.outgoing.clone())))
        }

        fn transmit(&mut self, _: Instant) -> Option<Sender> {
            Some(Sender(self.outgoing.clone()))
        }

        fn capabilities(&self) -> DeviceCapabilities {
            let mut capabilities = DeviceCapabilities::default();
            capabilities.max_transmission_unit = 1514;
            capabilities.medium = Medium::Ethernet;
            capabilities
        }
    }

    const SERVER: Ipv4Addr = Ipv4Addr::new(192, 168, 7, 1);

    struct World {
        now: u64,
        client: Network<End>,
        server: (End, Interface, SocketSet<'static>, SocketHandle),
    }

    impl World {
        fn new() -> Self {
            let (a, b) = (Wire::default(), Wire::default());
            let near = End {
                incoming: a.clone(),
                outgoing: b.clone(),
            };
            let mut far = End {
                incoming: b,
                outgoing: a,
            };
            let mut client = Network::new(near, [2, 0, 0, 0, 0, 1], 7 << 32, |_| true, 0);
            // The first event of DHCP is that there is no address yet.
            client.poll(0);
            client.configure(Some(Lease {
                address: Ipv4Addr::new(192, 168, 7, 2),
                prefix: 24,
                gateway: Some(SERVER),
                name_servers: vec![SERVER],
            }));
            client.add_fixed_host(FixedHost {
                name: "test.example".into(),
                address: SERVER,
                port: 8443,
            });
            let mac = EthernetAddress([2, 0, 0, 0, 0, 2]);
            let config = Config::new(HardwareAddress::Ethernet(mac));
            let mut interface = Interface::new(config, &mut far, instant(0));
            interface.update_ip_addrs(|addresses| {
                addresses.push(IpCidr::new(SERVER.into(), 24)).unwrap();
            });
            let mut socket = tcp::Socket::new(
                tcp::SocketBuffer::new(vec![0; 4096]),
                tcp::SocketBuffer::new(vec![0; 4096]),
            );
            socket.listen(8443).unwrap();
            let mut sockets = SocketSet::new(Vec::new());
            let handle = sockets.add(socket);
            Self {
                now: 0,
                client,
                server: (far, interface, sockets, handle),
            }
        }

        fn server(&mut self) -> &mut tcp::Socket<'static> {
            self.server.2.get_mut(self.server.3)
        }

        /// Repeats an operation while time passes.
        fn wait<T>(&mut self, mut f: impl FnMut(&mut Network<End>, u64) -> Option<T>) -> T {
            loop {
                let (device, interface, sockets, _) = &mut self.server;
                interface.poll(instant(self.now), device, sockets);
                self.client.poll(self.now);
                if let Some(result) = f(&mut self.client, self.now) {
                    return result;
                }
                self.now += 10;
                assert!(self.now < 1_000_000, "it takes forever");
            }
        }

        fn connect(&mut self) -> Result<(), NetError> {
            self.wait(|client, now| client.connect("test.example", 443, now))
        }

        fn pause(&mut self, ms: u64) {
            let end = self.now + ms;
            self.wait(|_, now| (now >= end).then_some(()));
        }
    }

    #[test]
    fn data_goes_both_ways_and_the_end_is_seen() {
        let mut world = World::new();
        assert_eq!(world.connect(), Ok(()));
        let sent = world.wait(|client, _| client.send(b"question"));
        assert_eq!(sent, Ok(8));
        world.pause(100);
        let mut buffer = [0; 100];
        let length = world.server().recv_slice(&mut buffer).unwrap();
        assert_eq!(&buffer[..length], b"question");
        world.server().send_slice(b"answer").unwrap();
        world.server().close();
        let length = world
            .wait(|client, now| client.receive(&mut buffer, now))
            .unwrap();
        assert_eq!(&buffer[..length], b"answer");
        assert_eq!(
            world.wait(|client, now| client.receive(&mut buffer, now)),
            Ok(0)
        );
    }

    #[test]
    fn a_broken_connection_is_not_a_proper_end() {
        let mut world = World::new();
        world.connect().unwrap();
        world.server().abort();
        let result = world.wait(|client, now| client.receive(&mut [0; 10], now));
        assert_eq!(result, Err(NetError::Refused));
    }

    #[test]
    fn refusal_and_silence_are_told_apart() {
        let mut world = World::new();
        world.server().close();
        assert_eq!(world.connect(), Err(NetError::Refused));

        let mut world = World::new();
        world.connect().unwrap();
        let start = world.now;
        let result = world.wait(|client, now| client.receive(&mut [0; 10], now));
        assert_eq!(result, Err(NetError::TimedOut));
        assert!(world.now - start >= SILENCE_TIMEOUT_MS);

        let mut world = World::new();
        // Nobody has this address.
        world.client.fixed[0].address = Ipv4Addr::new(192, 168, 7, 99);
        assert_eq!(world.connect(), Err(NetError::TimedOut));
    }

    #[test]
    fn connections_can_be_made_again() {
        let mut world = World::new();
        for _ in 0..3 {
            assert_eq!(world.connect(), Ok(()));
            world.client.close();
            assert_eq!(world.client.send(b"x"), Some(Err(NetError::NotConnected)));
            world.pause(200);
            world.server().abort();
            world.server().listen(8443).unwrap();
        }
    }

    #[test]
    fn without_an_address_everything_fails_in_time() {
        let mut world = World::new();
        world.client.configure(None);
        assert_eq!(world.connect(), Err(NetError::NoAddress));
        let result = world.wait(|client, now| client.lookup("a.example", now));
        assert_eq!(result, Err(NetError::NoAddress));
    }

    #[test]
    fn an_unanswered_question_times_out() {
        let mut world = World::new();
        let result = world.wait(|client, now| client.lookup("a.example", now));
        assert!(matches!(
            result,
            Err(NetError::TimedOut | NetError::UnknownHost)
        ));
    }

    #[test]
    fn forbidden_addresses_are_not_chosen() {
        let mut world = World::new();
        world.client.is_allowed = |address| address.octets()[0] != 10;
        let (local, public) = (Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(1, 2, 3, 4));
        assert_eq!(world.client.choose(&[local, public]), Ok(public));
        assert_eq!(world.client.choose(&[local]), Err(NetError::Forbidden));
        assert_eq!(world.client.choose(&[]), Err(NetError::UnknownHost));
    }
}
