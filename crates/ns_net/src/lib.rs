//! Lockstep multiplayer, peer to peer.
//!
//! Topology: one host, any number of clients (star). They talk over
//! [`link::Links`]: TCP for a direct `--host`/`--join`, WebRTC data
//! channels for the Serenisphere's battles (natively and in a browser),
//! whose server only introduces the players ([`signal`]). The host paces the
//! game: every simulation tick it packs the commands it received (its own
//! and the clients') into a `Turn` and broadcasts it. Every peer executes
//! exactly the same turns in the same order, so the deterministic
//! simulation stays identical. Peers report state checksums periodically;
//! the host flags a desync if any differs.
//!
//! Messages: a tag byte, then the fields, little-endian.

use std::collections::{BTreeMap, VecDeque};
use std::net::{SocketAddr, ToSocketAddrs};

use ns_sim::{codec, Command, Knowledge, MatchSetup, PlayerId, PlayerSetup};

pub mod chal;
pub mod link;
pub mod signal;

pub use link::{Ice, LinkEvent, LinkId, Links};

pub const DEFAULT_PORT: u16 = 6800; // NetStorm's own port (rootservers.dat)
const PROTOCOL: u32 = 0x4E53_0004; // "NS" v4: Knowledge, the home's seed and its kept buildings travel
pub const HASH_EVERY: u64 = 100;

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// A guest's name and the Knowledge he brings.
    Hello { protocol: u32, name: String, knowledge: Knowledge },
    Lobby { names: Vec<String> },
    Start { setup: WireSetup, you: PlayerId },
    Input { cmds: Vec<Command> },
    Turn { tick: u64, cmds: Vec<Command> },
    Hash { tick: u64, sum: u64 },
    Desync { tick: u64 },
    Bye,
}

/// The parts of a [`MatchSetup`] that travel over the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct WireSetup {
    pub seed: u64,
    pub width: i32,
    pub height: i32,
    pub neutral_islands: u32,
    pub players: Vec<WirePlayer>,
    pub slots: Vec<u8>,
    pub options: Vec<u8>,
    pub excluded: Vec<String>,
}

/// A player of a [`WireSetup`].
#[derive(Debug, Clone, PartialEq)]
pub struct WirePlayer {
    pub name: String,
    pub color: String,
    pub team: u8,
    pub ai: bool,
    pub power: i64,
    pub knowledge: Knowledge,
}

impl From<&MatchSetup> for WireSetup {
    fn from(s: &MatchSetup) -> Self {
        Self {
            seed: s.seed,
            width: s.width,
            height: s.height,
            neutral_islands: s.neutral_islands,
            players: s
                .players
                .iter()
                .map(|p| WirePlayer { name: p.name.clone(), color: p.color.clone(), team: p.team, ai: p.ai, power: p.storm_power, knowledge: p.knowledge() })
                .collect(),
            slots: s.slots.clone(),
            options: s.options.clone(),
            excluded: s.excluded.clone(),
        }
    }
}

impl From<&WireSetup> for MatchSetup {
    fn from(w: &WireSetup) -> Self {
        MatchSetup {
            seed: w.seed,
            width: w.width,
            height: w.height,
            neutral_islands: w.neutral_islands,
            players: w
                .players
                .iter()
                .map(|p| {
                    let mut s = PlayerSetup {
                        name: p.name.clone(),
                        color: p.color.clone(),
                        team: p.team,
                        ai: p.ai,
                        storm_power: p.power,
                        tech: Vec::new(),
                        prod: Vec::new(),
                        allowed: Vec::new(),
                        idle: false,
                        no_temple: false,
                        altar: 1,
                        rank: 0,
                        basics: Vec::new(),
                        home: 0,
                        fort: Vec::new(),
                        ai_params: Default::default(),
                    };
                    s.know(&p.knowledge);
                    s
                })
                .collect(),
            slots: w.slots.clone(),
            options: w.options.clone(),
            excluded: w.excluded.clone(),
            map: None,
            more_geysers: true,
        }
    }
}

// ----------------------------------------------------------------------
// Encoding
// ----------------------------------------------------------------------

pub(crate) struct W(pub(crate) Vec<u8>);
impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v)
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes())
    }
    fn strs(&mut self, v: &[String]) {
        self.u32(v.len() as u32);
        for s in v {
            self.str(s);
        }
    }
    fn knowledge(&mut self, k: &Knowledge) {
        self.strs(&k.tech);
        self.u8(k.altar);
        self.u8(k.rank);
        self.strs(&k.basics);
        self.u8(k.home);
        self.u32(k.fort.len().min(ns_sim::mapgen::MAX_KEPT) as u32);
        for b in k.fort.iter().take(ns_sim::mapgen::MAX_KEPT) {
            self.str(&b.type_name);
            self.0.extend_from_slice(&b.x.to_le_bytes());
            self.0.extend_from_slice(&b.y.to_le_bytes());
            self.u8(b.facing);
            self.u8(b.upgrades);
        }
    }
    fn cmds(&mut self, c: &[Command]) {
        self.u32(c.len() as u32);
        for c in c {
            codec::encode(c, &mut self.0);
        }
    }
}

pub(crate) struct R<'a>(pub(crate) &'a [u8], pub(crate) usize);
impl R<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.0.get(self.1..self.1 + n)?;
        self.1 += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn strs(&mut self) -> Option<Vec<String>> {
        let n = self.u32()? as usize;
        let mut v = Vec::new();
        for _ in 0..n.min(512) {
            v.push(self.str()?);
        }
        Some(v)
    }
    fn knowledge(&mut self) -> Option<Knowledge> {
        let mut k = Knowledge { tech: self.strs()?, altar: self.u8()?, rank: self.u8()?, basics: self.strs()?, home: self.u8()?, fort: Vec::new() };
        let n = self.u32()? as usize;
        if n > ns_sim::mapgen::MAX_KEPT {
            return None;
        }
        for _ in 0..n {
            let type_name = self.str()?;
            let x = i16::from_le_bytes(self.take(2)?.try_into().ok()?);
            let y = i16::from_le_bytes(self.take(2)?.try_into().ok()?);
            k.fort.push(ns_sim::Kept { type_name, x, y, facing: self.u8()?, upgrades: self.u8()? });
        }
        Some(k)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        if n > 1 << 16 {
            return None;
        }
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn cmds(&mut self) -> Option<Vec<Command>> {
        let n = self.u32()? as usize;
        if n > 10_000 {
            return None;
        }
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(codec::decode(self.0, &mut self.1)?);
        }
        Some(v)
    }
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W(Vec::new());
        match self {
            Msg::Hello { protocol, name, knowledge } => {
                w.u8(1);
                w.u32(*protocol);
                w.str(name);
                w.knowledge(knowledge);
            }
            Msg::Lobby { names } => {
                w.u8(2);
                w.u32(names.len() as u32);
                for n in names {
                    w.str(n);
                }
            }
            Msg::Start { setup, you } => {
                w.u8(3);
                w.u64(setup.seed);
                w.u32(setup.width as u32);
                w.u32(setup.height as u32);
                w.u32(setup.neutral_islands);
                w.u32(setup.players.len() as u32);
                for p in &setup.players {
                    w.str(&p.name);
                    w.str(&p.color);
                    w.u8(p.team);
                    w.u8(p.ai as u8);
                    w.u64(p.power as u64);
                    w.knowledge(&p.knowledge);
                }
                for list in [&setup.slots, &setup.options] {
                    w.u32(list.len() as u32);
                    for &v in list.iter() {
                        w.u8(v);
                    }
                }
                w.u32(setup.excluded.len() as u32);
                for name in &setup.excluded {
                    w.str(name);
                }
                w.u8(*you);
            }
            Msg::Input { cmds } => {
                w.u8(4);
                w.cmds(cmds);
            }
            Msg::Turn { tick, cmds } => {
                w.u8(5);
                w.u64(*tick);
                w.cmds(cmds);
            }
            Msg::Hash { tick, sum } => {
                w.u8(6);
                w.u64(*tick);
                w.u64(*sum);
            }
            Msg::Desync { tick } => {
                w.u8(7);
                w.u64(*tick);
            }
            Msg::Bye => w.u8(8),
        }
        w.0
    }

    pub fn decode(d: &[u8]) -> Option<Msg> {
        let mut r = R(d, 0);
        Some(match r.u8()? {
            1 => Msg::Hello { protocol: r.u32()?, name: r.str()?, knowledge: r.knowledge()? },
            2 => {
                let n = r.u32()? as usize;
                let mut names = Vec::new();
                for _ in 0..n.min(64) {
                    names.push(r.str()?);
                }
                Msg::Lobby { names }
            }
            3 => {
                let seed = r.u64()?;
                let width = r.u32()? as i32;
                let height = r.u32()? as i32;
                let neutral_islands = r.u32()?;
                let n = r.u32()? as usize;
                let mut players = Vec::new();
                for _ in 0..n.min(16) {
                    players.push(WirePlayer { name: r.str()?, color: r.str()?, team: r.u8()?, ai: r.u8()? != 0, power: r.u64()? as i64, knowledge: r.knowledge()? });
                }
                let mut lists = [Vec::new(), Vec::new()];
                for list in lists.iter_mut() {
                    let n = r.u32()? as usize;
                    for _ in 0..n.min(32) {
                        list.push(r.u8()?);
                    }
                }
                let [slots, options] = lists;
                let n = r.u32()? as usize;
                let mut excluded = Vec::new();
                for _ in 0..n.min(256) {
                    excluded.push(r.str()?);
                }
                Msg::Start { setup: WireSetup { seed, width, height, neutral_islands, players, slots, options, excluded }, you: r.u8()? }
            }
            4 => Msg::Input { cmds: r.cmds()? },
            5 => Msg::Turn { tick: r.u64()?, cmds: r.cmds()? },
            6 => Msg::Hash { tick: r.u64()?, sum: r.u64()? },
            7 => Msg::Desync { tick: r.u64()? },
            8 => Msg::Bye,
            _ => return None,
        })
    }
}

// ----------------------------------------------------------------------
// Host
// ----------------------------------------------------------------------

struct Peer {
    link: LinkId,
    name: String,
    knowledge: Knowledge,
    player: PlayerId,
    connected: bool,
}

pub struct Host {
    links: Links,
    peers: Vec<Peer>,
    /// Where a TCP host listens (unspecified for WebRTC).
    pub addr: SocketAddr,
    inbox: Vec<Command>,
    own_hashes: BTreeMap<u64, u64>,
    started: bool,
    pub desync: Option<u64>,
    pub log: Vec<String>,
    /// The links are gone: a WebRTC host lost its signaling server (or a
    /// room's host was already there).
    pub closed: bool,
}

impl Host {
    /// Hosts over TCP on `port` (0 picks a free one).
    pub fn listen(port: u16) -> std::io::Result<Self> {
        Ok(Self::over(Links::tcp_listen(port)?))
    }

    /// Hosts over WebRTC, signaling through `url` (see
    /// [`signal::host_url`]).
    pub fn rtc(url: &str, ice: &Ice) -> Self {
        Self::over(Links::rtc(url, ice))
    }

    fn over(links: Links) -> Self {
        Self {
            addr: links.addr.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0))),
            links,
            peers: Vec::new(),
            inbox: Vec::new(),
            own_hashes: BTreeMap::new(),
            started: false,
            desync: None,
            log: Vec::new(),
            closed: false,
        }
    }

    /// Takes in what the guests sent: arrivals and departures before the
    /// start; call every frame.
    pub fn poll(&mut self) {
        self.drain();
    }

    pub fn lobby(&self) -> Vec<String> {
        self.peers.iter().filter(|p| p.connected).map(|p| p.name.clone()).collect()
    }

    /// The Knowledge each guest of [`Host::lobby`] brings, in that order.
    pub fn lobby_knowledge(&self) -> Vec<Knowledge> {
        self.peers.iter().filter(|p| p.connected).map(|p| p.knowledge.clone()).collect()
    }

    /// Starts the match: the host is player 1, connected clients take the
    /// next human slots in [`Host::lobby`] order (the setup must list them
    /// first), AIs follow.
    pub fn start(&mut self, setup: &MatchSetup) {
        let wire = WireSetup::from(setup);
        let mut next = 2;
        for p in self.peers.iter_mut().filter(|p| p.connected) {
            p.player = next;
            next += 1;
            self.links.send(p.link, Msg::Start { setup: wire.clone(), you: p.player }.encode());
        }
        self.started = true;
    }

    fn peer(&mut self, link: LinkId) -> Option<&mut Peer> {
        self.peers.iter_mut().find(|p| p.link == link && p.connected)
    }

    fn drain(&mut self) {
        while let Some(ev) = self.links.try_event() {
            match ev {
                LinkEvent::Data(link, d) => match Msg::decode(&d) {
                    Some(Msg::Hello { protocol, name, knowledge }) => {
                        if protocol != PROTOCOL || self.started || self.peers.iter().any(|p| p.link == link) {
                            self.links.send(link, Msg::Bye.encode());
                            self.links.close(link);
                            continue;
                        }
                        self.peers.push(Peer { link, name, knowledge, player: 0, connected: true });
                        self.broadcast(&Msg::Lobby { names: self.lobby() });
                    }
                    Some(Msg::Input { cmds }) => {
                        if let Some(p) = self.peer(link) {
                            let player = p.player;
                            // Clients may only command their own player.
                            self.inbox.extend(cmds.into_iter().filter(|c| c.player == player));
                        }
                    }
                    Some(Msg::Hash { tick, sum }) => {
                        if let Some(&mine) = self.own_hashes.get(&tick) {
                            if mine != sum && self.desync.is_none() {
                                self.desync = Some(tick);
                                self.log.push(format!("desync with peer {link} at tick {tick}"));
                                self.broadcast(&Msg::Desync { tick });
                            }
                        }
                    }
                    Some(Msg::Bye) => self.gone(link),
                    _ => {}
                },
                LinkEvent::Down(link) => self.gone(link),
                LinkEvent::Up(_) => {}
                LinkEvent::Closed => {
                    self.closed = true;
                    self.log.push("the signaling server closed".into());
                }
            }
        }
    }

    fn gone(&mut self, link: LinkId) {
        if let Some(p) = self.peer(link) {
            p.connected = false;
            let name = p.name.clone();
            self.log.push(format!("{name} left"));
            if !self.started {
                self.broadcast(&Msg::Lobby { names: self.lobby() });
            }
        }
    }

    fn broadcast(&self, m: &Msg) {
        let data = m.encode();
        for p in self.peers.iter().filter(|p| p.connected) {
            self.links.send(p.link, data.clone());
        }
    }

    /// Produces the turn for `tick` from the host's own commands plus
    /// everything received from clients, and broadcasts it.
    pub fn turn(&mut self, tick: u64, own: Vec<Command>) -> Vec<Command> {
        self.drain();
        let mut cmds = own;
        cmds.append(&mut self.inbox);
        if self.started {
            self.broadcast(&Msg::Turn { tick, cmds: cmds.clone() });
        }
        cmds
    }

    /// Records the host's checksum *after* executing `tick`.
    pub fn record_hash(&mut self, tick: u64, sum: u64) {
        self.own_hashes.insert(tick, sum);
        while self.own_hashes.len() > 64 {
            let first = *self.own_hashes.keys().next().unwrap();
            self.own_hashes.remove(&first);
        }
        self.drain();
    }

    pub fn shutdown(&self) {
        self.broadcast(&Msg::Bye);
    }
}

// ----------------------------------------------------------------------
// Client
// ----------------------------------------------------------------------

pub enum ClientState {
    Lobby(Vec<String>),
    Started { setup: MatchSetup, you: PlayerId },
    Closed,
}

pub struct Client {
    links: Links,
    host: Option<LinkId>,
    hello: Vec<u8>,
    turns: VecDeque<(u64, Vec<Command>)>,
    pub state: ClientState,
    pub desync: Option<u64>,
    pub host_tick: u64,
}

impl Client {
    /// Joins the TCP host at `addr`.
    pub fn connect(addr: impl ToSocketAddrs, name: &str, knowledge: &Knowledge) -> std::io::Result<Self> {
        Ok(Self::over(Links::tcp_connect(addr)?, name, knowledge))
    }

    /// Joins a WebRTC host, signaling through `url` (see
    /// [`signal::guest_url`]); the lobby stays empty until the host answers.
    pub fn rtc(url: &str, ice: &Ice, name: &str, knowledge: &Knowledge) -> Self {
        Self::over(Links::rtc(url, ice), name, knowledge)
    }

    fn over(links: Links, name: &str, knowledge: &Knowledge) -> Self {
        let hello = Msg::Hello { protocol: PROTOCOL, name: name.into(), knowledge: knowledge.clone() }.encode();
        let mut c = Self { links, host: None, hello, turns: VecDeque::new(), state: ClientState::Lobby(Vec::new()), desync: None, host_tick: 0 };
        c.poll();
        c
    }

    /// Processes incoming messages; call every frame.
    pub fn poll(&mut self) {
        while let Some(ev) = self.links.try_event() {
            match ev {
                LinkEvent::Up(id) if self.host.is_none() => {
                    self.host = Some(id);
                    self.links.send(id, self.hello.clone());
                }
                LinkEvent::Data(id, d) if Some(id) == self.host => match Msg::decode(&d) {
                    Some(Msg::Lobby { names }) => {
                        if let ClientState::Lobby(_) = self.state {
                            self.state = ClientState::Lobby(names);
                        }
                    }
                    Some(Msg::Start { setup, you }) => {
                        self.state = ClientState::Started { setup: MatchSetup::from(&setup), you };
                    }
                    Some(Msg::Turn { tick, cmds }) => {
                        self.host_tick = tick;
                        self.turns.push_back((tick, cmds));
                    }
                    Some(Msg::Desync { tick }) => self.desync = Some(tick),
                    Some(Msg::Bye) => self.state = ClientState::Closed,
                    _ => {}
                },
                LinkEvent::Down(id) if Some(id) == self.host => self.state = ClientState::Closed,
                LinkEvent::Closed => self.state = ClientState::Closed,
                _ => {}
            }
        }
    }

    fn send(&self, m: &Msg) {
        if let Some(h) = self.host {
            self.links.send(h, m.encode());
        }
    }

    pub fn submit(&mut self, cmds: Vec<Command>) {
        if !cmds.is_empty() {
            self.send(&Msg::Input { cmds });
        }
    }

    /// Next turn to execute, if the host has sent it.
    pub fn next_turn(&mut self) -> Option<(u64, Vec<Command>)> {
        self.turns.pop_front()
    }

    pub fn buffered(&self) -> usize {
        self.turns.len()
    }

    pub fn report_hash(&mut self, tick: u64, sum: u64) {
        self.send(&Msg::Hash { tick, sum });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ns_sim::{CommandKind, Rules, World};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn messages_round_trip() {
        let setup = MatchSetup::skirmish(9, 2, 1);
        let msgs = vec![
            Msg::Hello { protocol: PROTOCOL, name: "Ken".into(), knowledge: Knowledge { tech: vec!["suncannon".into()], altar: 2, rank: 3, basics: vec!["sunarcher".into()], home: 77, fort: vec![ns_sim::Kept { type_name: "sunarcher".into(), x: 7, y: -2, facing: 6, upgrades: 0 }] } },
            Msg::Lobby { names: vec!["a".into(), "b".into()] },
            Msg::Start { setup: WireSetup::from(&setup), you: 2 },
            Msg::Turn {
                tick: 77,
                cmds: vec![Command { player: 2, kind: CommandKind::Bridge { slot: 0, x: 1, y: 2, rotation: 1 } }],
            },
            Msg::Hash { tick: 100, sum: 0xDEAD_BEEF },
            Msg::Desync { tick: 5 },
            Msg::Bye,
        ];
        for m in msgs {
            assert_eq!(Msg::decode(&m.encode()), Some(m));
        }
    }

    /// Host and client run the same match over loopback TCP and must agree
    /// on every checksum.
    #[test]
    fn loopback_lockstep_stays_in_sync() {
        let host = Host::listen(0).unwrap();
        let port = host.addr.port();
        let client = Client::connect(("127.0.0.1", port), "guest", &Knowledge::default()).unwrap();
        lockstep(host, client, 200);
    }

    /// The same over WebRTC, the two finding each other through a
    /// Serenisphere server's signaling; it carries no battle traffic.
    #[test]
    fn webrtc_lockstep_stays_in_sync() {
        let server = chal::ChalServer::start(0, "LAN Server").unwrap();
        let base = format!("ws://127.0.0.1:{}", server.addr.port());
        // Same machine: no STUN server needed.
        let ice = Ice { stun: Vec::new(), ..Ice::default() };
        // The guest may come first; it is introduced when the host is in.
        let client = Client::rtc(&signal::guest_url(&base, "1-2-3"), &ice, "guest", &Knowledge::default());
        thread::sleep(Duration::from_millis(200));
        let host = Host::rtc(&signal::host_url(&base, "1-2-3"), &ice);
        // Once the room has its host, a second one is turned away.
        thread::sleep(Duration::from_millis(500));
        let mut other = Host::rtc(&signal::host_url(&base, "1-2-3"), &ice);
        for _ in 0..300 {
            other.poll();
            if other.closed {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(other.closed, "a room has one host");
        lockstep(host, client, 1500);
    }

    fn lockstep(mut host: Host, mut client: Client, tries: usize) {
        let rules = Arc::new(Rules::builtin());
        for _ in 0..tries {
            client.poll();
            host.poll();
            if host.lobby().len() == 1 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(host.lobby(), vec!["guest"]);
        let setup = MatchSetup::skirmish(31337, 2, 1);
        host.start(&setup);
        let mut you = 0;
        for _ in 0..200 {
            client.poll();
            if let ClientState::Started { you: y, .. } = client.state {
                you = y;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(you, 2);
        let mut hw = setup.build(rules.clone());
        let mut cw = match &client.state {
            ClientState::Started { setup, .. } => setup.build(rules.clone()),
            _ => unreachable!(),
        };
        assert_eq!(hw.checksum(), cw.checksum(), "same setup, same world");
        // The guest surrenders after a while; the host plays on.
        for tick in 0..400u64 {
            if tick == 150 {
                client.submit(vec![Command { player: you, kind: CommandKind::Surrender }]);
                thread::sleep(Duration::from_millis(20));
            }
            let cmds = host.turn(tick, Vec::new());
            hw.step(&cmds);
            if hw.tick % HASH_EVERY == 0 {
                host.record_hash(hw.tick, hw.checksum());
            }
            // Client catches up on whatever has arrived.
            client.poll();
            while let Some((t, cmds)) = client.next_turn() {
                assert_eq!(t, cw.tick);
                cw.step(&cmds);
                if cw.tick % HASH_EVERY == 0 {
                    client.report_hash(cw.tick, cw.checksum());
                }
            }
        }
        for _ in 0..100 {
            client.poll();
            while let Some((_, cmds)) = client.next_turn() {
                cw.step(&cmds);
            }
            if cw.tick == hw.tick {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(cw.tick, hw.tick);
        assert_eq!(cw.checksum(), hw.checksum());
        assert!(!hw.player(you).unwrap().alive, "surrender travelled through the host");
        thread::sleep(Duration::from_millis(50));
        host.record_hash(hw.tick, hw.checksum());
        assert_eq!(host.desync, None);
        let _ = World::new;
    }
}
