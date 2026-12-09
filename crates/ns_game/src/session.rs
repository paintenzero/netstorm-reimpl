//! Drives the simulation at its fixed rate through the active session
//! (local, hosting or joined).

use std::sync::Arc;

use bevy::prelude::*;
use ns_net::{Client, ClientState, Host, HASH_EVERY};
use ns_sim::world::EntityId;
use ns_sim::{Command, Event, MatchSetup, PlayerId, Rules, World, TICK_HZ};

pub enum Net {
    Local,
    Host(Host),
    Client(Client),
}

#[derive(Resource)]
pub struct Game {
    pub world: World,
    pub me: PlayerId,
    pub net: Net,
    pub outbox: Vec<Command>,
    pub accumulator: f64,
    /// Simulation speed multiplier (local games only).
    pub speed: f64,
    pub paused: bool,
    /// Events produced since the renderer last drained them.
    pub events: Vec<Event>,
    pub messages: Vec<(f64, String)>,
    pub desync: Option<u64>,
    /// Let the computer play the local seat (sends real network inputs).
    pub autopilot: bool,
    last_autopilot: u64,
    /// Interface sounds requested this frame (played with the event sounds).
    pub ui_sounds: Vec<String>,
    /// How this match was started (for Restart Mission and Main Menu).
    pub(crate) origin: crate::Start,
    /// The campaign mission being played.
    pub mission: Option<String>,
    /// The Chat Window's lines, oldest first.
    pub chat: Vec<ChatLine>,
    /// Players whose chat is ignored (bit `id`, "Ignore chat").
    pub ignored: u32,
    /// The last units placed by this player, newest last (`Tab`).
    pub recent: Vec<EntityId>,
    /// Where this player last lost a unit (`U`).
    pub last_lost: Option<(i32, i32)>,
    /// Players who asked this one for an alliance.
    pub alliance_offers: Vec<PlayerId>,
    /// What the player just did, for the tutorial's step.
    pub cue: Option<crate::tutorial::Cue>,
    /// Events the tutorial's step has yet to see.
    pub seen: Vec<Event>,
    /// Sacrifices (victim, by) whose pages are still to open.
    pub sacrifices: Vec<(PlayerId, PlayerId)>,
    /// This battle has been counted in the player's record.
    pub counted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatLine {
    pub from: PlayerId,
    /// Recipients (bit `id`; 0 is everybody).
    pub to: u32,
    /// Sent to this player alone: the name is shown as `<<name>>`.
    pub private: bool,
    pub text: String,
    /// When it arrived (shown over the board while the window is hidden).
    pub at: f64,
}

impl Game {
    pub fn new(setup: &MatchSetup, rules: Arc<Rules>, me: PlayerId, net: Net) -> Self {
        Self {
            world: setup.build(rules),
            me,
            net,
            outbox: Vec::new(),
            accumulator: 0.0,
            speed: 1.0,
            paused: false,
            events: Vec::new(),
            messages: Vec::new(),
            desync: None,
            autopilot: false,
            last_autopilot: 0,
            ui_sounds: Vec::new(),
            origin: crate::Start::Menu,
            mission: None,
            chat: Vec::new(),
            ignored: 0,
            recent: Vec::new(),
            last_lost: None,
            alliance_offers: Vec::new(),
            cue: None,
            seen: Vec::new(),
            sacrifices: Vec::new(),
            counted: false,
        }
    }

    pub fn issue(&mut self, kind: ns_sim::CommandKind) {
        if matches!(kind, ns_sim::CommandKind::Sell { .. }) {
            self.cue = Some(crate::tutorial::Cue::Salvage);
        }
        self.outbox.push(Command { player: self.me, kind });
    }

    pub fn say(&mut self, now: f64, text: impl Into<String>) {
        self.messages.push((now, text.into()));
        if self.messages.len() > 6 {
            self.messages.remove(0);
        }
    }

    pub(crate) fn step(&mut self, cmds: &[Command]) {
        let ev = self.world.step(cmds);
        if self.seen.len() < 256 {
            let thunder = |k: &str| k.to_ascii_lowercase().contains("thunder");
            self.seen.extend(
                ev.iter()
                    .filter(|e| match e {
                        Event::Hit { kind, .. } => thunder(kind),
                        Event::CrystalDelivered { .. } | Event::Sacrificed { .. } | Event::SpellLearned { .. } => true,
                        _ => false,
                    })
                    .cloned(),
            );
        }
        self.events.extend(ev);
    }
}

pub fn advance(time: Res<Time>, game: Option<ResMut<Game>>) {
    let Some(mut game) = game else { return };
    let g = &mut *game;
    let alive = g.world.player(g.me).is_some_and(|p| p.alive);
    if g.autopilot && alive && g.world.winner.is_none() && g.world.tick >= g.last_autopilot + TICK_HZ as u64 {
        g.last_autopilot = g.world.tick;
        let moves = ns_sim::ai::advise(&g.world, g.me);
        g.outbox.extend(moves);
    }
    let dt = 1.0 / TICK_HZ as f64;
    match &mut g.net {
        Net::Client(_) => {
            let Net::Client(c) = &mut g.net else { unreachable!() };
            c.submit(std::mem::take(&mut g.outbox));
            c.poll();
            if let Some(t) = c.desync {
                g.desync = Some(t);
            }
            // Execute every turn received, catching up if behind.
            let mut n = 0;
            while n < 32 {
                let Net::Client(c) = &mut g.net else { unreachable!() };
                let Some((_, cmds)) = c.next_turn() else { break };
                g.step(&cmds);
                if g.world.tick % HASH_EVERY == 0 {
                    let sum = g.world.checksum();
                    if let Net::Client(c) = &mut g.net {
                        c.report_hash(g.world.tick, sum);
                    }
                }
                n += 1;
            }
            if let Net::Client(c) = &g.net {
                if matches!(c.state, ClientState::Closed) && g.world.winner.is_none() {
                    g.paused = true;
                }
            }
        }
        _ => {
            if g.paused || g.world.winner.is_some() {
                return;
            }
            g.accumulator += time.delta_secs_f64() * g.speed;
            let mut budget = 64;
            while g.accumulator >= dt && budget > 0 && g.world.winner.is_none() {
                g.accumulator -= dt;
                budget -= 1;
                let own = std::mem::take(&mut g.outbox);
                let cmds = match &mut g.net {
                    Net::Host(h) => h.turn(g.world.tick, own),
                    _ => own,
                };
                g.step(&cmds);
                if let Net::Host(h) = &mut g.net {
                    if g.world.tick % HASH_EVERY == 0 {
                        h.record_hash(g.world.tick, g.world.checksum());
                    }
                    if let Some(t) = h.desync {
                        g.desync = Some(t);
                    }
                }
            }
            if budget == 0 {
                g.accumulator = 0.0;
            }
        }
    }
}
