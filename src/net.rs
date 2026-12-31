use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

use alloc::boxed::Box;
use alloc::vec;
use log::info;
use managed::ManagedSlice;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp::{Socket as TcpSocket, State};
pub use smoltcp::socket::udp::Socket as UdpSocket;
use smoltcp::socket::udp::{PacketBuffer, PacketMetadata};
use smoltcp::time::Instant;
use smoltcp::wire::{EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Address};
use spin::Mutex;
use virtio_drivers::device::net::{TxBuffer, VirtIONet};
use virtio_drivers::transport::DeviceType;
use virtio_drivers::transport::pci::PciTransport;

use crate::arch::hal::SegnisHal;
use crate::arch::pci;
use crate::arch::time;

const QUEUE_SIZE: usize = 16;
const BUF_LEN: usize = 1536;
const TCP_PORT: u16 = 12345;
const UDP_PORT: u16 = 12346;
const ANNOUNCE_PORT: u16 = 12347;
const ANNOUNCE_PAYLOAD: &[u8] = b"hello from segnis\n";

type Net = VirtIONet<SegnisHal, PciTransport, QUEUE_SIZE>;

struct NetCell(UnsafeCell<Option<Net>>);

unsafe impl Sync for NetCell {}

static DEVICE: NetCell = NetCell(UnsafeCell::new(None));
pub static NET: Mutex<Option<NetState>> = Mutex::new(None);
static TCP_EXCHANGED: AtomicBool = AtomicBool::new(false);
static UDP_EXCHANGED: AtomicBool = AtomicBool::new(false);
static ANNOUNCED: AtomicBool = AtomicBool::new(false);

pub struct NetState {
    iface: Interface,
    pub sockets: SocketSet<'static>,
    tcp_handle: SocketHandle,
    kernel_udp_handle: SocketHandle,
    announce_handle: SocketHandle,
}

pub fn init() -> bool {
    let Some(transport) = pci::scan_all(DeviceType::Network).into_iter().next() else {
        return false;
    };
    let net = match Net::new(transport, BUF_LEN) {
        Ok(net) => net,
        Err(err) => {
            log::error!("net: driver init failed: {err:?}");
            return false;
        }
    };
    let mac = net.mac_address();
    unsafe { *DEVICE.0.get() = Some(net) };
    let mut iface = Interface::new(
        Config::new(HardwareAddress::Ethernet(EthernetAddress(mac))),
        &mut SmoltcpDev,
        Instant::from_millis(0),
    );
    iface.update_ip_addrs(|addrs| {
        addrs
            .push(IpCidr::new(IpAddress::v4(10, 0, 2, 15), 24))
            .expect("ip address");
    });
    iface
        .routes_mut()
        .add_default_ipv4_route(Ipv4Address::new(10, 0, 2, 2))
        .expect("default route");
    let mut sockets = SocketSet::new(vec![]);
    let tcp_handle = sockets.add(TcpSocket::new(
        ManagedSlice::Owned(vec![0u8; 4096]),
        ManagedSlice::Owned(vec![0u8; 4096]),
    ));
    let _ = sockets.get_mut::<TcpSocket>(tcp_handle).listen(TCP_PORT);
    let kernel_udp_handle = sockets.add(new_udp_socket());
    let _ = sockets
        .get_mut::<UdpSocket>(kernel_udp_handle)
        .bind(UDP_PORT);
    let announce_handle = sockets.add(new_udp_socket());
    let _ = sockets
        .get_mut::<UdpSocket>(announce_handle)
        .bind(ANNOUNCE_PORT);
    *NET.lock() = Some(NetState {
        iface,
        sockets,
        tcp_handle,
        kernel_udp_handle,
        announce_handle,
    });
    info!("net: state ready, tcp {TCP_PORT} udp {UDP_PORT}");
    info!(
        "net: virtio-net ready, mac {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    );
    true
}

pub fn present() -> bool {
    unsafe { (*DEVICE.0.get()).is_some() }
}

pub fn new_udp_socket() -> UdpSocket<'static> {
    UdpSocket::new(
        PacketBuffer::new(vec![PacketMetadata::EMPTY; 8], vec![0u8; 4096]),
        PacketBuffer::new(vec![PacketMetadata::EMPTY; 8], vec![0u8; 4096]),
    )
}

pub fn add_socket(socket: UdpSocket<'static>) -> SocketHandle {
    let mut net = NET.lock();
    let state = net.as_mut().expect("net state");
    state.sockets.add(socket)
}

pub fn remove_socket(handle: SocketHandle) {
    let mut net = NET.lock();
    let state = net.as_mut().expect("net state");
    state.sockets.remove(handle);
}

pub fn exchanged() -> bool {
    TCP_EXCHANGED.load(Ordering::Relaxed) && UDP_EXCHANGED.load(Ordering::Relaxed)
}

pub fn tcp_exchanged() -> bool {
    TCP_EXCHANGED.load(Ordering::Relaxed)
}

pub fn udp_exchanged() -> bool {
    UDP_EXCHANGED.load(Ordering::Relaxed)
}

struct SmoltcpDev;

struct NetRxToken {
    data: Box<[u8]>,
}

struct NetTxToken;

impl Device for SmoltcpDev {
    type RxToken<'a> = NetRxToken;
    type TxToken<'a> = NetTxToken;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let net = unsafe { &mut *DEVICE.0.get() };
        let slot = net.as_mut()?;
        if !slot.can_recv() {
            return None;
        }
        let rx_buf = slot.receive().ok()?;
        let data: Box<[u8]> = Box::from(rx_buf.packet());
        if let Err(err) = slot.recycle_rx_buffer(rx_buf) {
            log::error!("net: rx recycle failed: {err:?}");
        }
        Some((NetRxToken { data }, NetTxToken))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        Some(NetTxToken)
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = 1500;
        caps
    }
}

impl RxToken for NetRxToken {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.data)
    }
}

impl TxToken for NetTxToken {
    fn consume<D, F>(self, len: usize, f: F) -> D
    where
        F: FnOnce(&mut [u8]) -> D,
    {
        let mut buffer = vec![0u8; len];
        let result = f(&mut buffer);
        let net = unsafe { &mut *DEVICE.0.get() };
        if let Some(slot) = net.as_mut()
            && slot.can_send()
        {
            let _ = slot.send(TxBuffer::from(&buffer));
        }
        result
    }
}

pub fn worker() -> ! {
    info!("net: worker up, tcp {TCP_PORT} udp {UDP_PORT}");
    let mut last_announce = 0u64;
    loop {
        let now = Instant::from_millis((time::ticks() as i64) * 10);
        {
            let mut net = NET.lock();
            let Some(state) = net.as_mut() else {
                time::sleep_ticks(1);
                continue;
            };
            state.iface.poll(now, &mut SmoltcpDev, &mut state.sockets);
            serve_tcp(state);
            serve_udp(state);
            if time::ticks() - last_announce >= 20 {
                let udp = state.sockets.get_mut::<UdpSocket>(state.announce_handle);
                if udp.can_send()
                    && udp
                        .send_slice(
                            ANNOUNCE_PAYLOAD,
                            IpEndpoint::new(IpAddress::v4(10, 0, 2, 2), ANNOUNCE_PORT),
                        )
                        .is_ok()
                {
                    if !ANNOUNCED.swap(true, Ordering::Relaxed) {
                        info!("udp announce ok");
                    }
                    last_announce = time::ticks();
                }
            }
        }
        time::sleep_ticks(1);
    }
}

fn serve_tcp(state: &mut NetState) {
    let sockets = &mut state.sockets;
    let handle = state.tcp_handle;
    let tcp = sockets.get_mut::<TcpSocket>(handle);
    match tcp.state() {
        State::Closed | State::CloseWait => {
            if tcp.state() == State::CloseWait {
                tcp.close();
            }
            let _ = tcp.listen(TCP_PORT);
        }
        State::Established => {
            while tcp.can_recv() {
                let mut echo_buf = [0u8; 1024];
                let received = tcp.recv_slice(&mut echo_buf).unwrap_or(0);
                if received == 0 {
                    break;
                }
                let _ = tcp.send_slice(&echo_buf[..received]);
                if !TCP_EXCHANGED.swap(true, Ordering::Relaxed) {
                    info!("tcp echo ok");
                }
            }
        }
        _ => {}
    }
}

fn serve_udp(state: &mut NetState) {
    let udp = state.sockets.get_mut::<UdpSocket>(state.kernel_udp_handle);
    if udp.can_recv()
        && let Ok((_data, _meta)) = udp.recv()
        && !UDP_EXCHANGED.swap(true, Ordering::Relaxed)
    {
        info!("udp recv ok");
    }
}
