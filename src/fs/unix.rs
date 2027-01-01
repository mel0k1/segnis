use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

const MAX_SOCKETS: usize = 64;

pub struct Message {
    pub data: Vec<u8>,
    pub fds: Vec<(usize, u32)>,
}

pub struct UnixSocket {
    pub id: usize,
    pub path: Option<String>,
    pub listening: bool,
    pub pending: Vec<usize>,
    pub peer: Option<usize>,
    pub messages: Vec<Message>,
    pub closed: bool,
}

struct Registry {
    sockets: Vec<UnixSocket>,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    sockets: Vec::new(),
});
static NEXT_ID: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(1);

fn with_socket<R>(id: usize, f: impl FnOnce(&mut UnixSocket) -> R) -> Option<R> {
    let mut registry = REGISTRY.lock();
    let socket = registry.sockets.iter_mut().find(|s| s.id == id)?;
    Some(f(socket))
}

pub fn create() -> usize {
    let id = NEXT_ID.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let mut registry = REGISTRY.lock();
    if registry.sockets.len() >= MAX_SOCKETS {
        return 0;
    }
    registry.sockets.push(UnixSocket {
        id,
        path: None,
        listening: false,
        pending: Vec::new(),
        peer: None,
        messages: Vec::new(),
        closed: false,
    });
    id
}

pub fn bind(id: usize, path: &str) -> bool {
    let mut registry = REGISTRY.lock();
    if registry
        .sockets
        .iter()
        .any(|s| s.path.as_deref() == Some(path))
    {
        return false;
    }
    let Some(socket) = registry.sockets.iter_mut().find(|s| s.id == id) else {
        return false;
    };
    socket.path = Some(alloc::string::String::from(path));
    socket.listening = true;
    true
}

pub fn connect(id: usize, path: &str) -> Option<usize> {
    log::info!("unix connect id {} path {}", id, path);
    let mut registry = REGISTRY.lock();
    let target = registry
        .sockets
        .iter_mut()
        .find(|s| s.path.as_deref() == Some(path) && s.listening)?;
    target.pending.push(id);
    Some(id)
}

pub fn connected(id: usize) -> bool {
    with_socket(id, |socket| socket.peer.is_some()).unwrap_or(true)
}

pub fn peer(id: usize) -> Option<usize> {
    with_socket(id, |socket| socket.peer).flatten()
}

pub fn accepted_count(id: usize) -> usize {
    log::info!("unix accept id {}", id);
    let mut registry = REGISTRY.lock();
    let Some(socket) = registry.sockets.iter_mut().find(|s| s.id == id) else {
        return 0;
    };
    if socket.pending.is_empty() {
        return 0;
    }
    let connector = socket.pending.remove(0);
    let server_id = NEXT_ID.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    registry.sockets.push(UnixSocket {
        id: server_id,
        path: None,
        listening: false,
        pending: Vec::new(),
        peer: Some(connector),
        messages: Vec::new(),
        closed: false,
    });
    if let Some(connector_socket) = registry.sockets.iter_mut().find(|s| s.id == connector) {
        connector_socket.peer = Some(server_id);
    }
    server_id
}

pub fn write(id: usize, bytes: &[u8]) -> usize {
    let Some(peer) = peer(id) else {
        log::info!("unix write id {} no peer", id);
        return 0;
    };
    with_socket(peer, |socket| {
        socket.messages.push(Message {
            data: Vec::from(bytes),
            fds: Vec::new(),
        });
        bytes.len()
    })
    .unwrap_or(0)
}

pub fn read(id: usize, _offset: usize, buf: &mut [u8], nonblock: bool) -> i64 {
    let mut spins = 0u64;
    loop {
        let result = with_socket(id, |socket| {
            let Some(message) = socket.messages.first_mut() else {
                if socket.closed {
                    return -1i64;
                }
                if nonblock {
                    return -11i64;
                }
                return 0i64;
            };
            let count = buf.len().min(message.data.len());
            buf[..count].copy_from_slice(&message.data[..count]);
            message.data.drain(..count);
            if message.data.is_empty() && message.fds.is_empty() {
                socket.messages.remove(0);
            }
            count as i64
        });
        match result {
            Some(0) => {
                spins += 1;
                if spins % 1000 == 0 {
                    log::info!("unix read id {} spins {}", id, spins);
                }
                crate::arch::time::sleep_ticks(1);
                crate::task::schedule();
            }
            Some(other) => return other,
            None => return 0,
        }
    }
}

pub fn push_fds(id: usize, fds: Vec<(usize, u32)>) -> bool {
    with_socket(id, |socket| {
        if let Some(message) = socket.messages.last_mut() {
            message.fds.extend(fds);
            true
        } else {
            false
        }
    })
    .unwrap_or(false)
}

pub fn pop_fds(id: usize) -> Vec<(usize, u32)> {
    with_socket(id, |socket| {
        let Some(message) = socket.messages.first_mut() else {
            return Vec::new();
        };
        core::mem::take(&mut message.fds)
    })
    .unwrap_or_default()
}
