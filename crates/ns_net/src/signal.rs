//! The signaling server: how a battle's players find each other for
//! WebRTC.
//!
//! It runs in the Serenisphere's server, on the same port as the lobby (a
//! WebSocket at `/chal`), and passes WebRTC connection offers between a
//! battle's host and its guests; the battle itself then goes peer to peer
//! ([`crate::link::Links::rtc`]). It speaks matchbox's signaling protocol,
//! so the same client works natively and in a browser.
//!
//! Each battle is a room with a star shape: the BattleMaster's game is its
//! host (`/h~ROOM`) and every guest (`/j~ROOM`) connects to the host alone.
//! A guest may come before the host; it is introduced once the host is in.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::extract::ws::Message;
use futures::StreamExt;
use matchbox_protocol::{JsonPeerEvent, PeerId, PeerRequest};
use matchbox_signaling::common_logic::{parse_request, SignalingChannel};
use matchbox_signaling::{NoCallbacks, SignalingState, SignalingTopology, WsStateMeta};

/// The URL a battle's host signals through, from the server's base URL
/// (`ws://host:port`).
pub fn host_url(base: &str, room: &str) -> String {
    format!("{}/h~{room}", base.trim_end_matches('/'))
}

/// The URL a battle's guest signals through.
pub fn guest_url(base: &str, room: &str) -> String {
    format!("{}/j~{room}", base.trim_end_matches('/'))
}

#[derive(Default)]
struct Room {
    host: Option<(PeerId, SignalingChannel)>,
    guests: HashMap<PeerId, SignalingChannel>,
}

/// The rooms of a [`Star`] server.
#[derive(Default, Clone)]
pub struct StarState {
    rooms: Arc<Mutex<HashMap<String, Room>>>,
}

impl SignalingState for StarState {}

/// One host per room; guests talk to the host only.
#[derive(Debug, Default)]
pub struct Star;

fn text(e: JsonPeerEvent) -> Message {
    Message::Text(e.to_string().into())
}

fn tell(to: &SignalingChannel, e: JsonPeerEvent) {
    let _ = to.send(Ok(text(e)));
}

#[async_trait]
impl SignalingTopology<NoCallbacks, StarState> for Star {
    async fn state_machine(upgrade: WsStateMeta<NoCallbacks, StarState>) {
        let WsStateMeta { room, peer_id, sender, mut receiver, state, .. } = upgrade;
        let (is_host, name) = match room.split_once('~') {
            Some(("h", r)) if !r.is_empty() => (true, r.to_string()),
            Some(("j", r)) if !r.is_empty() => (false, r.to_string()),
            _ => {
                let _ = sender.send(Ok(Message::Close(None)));
                return;
            }
        };
        {
            let mut rooms = state.rooms.lock().unwrap();
            let r = rooms.entry(name.clone()).or_default();
            if is_host {
                if r.host.is_some() {
                    // A room has one host.
                    let _ = sender.send(Ok(Message::Close(None)));
                    return;
                }
                r.host = Some((peer_id, sender.clone()));
                for g in r.guests.keys() {
                    tell(&sender, JsonPeerEvent::NewPeer(*g));
                }
            } else {
                r.guests.insert(peer_id, sender.clone());
                if let Some((_, h)) = &r.host {
                    tell(h, JsonPeerEvent::NewPeer(peer_id));
                }
            }
        }
        while let Some(request) = receiver.next().await {
            let Ok(request) = parse_request(request) else { break };
            let PeerRequest::Signal { receiver: to, data } = request else { continue };
            let rooms = state.rooms.lock().unwrap();
            let Some(r) = rooms.get(&name) else { break };
            let target = if is_host {
                r.guests.get(&to)
            } else {
                r.host.as_ref().filter(|(h, _)| *h == to).map(|(_, c)| c)
            };
            if let Some(t) = target {
                tell(t, JsonPeerEvent::Signal { sender: peer_id, data });
            }
        }
        let mut rooms = state.rooms.lock().unwrap();
        if let Some(r) = rooms.get_mut(&name) {
            if is_host {
                r.host = None;
                for g in r.guests.values() {
                    tell(g, JsonPeerEvent::PeerLeft(peer_id));
                }
            } else {
                r.guests.remove(&peer_id);
                if let Some((_, h)) = &r.host {
                    tell(h, JsonPeerEvent::PeerLeft(peer_id));
                }
            }
            if r.host.is_none() && r.guests.is_empty() {
                rooms.remove(&name);
            }
        }
    }
}
