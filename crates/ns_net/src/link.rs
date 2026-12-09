//! Links: reliable, ordered message channels between a battle's host and its
//! guests, whatever carries them.
//!
//! - TCP: the host listens and guests connect straight to it (`--host` /
//!   `--join`). Each message is framed by a `u32` little-endian length.
//! - WebRTC data channels: peer to peer, also in a browser. The two ends
//!   find each other through a signaling server (the Serenisphere's, see
//!   [`crate::signal`]), which passes on their connection offers and
//!   nothing else. A STUN server tells each end its public address; a TURN
//!   server, when one is configured, relays the battle for players whose
//!   routers keep them from reaching each other directly.
//!
//! Either way the battle sees the same [`LinkEvent`]s, and sends whole
//! messages to a [`LinkId`].

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// One far end of a [`Links`].
pub type LinkId = u64;

/// The largest message a link carries.
pub const MAX_MESSAGE: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum LinkEvent {
    /// A far end can now be sent to.
    Up(LinkId),
    /// A whole message from a far end.
    Data(LinkId, Vec<u8>),
    /// A far end is gone.
    Down(LinkId),
    /// The links themselves are gone (the signaling server could not be
    /// reached, or closed).
    Closed,
}

enum Out {
    Send(LinkId, Vec<u8>),
    Close(LinkId),
}

/// The STUN and TURN servers WebRTC links use to cross routers.
#[derive(Debug, Clone, PartialEq)]
pub struct Ice {
    /// `stun:` URLs.
    pub stun: Vec<String>,
    /// `turn:` or `turns:` URLs; used only when a direct connection fails.
    pub turn: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

impl Default for Ice {
    /// The public STUN servers matchbox uses, and no relay.
    fn default() -> Self {
        Self {
            stun: vec!["stun:stun.l.google.com:19302".into(), "stun:stun1.l.google.com:19302".into()],
            turn: Vec::new(),
            username: None,
            credential: None,
        }
    }
}

/// The far ends of one side of a battle.
pub struct Links {
    out: Sender<Out>,
    events: Mutex<Receiver<LinkEvent>>,
    stop: Arc<AtomicBool>,
    /// Where a TCP host listens.
    pub addr: Option<SocketAddr>,
}

impl Links {
    pub fn send(&self, to: LinkId, data: Vec<u8>) {
        let _ = self.out.send(Out::Send(to, data));
    }

    /// Drops a far end (a TCP one; a WebRTC peer is only ignored).
    pub fn close(&self, to: LinkId) {
        let _ = self.out.send(Out::Close(to));
    }

    pub fn try_event(&self) -> Option<LinkEvent> {
        self.events.lock().unwrap().try_recv().ok()
    }

    /// Waits up to `wait` for the next event.
    pub fn event_timeout(&self, wait: Duration) -> Option<LinkEvent> {
        self.events.lock().unwrap().recv_timeout(wait).ok()
    }

    /// A host that waits for TCP guests on `port` (0 picks a free one).
    pub fn tcp_listen(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", port))?;
        let addr = listener.local_addr()?;
        let (ev_tx, events) = channel();
        let (out, out_rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let streams: Arc<Mutex<HashMap<LinkId, TcpStream>>> = Arc::default();
        {
            let (streams, stop, ev_tx) = (streams.clone(), stop.clone(), ev_tx.clone());
            listener.set_nonblocking(true)?;
            thread::spawn(move || {
                let mut next: LinkId = 1;
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_nodelay(true);
                            let Ok(reader) = stream.try_clone() else { continue };
                            let id = next;
                            next += 1;
                            streams.lock().unwrap().insert(id, stream);
                            if ev_tx.send(LinkEvent::Up(id)).is_err() {
                                return;
                            }
                            spawn_tcp_reader(reader, id, ev_tx.clone());
                        }
                        Err(_) => thread::sleep(Duration::from_millis(20)),
                    }
                }
            });
        }
        spawn_tcp_writer(streams, out_rx, ev_tx, stop.clone());
        Ok(Self { out, events: Mutex::new(events), stop, addr: Some(addr) })
    }

    /// A guest connected over TCP to the host at `addr`; the host is far end
    /// 0, up at once.
    pub fn tcp_connect(addr: impl ToSocketAddrs) -> std::io::Result<Self> {
        let addr = addr.to_socket_addrs()?.next().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no address"))?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
        stream.set_nodelay(true)?;
        let (ev_tx, events) = channel();
        let (out, out_rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let _ = ev_tx.send(LinkEvent::Up(0));
        spawn_tcp_reader(stream.try_clone()?, 0, ev_tx.clone());
        let streams = Arc::new(Mutex::new(HashMap::from([(0, stream)])));
        spawn_tcp_writer(streams, out_rx, ev_tx, stop.clone());
        Ok(Self { out, events: Mutex::new(events), stop, addr: None })
    }

    /// WebRTC links through the signaling server at `url` (a `ws://` or
    /// `wss://` URL naming the room, see [`crate::signal`]).
    pub fn rtc(url: &str, ice: &Ice) -> Self {
        use matchbox_socket::{PeerState, RtcIceServerConfig, WebRtcSocket};
        let mut urls = ice.stun.clone();
        urls.extend(ice.turn.iter().cloned());
        let (mut socket, looper) = WebRtcSocket::builder(url)
            .ice_server(RtcIceServerConfig { urls, username: ice.username.clone(), credential: ice.credential.clone() })
            .reconnect_attempts(Some(2))
            .add_reliable_channel()
            .build();
        let (ev_tx, events) = channel();
        let (out, out_rx) = channel::<Out>();
        let stop = Arc::new(AtomicBool::new(false));
        let ended = Arc::new(AtomicBool::new(false));
        {
            let ended = ended.clone();
            thread::spawn(move || {
                let _ = futures::executor::block_on(looper);
                ended.store(true, Ordering::Relaxed);
            });
        }
        {
            let stop = stop.clone();
            thread::spawn(move || {
                let mut ids: HashMap<matchbox_socket::PeerId, LinkId> = HashMap::new();
                let mut peers: HashMap<LinkId, matchbox_socket::PeerId> = HashMap::new();
                let mut partial: HashMap<LinkId, Vec<u8>> = HashMap::new();
                let mut next: LinkId = 1;
                loop {
                    if stop.load(Ordering::Relaxed) {
                        socket.close();
                        return;
                    }
                    if ended.load(Ordering::Relaxed) {
                        for id in peers.keys() {
                            let _ = ev_tx.send(LinkEvent::Down(*id));
                        }
                        let _ = ev_tx.send(LinkEvent::Closed);
                        return;
                    }
                    let Ok(changes) = socket.try_update_peers() else {
                        let _ = ev_tx.send(LinkEvent::Closed);
                        return;
                    };
                    for (peer, state) in changes {
                        match state {
                            PeerState::Connected => {
                                let id = next;
                                next += 1;
                                ids.insert(peer, id);
                                peers.insert(id, peer);
                                let _ = ev_tx.send(LinkEvent::Up(id));
                            }
                            PeerState::Disconnected => {
                                if let Some(id) = ids.remove(&peer) {
                                    peers.remove(&id);
                                    partial.remove(&id);
                                    let _ = ev_tx.send(LinkEvent::Down(id));
                                }
                            }
                        }
                    }
                    let Ok(channel) = socket.get_channel_mut(0) else {
                        let _ = ev_tx.send(LinkEvent::Closed);
                        return;
                    };
                    for (peer, packet) in channel.receive() {
                        let Some(&id) = ids.get(&peer) else { continue };
                        if let Some(m) = unchunk(partial.entry(id).or_default(), &packet) {
                            let _ = ev_tx.send(LinkEvent::Data(id, m));
                        }
                    }
                    match out_rx.recv_timeout(Duration::from_millis(2)) {
                        Ok(first) => {
                            for o in std::iter::once(first).chain(out_rx.try_iter()) {
                                if let Out::Send(id, data) = o {
                                    if let Some(&peer) = peers.get(&id) {
                                        for c in chunks(&data) {
                                            channel.send(c.into(), peer);
                                        }
                                    }
                                }
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => {
                            socket.close();
                            return;
                        }
                    }
                }
            });
        }
        Self { out, events: Mutex::new(events), stop, addr: None }
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn spawn_tcp_reader(mut stream: TcpStream, id: LinkId, tx: Sender<LinkEvent>) {
    thread::spawn(move || loop {
        let mut len = [0u8; 4];
        let body = stream.read_exact(&mut len).ok().and_then(|_| {
            let n = u32::from_le_bytes(len) as usize;
            let mut body = vec![0u8; n];
            (n <= MAX_MESSAGE && stream.read_exact(&mut body).is_ok()).then_some(body)
        });
        match body {
            Some(b) => {
                if tx.send(LinkEvent::Data(id, b)).is_err() {
                    return;
                }
            }
            None => {
                let _ = tx.send(LinkEvent::Down(id));
                return;
            }
        }
    });
}

fn spawn_tcp_writer(streams: Arc<Mutex<HashMap<LinkId, TcpStream>>>, out: Receiver<Out>, tx: Sender<LinkEvent>, stop: Arc<AtomicBool>) {
    thread::spawn(move || {
    loop {
        let o = match out.recv_timeout(Duration::from_millis(100)) {
            Ok(o) => o,
            Err(RecvTimeoutError::Timeout) => {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let mut streams = streams.lock().unwrap();
        match o {
            Out::Send(id, data) => {
                let Some(s) = streams.get_mut(&id) else { continue };
                let mut buf = Vec::with_capacity(data.len() + 4);
                buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
                buf.extend_from_slice(&data);
                if s.write_all(&buf).is_err() {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                    streams.remove(&id);
                    let _ = tx.send(LinkEvent::Down(id));
                }
            }
            Out::Close(id) => {
                if let Some(s) = streams.remove(&id) {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
            }
        }
    }
    // Closed: the readers hold their own handles, so end the connections.
    for s in streams.lock().unwrap().values() {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
    });
}

/// The most a WebRTC message carries at once: data channels are only sure
/// to pass messages of up to 16 KiB between all browsers.
const CHUNK: usize = 16 * 1024 - 1;

/// Splits a message for a data channel: each piece starts with 1 when more
/// follow, 0 on the last.
fn chunks(data: &[u8]) -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = data
        .chunks(CHUNK)
        .map(|c| {
            let mut p = Vec::with_capacity(c.len() + 1);
            p.push(1);
            p.extend_from_slice(c);
            p
        })
        .collect();
    match v.last_mut() {
        Some(last) => last[0] = 0,
        None => v.push(vec![0]),
    }
    v
}

/// Adds a piece; returns the message once its last piece is in.
fn unchunk(partial: &mut Vec<u8>, piece: &[u8]) -> Option<Vec<u8>> {
    let (&more, body) = piece.split_first()?;
    if partial.len() + body.len() > MAX_MESSAGE {
        partial.clear();
        return None;
    }
    partial.extend_from_slice(body);
    (more == 0).then(|| std::mem::take(partial))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_reassemble() {
        for n in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK + 7] {
            let data: Vec<u8> = (0..n).map(|i| (i * 7) as u8).collect();
            let mut partial = Vec::new();
            let mut got = None;
            let pieces = chunks(&data);
            assert!(pieces.iter().all(|p| p.len() <= CHUNK + 1));
            for p in &pieces {
                assert!(got.is_none());
                got = unchunk(&mut partial, p);
            }
            assert_eq!(got, Some(data));
        }
    }

    #[test]
    fn tcp_links_carry_messages() {
        let host = Links::tcp_listen(0).unwrap();
        let guest = Links::tcp_connect(("127.0.0.1", host.addr.unwrap().port())).unwrap();
        assert_eq!(guest.event_timeout(Duration::from_secs(1)), Some(LinkEvent::Up(0)));
        let Some(LinkEvent::Up(id)) = host.event_timeout(Duration::from_secs(2)) else { panic!("no guest") };
        guest.send(0, b"hello".to_vec());
        assert_eq!(host.event_timeout(Duration::from_secs(2)), Some(LinkEvent::Data(id, b"hello".to_vec())));
        let big = vec![9u8; 100_000];
        host.send(id, big.clone());
        assert_eq!(guest.event_timeout(Duration::from_secs(2)), Some(LinkEvent::Data(0, big)));
        drop(guest);
        // The host's reader sees the guest go once its socket closes.
        assert_eq!(host.event_timeout(Duration::from_secs(2)), Some(LinkEvent::Down(id)));
    }
}
