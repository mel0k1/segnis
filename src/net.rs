use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

use alloc::boxed::Box;
use alloc::vec;
use log::info;
use managed::ManagedSlice;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
pub use smoltcp::socket::tcp::State as TcpState;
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
const DHCP_SERVER_PORT: u16 = 67;
const DHCP_CLIENT_PORT: u16 = 68;
const ANNOUNCE_PAYLOAD: &[u8] = b"hello from segnis\n";

type Net = VirtIONet<SegnisHal, PciTransport, QUEUE_SIZE>;

struct NetCell(UnsafeCell<Option<Net>>);

unsafe impl Sync for NetCell {}

static DEVICE: NetCell = NetCell(UnsafeCell::new(None));
pub static NET: Mutex<Option<NetState>> = Mutex::new(None);
static TCP_EXCHANGED: AtomicBool = AtomicBool::new(false);
static UDP_EXCHANGED: AtomicBool = AtomicBool::new(false);
static ANNOUNCED: AtomicBool = AtomicBool::new(false);
static DHCP_DONE: AtomicBool = AtomicBool::new(false);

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

pub fn swap_socket(fd: u64, old: SocketHandle, _fresh: SocketHandle) {
    let _ = fd;
    let mut net = NET.lock();
    let state = net.as_mut().expect("net state");
    state.sockets.remove(old);
}

pub fn remove_socket(handle: SocketHandle) {
    let mut net = NET.lock();
    let state = net.as_mut().expect("net state");
    state.sockets.remove(handle);
}

pub fn new_tcp_socket() -> TcpSocket<'static> {
    TcpSocket::new(
        ManagedSlice::Owned(vec![0u8; 65536]),
        ManagedSlice::Owned(vec![0u8; 65536]),
    )
}

pub fn add_tcp_socket(socket: TcpSocket<'static>) -> SocketHandle {
    let mut net = NET.lock();
    let state = net.as_mut().expect("net state");
    state.sockets.add(socket)
}

pub fn with_tcp<R>(
    handle: SocketHandle,
    f: impl FnOnce(&mut TcpSocket, &mut Interface) -> R,
) -> Option<R> {
    let mut net = NET.lock();
    let state = net.as_mut().expect("net state");
    let result = {
        let socket = state.sockets.get_mut::<TcpSocket>(handle);
        let iface = &mut state.iface;
        f(socket, iface)
    };
    Some(result)
}

pub fn with_tcp_state<R>(
    handle: SocketHandle,
    f: impl FnOnce(&mut TcpSocket) -> Option<R>,
) -> Option<R> {
    let mut net = NET.lock();
    let state = net.as_mut().expect("net state");
    let socket = state.sockets.get_mut::<TcpSocket>(handle);
    f(socket)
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

fn apply_address(
    state: &mut NetState,
    ip: Ipv4Address,
    subnet: Ipv4Address,
    router: Option<Ipv4Address>,
) {
    let prefix = subnet
        .octets()
        .iter()
        .take_while(|&&byte| byte == 0xff)
        .count()
        * 8;
    let mut addr_count = 0usize;
    state.iface.update_ip_addrs(|addrs| {
        addrs.clear();
        let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(ip), prefix as u8));
        addr_count = addrs.len();
    });
    if let Some(gateway) = router {
        let _ = state.iface.routes_mut().add_default_ipv4_route(gateway);
    }
    let _ = addr_count;
}

fn build_dhcp_packet(
    buf: &mut [u8],
    mac: [u8; 6],
    xid: u32,
    request: Option<Ipv4Address>,
    server: Option<Ipv4Address>,
) -> usize {
    buf[..240].fill(0);
    buf[0] = 1;
    buf[1] = 1;
    buf[2] = 6;
    buf[3] = 0;
    buf[4..8].copy_from_slice(&xid.to_be_bytes());
    buf[10..12].copy_from_slice(&0x8000u16.to_be_bytes());
    buf[28..34].copy_from_slice(&mac);
    buf[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
    let mut w = 240usize;
    buf[w] = 53;
    buf[w + 1] = 1;
    buf[w + 2] = if request.is_some() { 3 } else { 1 };
    w += 3;
    if let Some(ip) = request {
        buf[w] = 50;
        buf[w + 1] = 4;
        buf[w + 2..w + 6].copy_from_slice(&ip.octets());
        w += 6;
    }
    if let Some(ip) = server {
        buf[w] = 54;
        buf[w + 1] = 4;
        buf[w + 2..w + 6].copy_from_slice(&ip.octets());
        w += 6;
    }
    buf[w] = 55;
    buf[w + 1] = 3;
    buf[w + 2..w + 5].copy_from_slice(&[1, 3, 6]);
    w += 5;
    buf[w] = 255;
    w += 1;
    w
}

fn parse_dhcp_reply(
    buf: &[u8],
    mac: [u8; 6],
    xid: u32,
) -> Option<(u8, Ipv4Address, Option<Ipv4Address>, Option<Ipv4Address>)> {
    if buf.len() < 240 || buf[0] != 2 {
        return None;
    }
    let reply_xid = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if reply_xid != xid {
        return None;
    }
    if buf[236..240] != [0x63, 0x82, 0x53, 0x63] {
        return None;
    }
    let yiaddr = Ipv4Address::from([buf[16], buf[17], buf[18], buf[19]]);
    let mut message_type = 0u8;
    let mut router = None;
    let mut server = None;
    let mut w = 240usize;
    while w + 2 <= buf.len() {
        let code = buf[w];
        if code == 0 {
            w += 1;
            continue;
        }
        if code == 255 {
            break;
        }
        let length = buf[w + 1] as usize;
        if w + 2 + length > buf.len() {
            break;
        }
        let data = &buf[w + 2..w + 2 + length];
        match code {
            53 => {
                if length >= 1 {
                    message_type = data[0];
                }
            }
            3 if length == 4 => {
                router = Some(Ipv4Address::from([data[0], data[1], data[2], data[3]]));
            }
            54 if length == 4 => {
                server = Some(Ipv4Address::from([data[0], data[1], data[2], data[3]]));
            }
            _ => {}
        }
        w += 2 + length;
    }
    let _ = mac;
    Some((message_type, yiaddr, router, server))
}

fn dhcp_configure(state: &mut NetState, mac: [u8; 6]) -> bool {
    let dhcp_handle = state.sockets.add(new_udp_socket());
    let _ = state
        .sockets
        .get_mut::<UdpSocket>(dhcp_handle)
        .bind(DHCP_CLIENT_PORT);
    let mut xid = 0x2a7d_1001u32;
    let mut offered: Option<(Ipv4Address, Option<Ipv4Address>, Option<Ipv4Address>)> = None;
    let mut packet = [0u8; 512];
    for round in 0..3u32 {
        xid += round;
        let length = build_dhcp_packet(&mut packet, mac, xid, None, None);
        {
            let udp = state.sockets.get_mut::<UdpSocket>(dhcp_handle);
            if udp
                .send_slice(
                    &packet[..length],
                    IpEndpoint::new(
                        IpAddress::Ipv4(Ipv4Address::new(255, 255, 255, 255)),
                        DHCP_SERVER_PORT,
                    ),
                )
                .is_err()
            {
                continue;
            }
        }
        let mut wait = 100u64;
        while wait > 0 {
            let now = Instant::from_millis((time::ticks() as i64) * 10);
            state.iface.poll(now, &mut SmoltcpDev, &mut state.sockets);
            let udp = state.sockets.get_mut::<UdpSocket>(dhcp_handle);
            if udp.can_recv()
                && let Ok((data, _meta)) = udp.recv()
                && let Some((message_type, yiaddr, router, server)) =
                    parse_dhcp_reply(data, mac, xid)
            {
                if message_type == 2 {
                    offered = Some((yiaddr, router, server));
                }
                break;
            }
            wait -= 1;
            time::sleep_ticks(1);
        }
        let Some((yiaddr, _router, server)) = offered else {
            continue;
        };
        let length = build_dhcp_packet(&mut packet, mac, xid, Some(yiaddr), server);
        {
            let udp = state.sockets.get_mut::<UdpSocket>(dhcp_handle);
            if udp
                .send_slice(
                    &packet[..length],
                    IpEndpoint::new(
                        IpAddress::Ipv4(Ipv4Address::new(255, 255, 255, 255)),
                        DHCP_SERVER_PORT,
                    ),
                )
                .is_err()
            {
                continue;
            }
        }
        let mut wait = 100u64;
        while wait > 0 {
            let now = Instant::from_millis((time::ticks() as i64) * 10);
            state.iface.poll(now, &mut SmoltcpDev, &mut state.sockets);
            let udp = state.sockets.get_mut::<UdpSocket>(dhcp_handle);
            if udp.can_recv()
                && let Ok((data, _meta)) = udp.recv()
                && let Some((message_type, yiaddr, router, _server)) =
                    parse_dhcp_reply(data, mac, xid)
            {
                if message_type == 5 {
                    apply_address(state, yiaddr, Ipv4Address::new(255, 255, 255, 0), router);
                    state.sockets.remove(dhcp_handle);
                    info!("dhcp ok, ip {}", yiaddr);
                    return true;
                }
                break;
            }
            wait -= 1;
            time::sleep_ticks(1);
        }
    }
    state.sockets.remove(dhcp_handle);
    false
}

pub fn udp_readiness(handle: smoltcp::iface::SocketHandle) -> u32 {
    let mut net = NET.lock();
    let Some(state) = net.as_mut() else {
        return 0;
    };
    let udp = state.sockets.get_mut::<UdpSocket>(handle);
    let mut mask = 0;
    if udp.can_recv() {
        mask |= crate::fs::epoll::EPOLLIN;
    }
    if udp.can_send() {
        mask |= crate::fs::epoll::EPOLLOUT;
    }
    mask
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
            if !DHCP_DONE.load(Ordering::Relaxed) {
                let mac = {
                    let device = unsafe { &mut *DEVICE.0.get() };
                    device
                        .as_ref()
                        .map(|device| device.mac_address())
                        .unwrap_or([0; 6])
                };
                DHCP_DONE.store(dhcp_configure(state, mac), Ordering::Relaxed);
                if !DHCP_DONE.load(Ordering::Relaxed) {
                    apply_address(
                        state,
                        Ipv4Address::new(10, 0, 2, 15),
                        Ipv4Address::new(255, 255, 255, 0),
                        Some(Ipv4Address::new(10, 0, 2, 2)),
                    );
                    info!("dhcp fallback to static 10.0.2.15");
                }
            }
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
