//! Virtual devices of QEMU and other virtual machine monitors: a network card
//! and a source of randomness.

use core::ptr::NonNull;

use clos_net::phy::{self, DeviceCapabilities, Medium};
use virtio_drivers::device::net::VirtIONet;
use virtio_drivers::device::rng::VirtIORng;
use virtio_drivers::transport::DeviceType;
use virtio_drivers::transport::pci::{PciTransport, virtio_device_type};
use virtio_drivers::{BufferDirection, Hal, PhysAddr};

use super::pci;
use crate::log;
use crate::memory::device;

/// Largest packet, including the Ethernet header.
const PACKET: usize = 1514;
/// Packets that can wait on the card until CLOS looks at them.
const QUEUE: usize = 64;

struct Memory;

// SAFETY: allocations are exclusive, zeroed and aligned to pages; registers are
// mapped once for each request, and `physical_address` insists on buffers that
// are consecutive in physical memory.
unsafe impl Hal for Memory {
    fn dma_alloc(pages: usize, _: BufferDirection, _: bool) -> (PhysAddr, NonNull<u8>) {
        device::allocate(pages).expect("not enough memory for a device")
    }

    unsafe fn dma_dealloc(physical: PhysAddr, _: NonNull<u8>, pages: usize, _: bool) -> i32 {
        device::free(physical, pages);
        0
    }

    unsafe fn mmio_phys_to_virt(physical: PhysAddr, size: usize) -> NonNull<u8> {
        device::map_registers(physical, size)
    }

    unsafe fn share(buffer: NonNull<[u8]>, _: BufferDirection, _: bool) -> PhysAddr {
        device::physical_address(buffer.cast::<u8>().as_ptr() as u64, buffer.len())
    }

    // The device used the buffer in place, so there is nothing to copy back.
    unsafe fn unshare(_: PhysAddr, _: NonNull<[u8]>, _: BufferDirection, _: bool) {}
}

/// The first device of a kind.
fn find(kind: DeviceType) -> Option<PciTransport> {
    let mut root = pci::root();
    let (function, _) =
        pci::devices(&root).find(|(_, info)| virtio_device_type(info) == Some(kind))?;
    pci::enable(&mut root, function);
    // SAFETY: called once for each kind, during boot, so there is one driver
    // for the device.
    let transport = unsafe { PciTransport::new::<Memory, _>(&mut root, function) };
    transport
        .inspect_err(|error| log!("pci", "{kind:?} at {function}: {error}"))
        .ok()
}

/// Asks the random number device for bytes. Returns whether it filled all.
pub fn read_random(buffer: &mut [u8]) -> bool {
    let Some(transport) = find(DeviceType::EntropySource) else {
        return false;
    };
    let Ok(mut device) = VirtIORng::<Memory, _>::new(transport) else {
        return false;
    };
    let mut filled = 0;
    while filled < buffer.len() {
        match device.request_entropy(&mut buffer[filled..]) {
            Ok(length) if length > 0 => filled += length,
            _ => return false,
        }
    }
    true
}

pub struct NetworkCard(VirtIONet<Memory, PciTransport, QUEUE>);

impl NetworkCard {
    pub fn find() -> Option<Self> {
        let transport = find(DeviceType::Network)?;
        let mut card = VirtIONet::new(transport, 2048)
            .inspect_err(|error| log!("net", "the network card does not start: {error}"))
            .ok()?;
        // CLOS looks for packets by itself, several hundred times per second.
        card.disable_interrupts();
        Some(Self(card))
    }

    pub fn mac_address(&self) -> [u8; 6] {
        self.0.mac_address()
    }
}

pub struct Received(alloc::vec::Vec<u8>);

impl phy::RxToken for Received {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

pub struct Sender<'a>(&'a mut NetworkCard);

impl phy::TxToken for Sender<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        let card = &mut self.0.0;
        let mut buffer = card.new_tx_buffer(length);
        let result = f(buffer.packet_mut());
        // A packet that is lost here is sent again like any other.
        let _ = card.send(buffer);
        result
    }
}

impl phy::Device for NetworkCard {
    type RxToken<'a> = Received;
    type TxToken<'a> = Sender<'a>;

    fn receive(&mut self, _: clos_net::Instant) -> Option<(Received, Sender<'_>)> {
        let buffer = self.0.receive().ok()?;
        let packet = buffer.packet().to_vec();
        // Without this the card would run out of buffers.
        let _ = self.0.recycle_rx_buffer(buffer);
        Some((Received(packet), Sender(self)))
    }

    fn transmit(&mut self, _: clos_net::Instant) -> Option<Sender<'_>> {
        self.0.can_send().then_some(Sender(self))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.max_transmission_unit = PACKET;
        capabilities.medium = Medium::Ethernet;
        capabilities
    }
}
