//! The Challenge area: the Serenisphere where players meet before a battle.
//!
//! The original's Multiplayer button logged in to a challenge server
//! (`metaDisplay.cpp`). On a LAN, when it found none, it asked to become one
//! (`[AskLaunchRootServer]`). This is that LAN server and its client:
//! - The server keeps the zones, their Challenge Rings (8 slots each) and
//!   every player's island. It sends the whole state to everyone whenever it
//!   changes.
//! - The first player on a ring is its BattleMaster: their game hosts the
//!   battle (a lockstep [`crate::Host`]) in a signaling room ([`crate::signal`])
//!   it names here. The other players on the ring connect to it peer to peer
//!   as [`crate::Client`]s, and their status light comes on once they have.
//!   The server carries no battle traffic.
//! - The BattleMaster sets the battle options. Changing one unchecks every
//!   player, and the battle starts when all are checked.
//!
//! Players talk to the server over a WebSocket (`/chal`), so a browser can
//! too; each WebSocket message is one [`ChalMsg`]. Servers answer a UDP
//! broadcast on [`crate::DEFAULT_PORT`], which is how native clients find
//! them on the LAN.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::get;
use axum::Extension;
use matchbox_signaling::SignalingServerBuilder;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::oneshot;

use crate::signal::{Star, StarState};
use crate::{Ice, R, W};

const PROTOCOL: u32 = 0x4E53_4302; // "NSC" v2: over WebSocket, battles in signaling rooms
const PROBE: &[u8] = b"NSCHAL?";
const REPLY: &[u8] = b"NSCHAL!";

/// Zones on a LAN server.
pub const ZONES: u8 = 4;
/// Challenge Rings in each zone.
pub const RINGS: usize = 6;
/// Slots on a ring (the eight pips of `battleIsland`).
pub const SLOTS: usize = 8;
/// A zone's size in pixels.
pub const ZONE_W: i32 = 1120;
pub const ZONE_H: i32 = 900;

/// The battle options, as the retail game's table lists them: the
/// name, the values a click steps through (wrapping after the last),
/// and the default that `globalBattleOptions` starts with.
pub const OPTIONS: [(&str, &[&str]); 7] = [
    ("Bridge Slots", &["2", "4", "6"]),
    ("Unit Rate", &["Slow", "Medium", "Fast"]),
    ("Knowledge", &["Individual", "Shared"]),
    ("Generator Range", &["Short", "Normal", "Long"]),
    ("Kill Reward", &["0%", "25%", "50%", "100%"]),
    ("Breakable Alliances", &["No", "Yes"]),
    ("~[IfortGump.3] per Geyser", &["1000", "2000", "3000"]),
];

/// The options a new ring starts with (the table's defaults).
pub const DEFAULT_OPTIONS: [u8; 7] = [1, 2, 0, 1, 1, 0, 1];

/// Option indices into [`OPTIONS`].
pub const OPT_BRIDGE_SLOTS: usize = 0;
pub const OPT_KILL_REWARD: usize = 4;
pub const OPT_BREAKABLE: usize = 5;

/// The centre of ring `r` (0..RINGS) in its zone: two rows of three.
pub fn ring_pos(r: usize) -> (i32, i32) {
    let col = (r % 3) as i32;
    let row = (r / 3) as i32;
    (220 + col * 340 + row * 60, 200 + row * 300)
}

/// Where the zone markers lie, below the rings ("Below you will see
/// Zones").
pub fn zone_pos(z: u8) -> (i32, i32) {
    (190 + z as i32 * 245, 800)
}

pub use ns_sim::mapgen::slot_angle;

/// Where slot `s` lies on a ring, relative to its centre: the eight sockets
/// of the ring sprite, clockwise from the top.
pub fn slot_offset(s: usize) -> (i32, i32) {
    ns_sim::mapgen::RING_SOCKETS[s % SLOTS]
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpherePlayer {
    pub id: u32,
    pub name: String,
    pub zone: u8,
    /// Where the island is heading, in zone pixels.
    pub x: i32,
    pub y: i32,
    /// The ring (index into [`Sphere::rings`]) and slot.
    pub ring: Option<(u8, u8)>,
    /// Checked: ready to start.
    pub ready: bool,
    /// Connected to the BattleMaster's game.
    pub linked: bool,
    /// The colour, 1-8, it will have in the battle.
    pub color: u8,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Ring {
    pub master: Option<u32>,
    pub options: Vec<u8>,
    pub excluded: Vec<String>,
    /// The signaling room of the BattleMaster's battle; empty until it
    /// hosts one.
    pub room: String,
    /// Kicked off; they may rejoin when the BattleMaster leaves.
    pub kicked: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sphere {
    pub name: String,
    pub players: Vec<SpherePlayer>,
    /// `ZONES * RINGS` rings; ring `i` is ring `i % RINGS` of zone
    /// `i / RINGS`.
    pub rings: Vec<Ring>,
}

impl Sphere {
    fn new(name: &str) -> Self {
        let rings = (0..ZONES as usize * RINGS).map(|_| Ring { options: DEFAULT_OPTIONS.to_vec(), ..Ring::default() }).collect();
        Self { name: name.into(), players: Vec::new(), rings }
    }

    pub fn player(&self, id: u32) -> Option<&SpherePlayer> {
        self.players.iter().find(|p| p.id == id)
    }

    /// The players on ring `r`, by slot.
    pub fn on_ring(&self, r: u8) -> Vec<&SpherePlayer> {
        let mut v: Vec<_> = self.players.iter().filter(|p| p.ring.is_some_and(|(q, _)| q == r)).collect();
        v.sort_by_key(|p| p.ring.map(|(_, s)| s));
        v
    }

    /// Everyone on the ring is checked and connected, and there are at
    /// least two of them (`allowSinglePlayerBattle` is off).
    pub fn can_start(&self, r: u8) -> bool {
        let on = self.on_ring(r);
        on.len() >= 2 && on.iter().all(|p| p.ready && p.linked)
    }

    /// The zone's centre of ring `r`, in zone pixels.
    pub fn ring_centre(r: u8) -> (i32, i32) {
        ring_pos(r as usize % RINGS)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChalMsg {
    Login { protocol: u32, name: String },
    Welcome { you: u32 },
    State(Sphere),
    Sail { x: i32, y: i32 },
    Zone(u8),
    Join { ring: u8, slot: u8 },
    Leave,
    Ready(bool),
    Linked(bool),
    /// The BattleMaster hosts its battle in this signaling room.
    Host { room: String },
    SetOption { index: u8, value: u8 },
    Exclude { unit: String, on: bool },
    Kick(u32),
    /// The BattleMaster started the battle.
    Start,
    Kicked,
    Bye,
    /// The STUN and TURN servers this server offers for battles, with TURN
    /// credentials that last a day.
    Ice { stun: Vec<String>, turn: Vec<String>, username: String, credential: String },
}

impl W {
    fn i32(&mut self, v: i32) {
        self.u32(v as u32)
    }
    fn sphere(&mut self, s: &Sphere) {
        self.str(&s.name);
        self.u32(s.players.len() as u32);
        for p in &s.players {
            self.u32(p.id);
            self.str(&p.name);
            self.u8(p.zone);
            self.i32(p.x);
            self.i32(p.y);
            match p.ring {
                Some((r, slot)) => {
                    self.u8(1);
                    self.u8(r);
                    self.u8(slot);
                }
                None => self.u8(0),
            }
            self.u8(p.ready as u8 | (p.linked as u8) << 1);
            self.u8(p.color);
        }
        self.u32(s.rings.len() as u32);
        for r in &s.rings {
            self.u32(r.master.map_or(0, |m| m + 1));
            self.u32(r.options.len() as u32);
            for &o in &r.options {
                self.u8(o);
            }
            self.u32(r.excluded.len() as u32);
            for e in &r.excluded {
                self.str(e);
            }
            self.str(&r.room);
            self.u32(r.kicked.len() as u32);
            for &k in &r.kicked {
                self.u32(k);
            }
        }
    }
}

impl R<'_> {
    fn i32(&mut self) -> Option<i32> {
        Some(self.u32()? as i32)
    }
    fn count(&mut self, max: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n <= max).then_some(n)
    }
    fn sphere(&mut self) -> Option<Sphere> {
        let name = self.str()?;
        let mut players = Vec::new();
        for _ in 0..self.count(256)? {
            let id = self.u32()?;
            let name = self.str()?;
            let zone = self.u8()?;
            let x = self.i32()?;
            let y = self.i32()?;
            let ring = if self.u8()? != 0 { Some((self.u8()?, self.u8()?)) } else { None };
            let flags = self.u8()?;
            let color = self.u8()?;
            players.push(SpherePlayer { id, name, zone, x, y, ring, ready: flags & 1 != 0, linked: flags & 2 != 0, color });
        }
        let mut rings = Vec::new();
        for _ in 0..self.count(256)? {
            let master = self.u32()?.checked_sub(1);
            let options = (0..self.count(32)?).map(|_| self.u8()).collect::<Option<_>>()?;
            let excluded = (0..self.count(256)?).map(|_| self.str()).collect::<Option<_>>()?;
            let room = self.str()?;
            let kicked = (0..self.count(256)?).map(|_| self.u32()).collect::<Option<_>>()?;
            rings.push(Ring { master, options, excluded, room, kicked });
        }
        Some(Sphere { name, players, rings })
    }
}

impl ChalMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W(Vec::new());
        match self {
            ChalMsg::Login { protocol, name } => {
                w.u8(1);
                w.u32(*protocol);
                w.str(name);
            }
            ChalMsg::Welcome { you } => {
                w.u8(2);
                w.u32(*you);
            }
            ChalMsg::State(s) => {
                w.u8(3);
                w.sphere(s);
            }
            ChalMsg::Sail { x, y } => {
                w.u8(4);
                w.i32(*x);
                w.i32(*y);
            }
            ChalMsg::Zone(z) => {
                w.u8(5);
                w.u8(*z);
            }
            ChalMsg::Join { ring, slot } => {
                w.u8(6);
                w.u8(*ring);
                w.u8(*slot);
            }
            ChalMsg::Leave => w.u8(7),
            ChalMsg::Ready(b) => {
                w.u8(8);
                w.u8(*b as u8);
            }
            ChalMsg::Linked(b) => {
                w.u8(9);
                w.u8(*b as u8);
            }
            ChalMsg::Host { room } => {
                w.u8(10);
                w.str(room);
            }
            ChalMsg::SetOption { index, value } => {
                w.u8(11);
                w.u8(*index);
                w.u8(*value);
            }
            ChalMsg::Exclude { unit, on } => {
                w.u8(12);
                w.str(unit);
                w.u8(*on as u8);
            }
            ChalMsg::Kick(id) => {
                w.u8(13);
                w.u32(*id);
            }
            ChalMsg::Start => w.u8(14),
            ChalMsg::Kicked => w.u8(15),
            ChalMsg::Bye => w.u8(16),
            ChalMsg::Ice { stun, turn, username, credential } => {
                w.u8(17);
                w.strs(stun);
                w.strs(turn);
                w.str(username);
                w.str(credential);
            }
        }
        w.0
    }

    pub fn decode(d: &[u8]) -> Option<ChalMsg> {
        let mut r = R(d, 0);
        Some(match r.u8()? {
            1 => ChalMsg::Login { protocol: r.u32()?, name: r.str()? },
            2 => ChalMsg::Welcome { you: r.u32()? },
            3 => ChalMsg::State(r.sphere()?),
            4 => ChalMsg::Sail { x: r.i32()?, y: r.i32()? },
            5 => ChalMsg::Zone(r.u8()?),
            6 => ChalMsg::Join { ring: r.u8()?, slot: r.u8()? },
            7 => ChalMsg::Leave,
            8 => ChalMsg::Ready(r.u8()? != 0),
            9 => ChalMsg::Linked(r.u8()? != 0),
            10 => ChalMsg::Host { room: r.str()? },
            11 => ChalMsg::SetOption { index: r.u8()?, value: r.u8()? },
            12 => ChalMsg::Exclude { unit: r.str()?, on: r.u8()? != 0 },
            13 => ChalMsg::Kick(r.u32()?),
            14 => ChalMsg::Start,
            15 => ChalMsg::Kicked,
            16 => ChalMsg::Bye,
            17 => ChalMsg::Ice { stun: r.strs()?, turn: r.strs()?, username: r.str()?, credential: r.str()? },
            _ => return None,
        })
    }
}

// ----------------------------------------------------------------------
// Server
// ----------------------------------------------------------------------

enum Event {
    Joined { id: u32, name: String, out: UnboundedSender<Vec<u8>> },
    Msg(u32, ChalMsg),
    Gone(u32),
}

/// What the lobby's WebSocket handlers share.
#[derive(Clone)]
struct Lobby {
    tx: Sender<Event>,
    next: Arc<AtomicU32>,
}

/// How a challenge server runs.
#[derive(Clone, Debug)]
pub struct ServerOptions {
    pub bind: IpAddr,
    pub port: u16,
    pub name: String,
    /// Answer LAN searches on UDP [`crate::DEFAULT_PORT`].
    pub lan: bool,
    /// STUN servers to offer players (none: they keep their own).
    pub stun: Vec<String>,
    /// TURN servers to offer players, with credentials made from
    /// `turn_secret` (coturn's `static-auth-secret`, the TURN REST API).
    pub turn: Vec<String>,
    pub turn_secret: Option<String>,
}

impl ServerOptions {
    /// A LAN server on every interface.
    pub fn lan(port: u16, name: &str) -> Self {
        Self { bind: IpAddr::from([0, 0, 0, 0]), port, name: name.into(), lan: true, stun: Vec::new(), turn: Vec::new(), turn_secret: None }
    }

    /// The [`ChalMsg::Ice`] for player `id`, when TURN servers are set:
    /// coturn's `use-auth-secret` credentials, the user name the expiry
    /// time (a day from `now`, Unix seconds) and the password its HMAC-SHA1
    /// under the secret, in base64.
    pub fn ice_for(&self, id: u32, now: u64) -> Option<ChalMsg> {
        use base64::Engine;
        use hmac::{Hmac, Mac};
        if self.turn.is_empty() && self.stun.is_empty() {
            return None;
        }
        let (mut username, mut credential) = (String::new(), String::new());
        if let Some(secret) = self.turn_secret.as_ref().filter(|_| !self.turn.is_empty()) {
            username = format!("{}:ns{id}", now + 24 * 3600);
            let mut mac = Hmac::<sha1::Sha1>::new_from_slice(secret.as_bytes()).ok()?;
            mac.update(username.as_bytes());
            credential = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
        }
        Some(ChalMsg::Ice { stun: self.stun.clone(), turn: self.turn.clone(), username, credential })
    }
}

/// A running challenge server; it stops when dropped.
pub struct ChalServer {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl Drop for ChalServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(s) = self.shutdown.take() {
            let _ = s.send(());
        }
    }
}

impl ChalServer {
    /// Serves the lobby (a WebSocket at `/chal`) and the battles' signaling
    /// ([`crate::signal`]) on TCP `port`, and answers LAN searches on UDP
    /// [`crate::DEFAULT_PORT`] (when that is free). Port 0 picks a free one.
    pub fn start(port: u16, name: &str) -> std::io::Result<Self> {
        Self::start_with(ServerOptions::lan(port, name))
    }

    /// Starts a server as `opts` say.
    pub fn start_with(opts: ServerOptions) -> std::io::Result<Self> {
        let port = opts.port;
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let lobby = Lobby { tx, next: Arc::new(AtomicU32::new(1)) };
        let (shutdown, shutdown_rx) = oneshot::channel();
        let mut server = SignalingServerBuilder::new(SocketAddr::new(opts.bind, port), Star, StarState::default())
            .with_shutdown(shutdown_rx)
            .build_with(|router| router.route("/chal", get(lobby_ws)).layer(Extension(lobby)));
        let addr = server.bind().map_err(|e| std::io::Error::new(std::io::ErrorKind::AddrInUse, e.to_string()))?;
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        thread::spawn(move || {
            let _ = rt.block_on(server.serve());
        });
        // LAN search replies.
        if let Some(udp) = opts.lan.then(|| UdpSocket::bind(("0.0.0.0", crate::DEFAULT_PORT)).ok()).flatten() {
            let stop = stop.clone();
            let _ = udp.set_read_timeout(Some(Duration::from_millis(250)));
            thread::spawn(move || {
                let mut buf = [0u8; 64];
                while !stop.load(Ordering::Relaxed) {
                    if let Ok((n, from)) = udp.recv_from(&mut buf) {
                        if &buf[..n] == PROBE {
                            let mut reply = REPLY.to_vec();
                            reply.extend_from_slice(&addr.port().to_le_bytes());
                            let _ = udp.send_to(&reply, from);
                        }
                    }
                }
            });
        }
        // The server itself.
        {
            let stop = stop.clone();
            thread::spawn(move || serve(rx, stop, &opts));
        }
        Ok(Self { addr, stop, shutdown: Some(shutdown) })
    }
}

async fn lobby_ws(ws: WebSocketUpgrade, Extension(lobby): Extension<Lobby>) -> Response {
    ws.on_upgrade(move |socket| lobby_conn(socket, lobby))
}

/// One player's lobby connection: their login, then messages both ways.
async fn lobby_conn(mut socket: WebSocket, lobby: Lobby) {
    let login = tokio::time::timeout(Duration::from_secs(5), socket.recv()).await;
    let Ok(Some(Ok(WsMessage::Binary(b)))) = login else { return };
    let Some(ChalMsg::Login { protocol, name }) = ChalMsg::decode(&b) else { return };
    if protocol != PROTOCOL {
        let _ = socket.send(WsMessage::Binary(ChalMsg::Bye.encode().into())).await;
        return;
    }
    let id = lobby.next.fetch_add(1, Ordering::Relaxed);
    let (out, mut out_rx) = unbounded_channel::<Vec<u8>>();
    if lobby.tx.send(Event::Joined { id, name, out }).is_err() {
        return;
    }
    loop {
        tokio::select! {
            m = socket.recv() => match m {
                Some(Ok(WsMessage::Binary(b))) => {
                    if let Some(m) = ChalMsg::decode(&b) {
                        if lobby.tx.send(Event::Msg(id, m)).is_err() {
                            break;
                        }
                    }
                }
                Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            o = out_rx.recv() => match o {
                Some(d) => {
                    if socket.send(WsMessage::Binary(d.into())).await.is_err() {
                        break;
                    }
                }
                None => break,
            },
        }
    }
    let _ = lobby.tx.send(Event::Gone(id));
}

fn send(out: &UnboundedSender<Vec<u8>>, m: &ChalMsg) {
    let _ = out.send(m.encode());
}

fn serve(rx: Receiver<Event>, stop: Arc<AtomicBool>, opts: &ServerOptions) {
    let mut sphere = Sphere::new(&opts.name);
    let mut conns: BTreeMap<u32, UnboundedSender<Vec<u8>>> = BTreeMap::new();
    while !stop.load(Ordering::Relaxed) {
        let ev = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(ev) => ev,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut to_kick = None;
        match ev {
            Event::Joined { id, name, out } => {
                send(&out, &ChalMsg::Welcome { you: id });
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                if let Some(ice) = opts.ice_for(id, now) {
                    send(&out, &ice);
                }
                conns.insert(id, out);
                // Arrive in the first zone, somewhere in its open middle.
                let n = sphere.players.len() as i32;
                sphere.players.push(SpherePlayer { id, name, zone: 0, x: 380 + (n * 97) % 360, y: 560 + (n * 53) % 120, ..SpherePlayer::default() });
            }
            Event::Gone(id) => {
                conns.remove(&id);
                leave_ring(&mut sphere, id);
                sphere.players.retain(|p| p.id != id);
            }
            Event::Msg(id, m) => to_kick = handle(&mut sphere, id, m),
        }
        if let Some(k) = to_kick {
            if let Some(c) = conns.get(&k) {
                send(c, &ChalMsg::Kicked);
            }
        }
        let state = ChalMsg::State(sphere.clone());
        for c in conns.values() {
            send(c, &state);
        }
    }
}

/// Takes player `id` off its ring. A BattleMaster leaving hands the ring to
/// the next player on it (who must then host the battle), and clears the
/// kicked list.
fn leave_ring(sphere: &mut Sphere, id: u32) {
    let Some(p) = sphere.players.iter_mut().find(|p| p.id == id) else { return };
    let Some((r, _)) = p.ring.take() else { return };
    p.ready = false;
    p.linked = false;
    let ring = &mut sphere.rings[r as usize];
    if ring.master == Some(id) {
        let next = sphere.players.iter().filter(|p| p.ring.is_some_and(|(q, _)| q == r)).min_by_key(|p| p.ring.map(|(_, s)| s)).map(|p| p.id);
        let ring = &mut sphere.rings[r as usize];
        ring.master = next;
        ring.room.clear();
        ring.kicked.clear();
        if next.is_none() {
            ring.options = DEFAULT_OPTIONS.to_vec();
            ring.excluded.clear();
        }
        for p in sphere.players.iter_mut().filter(|p| p.ring.is_some_and(|(q, _)| q == r)) {
            p.ready = false;
            p.linked = false;
        }
    }
}

fn uncheck_ring(sphere: &mut Sphere, r: u8) {
    for p in sphere.players.iter_mut().filter(|p| p.ring.is_some_and(|(q, _)| q == r)) {
        p.ready = false;
    }
}

/// Applies one message from player `id`; returns a player to tell they were
/// kicked off.
fn handle(sphere: &mut Sphere, id: u32, m: ChalMsg) -> Option<u32> {
    let ring_of = |s: &Sphere| s.player(id).and_then(|p| p.ring).map(|(r, _)| r);
    let master_of = |s: &Sphere, r: u8| s.rings[r as usize].master == Some(id);
    match m {
        ChalMsg::Sail { x, y } => {
            leave_ring(sphere, id);
            if let Some(p) = sphere.players.iter_mut().find(|p| p.id == id) {
                p.x = x.clamp(0, ZONE_W);
                p.y = y.clamp(0, ZONE_H);
            }
        }
        ChalMsg::Zone(z) if z < ZONES => {
            leave_ring(sphere, id);
            if let Some(p) = sphere.players.iter_mut().find(|p| p.id == id) {
                p.zone = z;
                let (x, y) = zone_pos(z);
                p.x = x;
                p.y = y - 110;
            }
        }
        ChalMsg::Join { ring, slot } => {
            let (r, s) = (ring as usize, slot as usize);
            let zone = sphere.player(id).map(|p| p.zone);
            let ok = r < sphere.rings.len()
                && s < SLOTS
                && zone == Some((r / RINGS) as u8)
                && !sphere.rings[r].kicked.contains(&id)
                && !sphere.players.iter().any(|p| p.id != id && p.ring == Some((ring, slot)));
            if ok {
                leave_ring(sphere, id);
                // The colour: the first one nobody on the ring has.
                let taken: Vec<u8> = sphere.on_ring(ring).iter().map(|p| p.color).collect();
                let color = (1..=8).find(|c| !taken.contains(c)).unwrap_or(1);
                let master = sphere.rings[r].master.is_none();
                let (cx, cy) = ring_pos(r % RINGS);
                let (dx, dy) = slot_offset(s);
                if let Some(p) = sphere.players.iter_mut().find(|p| p.id == id) {
                    p.ring = Some((ring, slot));
                    p.x = cx + dx;
                    p.y = cy + dy;
                    p.ready = false;
                    p.linked = master;
                    p.color = color;
                }
                if master {
                    sphere.rings[r].master = Some(id);
                }
            }
        }
        ChalMsg::Leave => leave_ring(sphere, id),
        ChalMsg::Ready(b) => {
            if let Some(p) = sphere.players.iter_mut().find(|p| p.id == id && p.ring.is_some()) {
                p.ready = b;
            }
        }
        ChalMsg::Linked(b) => {
            if let Some(p) = sphere.players.iter_mut().find(|p| p.id == id && p.ring.is_some()) {
                p.linked = b;
                if !b {
                    p.ready = false;
                }
            }
        }
        ChalMsg::Host { room } => {
            if let Some(r) = ring_of(sphere).filter(|&r| master_of(sphere, r)) {
                sphere.rings[r as usize].room = room;
            }
        }
        ChalMsg::SetOption { index, value } => {
            if let Some(r) = ring_of(sphere).filter(|&r| master_of(sphere, r)) {
                let i = index as usize;
                if i < OPTIONS.len() && (value as usize) < OPTIONS[i].1.len() {
                    sphere.rings[r as usize].options[i] = value;
                    uncheck_ring(sphere, r);
                }
            }
        }
        ChalMsg::Exclude { unit, on } => {
            if let Some(r) = ring_of(sphere).filter(|&r| master_of(sphere, r)) {
                let ex = &mut sphere.rings[r as usize].excluded;
                ex.retain(|u| !u.eq_ignore_ascii_case(&unit));
                if on {
                    ex.push(unit);
                }
                uncheck_ring(sphere, r);
            }
        }
        ChalMsg::Kick(who) => {
            if let Some(r) = ring_of(sphere).filter(|&r| master_of(sphere, r)) {
                if who != id && ring_of_player(sphere, who) == Some(r) {
                    leave_ring(sphere, who);
                    sphere.rings[r as usize].kicked.push(who);
                    // Off the ring, a little way out.
                    if let Some(p) = sphere.players.iter_mut().find(|p| p.id == who) {
                        p.y += 90;
                    }
                    return Some(who);
                }
            }
        }
        ChalMsg::Start => {
            // The battle is under way: the ring empties as its players
            // leave the Serenisphere.
            if let Some(r) = ring_of(sphere).filter(|&r| master_of(sphere, r)) {
                if sphere.can_start(r) {
                    sphere.rings[r as usize].room.clear();
                }
            }
        }
        _ => {}
    }
    None
}

fn ring_of_player(sphere: &Sphere, id: u32) -> Option<u8> {
    sphere.player(id).and_then(|p| p.ring).map(|(r, _)| r)
}

// ----------------------------------------------------------------------
// Client
// ----------------------------------------------------------------------

pub struct ChalClient {
    out: futures::channel::mpsc::UnboundedSender<Vec<u8>>,
    rx: Mutex<Receiver<Option<ChalMsg>>>,
    /// The server's base URL (`ws://host:port` or `wss://host`).
    pub server: String,
    pub you: u32,
    pub sphere: Sphere,
    /// The STUN and TURN servers the server offers for battles.
    pub ice: Option<Ice>,
    pub closed: bool,
    /// Kicked off a ring since last asked.
    pub kicked: bool,
}

/// The base URL for a server given as `ws://...`, `wss://...` or
/// `HOST[:PORT]` (port [`crate::DEFAULT_PORT`] when none is given).
pub fn server_url(target: &str) -> String {
    let t = target.trim().trim_end_matches('/');
    if t.starts_with("ws://") || t.starts_with("wss://") {
        return t.to_string();
    }
    let has_port = t.rsplit_once(':').is_some_and(|(h, p)| !h.ends_with(':') && p.parse::<u16>().is_ok());
    if has_port {
        format!("ws://{t}")
    } else {
        format!("ws://{t}:{}", crate::DEFAULT_PORT)
    }
}

fn denied() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "Challenge server login denied")
}

impl ChalClient {
    /// Logs in to the challenge server `target` (see [`server_url`]) over
    /// its lobby WebSocket, TLS for `wss://`.
    pub fn connect(target: &str, name: &str) -> std::io::Result<Self> {
        use async_tungstenite::tungstenite::Message as AMessage;
        use futures::{FutureExt, StreamExt};
        let server = server_url(target);
        let url = format!("{server}/chal");
        let login = ChalMsg::Login { protocol: PROTOCOL, name: name.into() }.encode();
        let (tx, rx) = channel();
        let (out, mut out_rx) = futures::channel::mpsc::unbounded::<Vec<u8>>();
        let (ready_tx, ready_rx) = channel::<std::io::Result<u32>>();
        thread::spawn(move || {
            smol::block_on(async move {
                let connect = async_tungstenite::smol::connect_async(url).fuse();
                let timeout = FutureExt::fuse(smol::Timer::after(Duration::from_secs(5)));
                futures::pin_mut!(connect, timeout);
                let mut ws = futures::select! {
                    r = connect => match r {
                        Ok((ws, _)) => ws,
                        Err(e) => {
                            let _ = ready_tx.send(Err(std::io::Error::other(e.to_string())));
                            return;
                        }
                    },
                    _ = timeout => {
                        let _ = ready_tx.send(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "no answer")));
                        return;
                    }
                };
                if ws.send(AMessage::Binary(login.into())).await.is_err() {
                    let _ = ready_tx.send(Err(denied()));
                    return;
                }
                // The Welcome.
                loop {
                    let next = ws.next().fuse();
                    futures::pin_mut!(next);
                    let m = futures::select! { m = next => m, _ = timeout => None };
                    match m {
                        Some(Ok(AMessage::Binary(b))) => match ChalMsg::decode(&b) {
                            Some(ChalMsg::Welcome { you }) => {
                                let _ = ready_tx.send(Ok(you));
                                break;
                            }
                            _ => {
                                let _ = ready_tx.send(Err(denied()));
                                return;
                            }
                        },
                        Some(Ok(AMessage::Ping(_) | AMessage::Pong(_) | AMessage::Text(_) | AMessage::Frame(_))) => {}
                        _ => {
                            let _ = ready_tx.send(Err(denied()));
                            return;
                        }
                    }
                }
                loop {
                    futures::select! {
                        m = ws.next().fuse() => match m {
                            Some(Ok(AMessage::Binary(b))) => {
                                if let Some(m) = ChalMsg::decode(&b) {
                                    if tx.send(Some(m)).is_err() {
                                        break;
                                    }
                                }
                            }
                            Some(Ok(AMessage::Close(_))) | Some(Err(_)) | None => {
                                let _ = tx.send(None);
                                break;
                            }
                            Some(Ok(_)) => {}
                        },
                        o = out_rx.next() => match o {
                            Some(d) => {
                                if ws.send(AMessage::Binary(d.into())).await.is_err() {
                                    let _ = tx.send(None);
                                    break;
                                }
                            }
                            // Dropped: say goodbye.
                            None => {
                                let _ = ws.close(None).await;
                                break;
                            }
                        },
                    }
                }
            });
        });
        let you = ready_rx.recv_timeout(Duration::from_secs(8)).map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "no answer"))??;
        Ok(Self { out, rx: Mutex::new(rx), server, you, sphere: Sphere::default(), ice: None, closed: false, kicked: false })
    }

    /// Takes in what the server sent; call every frame.
    pub fn poll(&mut self) {
        while let Ok(m) = self.rx.get_mut().unwrap().try_recv() {
            match m {
                Some(ChalMsg::State(s)) => self.sphere = s,
                Some(ChalMsg::Kicked) => self.kicked = true,
                Some(ChalMsg::Ice { stun, turn, username, credential }) => {
                    self.ice = Some(Ice { stun, turn, username: Some(username).filter(|u| !u.is_empty()), credential: Some(credential).filter(|c| !c.is_empty()) })
                }
                Some(ChalMsg::Bye) | None => self.closed = true,
                Some(_) => {}
            }
        }
    }

    pub fn send(&mut self, m: ChalMsg) {
        if self.out.unbounded_send(m.encode()).is_err() {
            self.closed = true;
        }
    }

    pub fn me(&self) -> Option<&SpherePlayer> {
        self.sphere.player(self.you)
    }

    /// The server's base URL for signaling ([`crate::signal`]).
    pub fn signal_base(&self) -> String {
        self.server.clone()
    }

    /// The STUN and TURN servers for this server's battles: the player's
    /// own when they set a TURN server, else the server's offer, else the
    /// player's.
    pub fn battle_ice(&self, own: &Ice) -> Ice {
        match &self.ice {
            Some(offer) if own.turn.is_empty() => offer.clone(),
            _ => own.clone(),
        }
    }

    /// The room of ring `r`'s battle, once its BattleMaster hosts it.
    pub fn battle_room(&self, r: u8) -> Option<String> {
        let ring = self.sphere.rings.get(r as usize)?;
        (!ring.room.is_empty()).then(|| ring.room.clone())
    }
}

impl Drop for ChalClient {
    fn drop(&mut self) {
        let _ = self.out.unbounded_send(ChalMsg::Bye.encode());
        self.out.close_channel();
    }
}

/// Searches the LAN (and this machine) for challenge servers for `wait`.
pub fn discover(wait: Duration) -> Vec<SocketAddr> {
    let mut found = Vec::new();
    let Ok(udp) = UdpSocket::bind(("0.0.0.0", 0)) else { return found };
    let _ = udp.set_broadcast(true);
    let _ = udp.set_read_timeout(Some(Duration::from_millis(50)));
    let targets = [SocketAddr::from(([255, 255, 255, 255], crate::DEFAULT_PORT)), SocketAddr::from(([127, 0, 0, 1], crate::DEFAULT_PORT))];
    let end = Instant::now() + wait;
    let mut next_probe = Instant::now();
    let mut buf = [0u8; 64];
    while Instant::now() < end {
        if Instant::now() >= next_probe {
            for t in targets {
                let _ = udp.send_to(PROBE, t);
            }
            next_probe = Instant::now() + Duration::from_millis(400);
        }
        if let Ok((n, from)) = udp.recv_from(&mut buf) {
            if n == REPLY.len() + 2 && &buf[..REPLY.len()] == REPLY {
                let port = u16::from_le_bytes([buf[REPLY.len()], buf[REPLY.len() + 1]]);
                let a = SocketAddr::new(from.ip(), port);
                if !found.contains(&a) {
                    found.push(a);
                }
            }
        }
    }
    // Prefer this machine's own server.
    found.sort_by_key(|a| !a.ip().is_loopback());
    found
}

/// Runs [`discover`] on a thread; the result arrives on the receiver.
pub fn discover_async(wait: Duration) -> Receiver<Vec<SocketAddr>> {
    let (tx, rx): (Sender<Vec<SocketAddr>>, _) = channel();
    thread::spawn(move || {
        let _ = tx.send(discover(wait));
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that start servers take turns: each server answers LAN
    /// searches on the one UDP port while it runs.
    static SERVERS: Mutex<()> = Mutex::new(());

    fn wait_for(c: &mut ChalClient, f: impl Fn(&Sphere) -> bool) -> bool {
        for _ in 0..300 {
            c.poll();
            if f(&c.sphere) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn messages_round_trip() {
        let mut s = Sphere::new("LAN Server");
        s.players.push(SpherePlayer { id: 3, name: "Ken".into(), zone: 1, x: -5, y: 700, ring: Some((7, 2)), ready: true, linked: true, color: 4 });
        s.rings[7].master = Some(3);
        s.rings[7].excluded.push("windWalker".into());
        s.rings[7].room = "3-7-12345".into();
        let msgs = vec![
            ChalMsg::Login { protocol: PROTOCOL, name: "Ken".into() },
            ChalMsg::Welcome { you: 3 },
            ChalMsg::State(s),
            ChalMsg::Sail { x: 10, y: -20 },
            ChalMsg::Zone(2),
            ChalMsg::Join { ring: 7, slot: 2 },
            ChalMsg::Leave,
            ChalMsg::Ready(true),
            ChalMsg::Linked(false),
            ChalMsg::Host { room: "r".into() },
            ChalMsg::SetOption { index: 1, value: 2 },
            ChalMsg::Exclude { unit: "x".into(), on: true },
            ChalMsg::Kick(4),
            ChalMsg::Start,
            ChalMsg::Kicked,
            ChalMsg::Bye,
            ChalMsg::Ice { stun: vec!["stun:s".into()], turn: vec!["turn:t:3478".into()], username: "1:ns2".into(), credential: "c".into() },
        ];
        for m in msgs {
            assert_eq!(ChalMsg::decode(&m.encode()), Some(m));
        }
    }

    #[test]
    fn rings_masters_options_and_kicks() {
        let _turn = SERVERS.lock().unwrap_or_else(|e| e.into_inner());
        let server = ChalServer::start(0, "LAN Server").unwrap();
        let addr = format!("127.0.0.1:{}", server.addr.port());
        let mut a = ChalClient::connect(&addr, "Ann").unwrap();
        let mut b = ChalClient::connect(&addr, "Bob").unwrap();
        assert!(wait_for(&mut a, |s| s.players.len() == 2));
        assert_eq!(a.sphere.name, "LAN Server");
        // The first on a ring is its BattleMaster, with the first colour.
        a.send(ChalMsg::Join { ring: 1, slot: 0 });
        assert!(wait_for(&mut a, |s| s.rings[1].master == Some(1)));
        a.send(ChalMsg::Host { room: "1-1-9".into() });
        assert!(wait_for(&mut b, |s| s.rings[1].room == "1-1-9"));
        assert_eq!(b.battle_room(1).as_deref(), Some("1-1-9"));
        // Only the BattleMaster names the room.
        b.send(ChalMsg::Host { room: "x".into() });
        // Bob may not take Ann's slot; he takes another.
        b.send(ChalMsg::Join { ring: 1, slot: 0 });
        b.send(ChalMsg::Join { ring: 1, slot: 4 });
        assert!(wait_for(&mut a, |s| s.player(2).is_some_and(|p| p.ring == Some((1, 4)))));
        let bob = a.sphere.player(2).unwrap().clone();
        assert_eq!((bob.color, bob.linked), (2, false));
        assert!(!a.sphere.can_start(1));
        b.send(ChalMsg::Linked(true));
        b.send(ChalMsg::Ready(true));
        a.send(ChalMsg::Ready(true));
        assert!(wait_for(&mut a, |s| s.can_start(1)));
        // A rules change unchecks everyone; only the BattleMaster may make it.
        b.send(ChalMsg::SetOption { index: 0, value: 0 });
        a.send(ChalMsg::SetOption { index: 0, value: 2 });
        assert!(wait_for(&mut a, |s| s.rings[1].options[0] == 2 && !s.can_start(1)));
        assert!(a.sphere.on_ring(1).iter().all(|p| !p.ready));
        // Kicked off, Bob cannot come back while Ann is BattleMaster.
        a.send(ChalMsg::Kick(2));
        assert!(wait_for(&mut b, |s| s.player(2).is_some_and(|p| p.ring.is_none())));
        for _ in 0..50 {
            b.poll();
            if b.kicked {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(b.kicked);
        b.send(ChalMsg::Join { ring: 1, slot: 5 });
        // The server takes each player's messages in order: once Bob's sail
        // shows, his join has been turned down.
        b.send(ChalMsg::Sail { x: 640, y: 640 });
        assert!(wait_for(&mut b, |s| s.player(2).is_some_and(|p| (p.x, p.y) == (640, 640))));
        assert!(b.sphere.player(2).unwrap().ring.is_none());
        a.send(ChalMsg::Sail { x: 100, y: 100 });
        // Ann sailed off: the ring is free, and so is Bob.
        assert!(wait_for(&mut b, |s| s.rings[1].master.is_none() && s.rings[1].kicked.is_empty()));
        b.send(ChalMsg::Join { ring: 1, slot: 5 });
        assert!(wait_for(&mut b, |s| s.rings[1].master == Some(2)));
        // Leaving the server takes Bob off the ring.
        drop(b);
        assert!(wait_for(&mut a, |s| s.players.len() == 1 && s.rings[1].master.is_none()));
    }

    /// A search finds the server on this machine through its UDP answer
    /// (when the LAN search port is free for the test's server).
    #[test]
    fn lan_search_finds_a_server() {
        let _turn = SERVERS.lock().unwrap_or_else(|e| e.into_inner());
        // Let a server of an earlier test free the port.
        thread::sleep(Duration::from_millis(300));
        let free = UdpSocket::bind(("0.0.0.0", crate::DEFAULT_PORT)).is_ok();
        let server = ChalServer::start(0, "LAN Server").unwrap();
        if !free {
            return;
        }
        let found = discover(Duration::from_millis(800));
        assert!(found.iter().any(|a| a.port() == server.addr.port()), "{found:?}");
        drop(server);
    }

    /// TURN credentials as coturn's `use-auth-secret` checks them.
    #[test]
    fn turn_credentials() {
        let mut o = ServerOptions::lan(0, "x");
        assert_eq!(o.ice_for(7, 0), None);
        o.turn = vec!["turn:turn.example:3478".into()];
        o.turn_secret = Some("s3cret".into());
        let Some(ChalMsg::Ice { username, credential, turn, .. }) = o.ice_for(7, 0) else { panic!() };
        assert_eq!((username.as_str(), credential.as_str(), turn.len()), ("86400:ns7", "A4XTBk/9Z6u2/udr8AywKfx42bE=", 1));
        assert_eq!(server_url("10.0.0.5"), "ws://10.0.0.5:6800");
        assert_eq!(server_url("10.0.0.5:7000"), "ws://10.0.0.5:7000");
        assert_eq!(server_url("wss://netstorm.example/"), "wss://netstorm.example");
    }

    #[test]
    fn slots_go_round_the_ring() {
        let a: Vec<i32> = (0..SLOTS).map(|s| slot_angle(s).to_degrees().round() as i32).collect();
        assert_eq!(a, [-89, -44, 0, 45, 89, 134, 180, -135]);
    }
}
