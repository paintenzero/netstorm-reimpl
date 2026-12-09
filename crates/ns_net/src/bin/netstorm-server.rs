//! The Serenisphere's server on its own, without a game: the lobby and the
//! battles' signaling (see `ns_net::chal` and `ns_net::signal`). Battles
//! themselves go peer to peer; nothing of them passes through here.
//!
//! ```text
//! netstorm-server [--bind IP] [--port N] [--name NAME] [--no-lan]
//!                 [--stun URL]... [--turn URL]... [--turn-secret-file PATH]
//! netstorm-server --check URL
//! ```
//!
//! `--check` tries a running server: it logs in, shows the STUN and TURN
//! servers offered, and has two peers meet through its signaling.
//!
//! `--turn-secret-file` holds coturn's `static-auth-secret`: either the bare
//! secret or a `turnserver.conf` with a `static-auth-secret=` line. Each
//! player then gets TURN credentials good for a day.

use std::time::{Duration, Instant};

use ns_net::chal::{ChalClient, ChalServer, ServerOptions};
use ns_net::{signal, Client, ClientState, Host, Ice};

fn check(target: &str) -> Result<(), String> {
    let mut c = ChalClient::connect(target, "server check").map_err(|e| format!("login: {e}"))?;
    println!("logged in to {} as player {}", c.server, c.you);
    let end = Instant::now() + Duration::from_secs(3);
    while c.ice.is_none() && Instant::now() < end {
        c.poll();
        std::thread::sleep(Duration::from_millis(20));
    }
    match &c.ice {
        Some(i) => println!("offered STUN {:?}, TURN {:?}, user {:?}{}", i.stun, i.turn, i.username, if i.credential.is_some() { " with a password" } else { "" }),
        None => println!("no STUN or TURN offered"),
    }
    if let Some(Ice { turn, username: Some(user), credential: Some(pass), .. }) = &c.ice {
        if let Some(url) = turn.iter().find(|u| !u.contains("transport=tcp")) {
            match turn_allocate(url, user, pass) {
                Ok(relay) => println!("TURN accepted the credentials: relay address {relay}"),
                Err(e) => return Err(format!("TURN {url}: {e}")),
            }
        }
    }
    let ice = c.battle_ice(&Ice::default());
    let room = format!("check-{}", std::process::id());
    let base = c.signal_base();
    let mut host = Host::rtc(&signal::host_url(&base, &room), &ice);
    let mut guest = Client::rtc(&signal::guest_url(&base, &room), &ice, "check guest", &Default::default());
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        host.poll();
        guest.poll();
        if host.closed {
            return Err("the signaling server turned the host away".into());
        }
        if matches!(&guest.state, ClientState::Closed) {
            return Err("the guest's connection closed".into());
        }
        if host.lobby() == ["check guest"] && matches!(&guest.state, ClientState::Lobby(n) if !n.is_empty()) {
            println!("two peers met through the signaling in {:.1} s", start.elapsed().as_secs_f64());
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("the peers did not meet within 20 s".into())
}

/// Asks the TURN server at `url` (`turn:HOST:PORT...`) for a relay
/// address over UDP with these credentials, then releases it; returns the
/// relay address.
fn turn_allocate(url: &str, user: &str, pass: &str) -> Result<std::net::SocketAddr, String> {
    use hmac::{Hmac, Mac};
    use md5::{Digest, Md5};
    use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
    let host = url.trim_start_matches("turn:").split('?').next().unwrap_or_default();
    let server = host.to_socket_addrs().map_err(|e| e.to_string())?.find(|a| a.is_ipv4()).ok_or("no IPv4 address")?;
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_secs(3))).map_err(|e| e.to_string())?;
    let attr = |m: &mut Vec<u8>, t: u16, v: &[u8]| {
        m.extend_from_slice(&t.to_be_bytes());
        m.extend_from_slice(&(v.len() as u16).to_be_bytes());
        m.extend_from_slice(v);
        while m.len() % 4 != 0 {
            m.push(0);
        }
    };
    let id: [u8; 12] = std::array::from_fn(|i| (std::process::id() as u8).wrapping_add((i as u8).wrapping_mul(37)));
    // A STUN message: type, attributes, and MESSAGE-INTEGRITY when keyed.
    let message = |kind: u16, attrs: &[(u16, Vec<u8>)], key: Option<&[u8]>| {
        let mut m = Vec::new();
        m.extend_from_slice(&kind.to_be_bytes());
        m.extend_from_slice(&[0, 0, 0x21, 0x12, 0xA4, 0x42]);
        m.extend_from_slice(&id);
        for (t, v) in attrs {
            attr(&mut m, *t, v);
        }
        if let Some(key) = key {
            let len = (m.len() - 20 + 24) as u16;
            m[2..4].copy_from_slice(&len.to_be_bytes());
            let mut mac = Hmac::<sha1::Sha1>::new_from_slice(key).unwrap();
            mac.update(&m);
            attr(&mut m, 0x0008, &mac.finalize().into_bytes());
        }
        let len = (m.len() - 20) as u16;
        m[2..4].copy_from_slice(&len.to_be_bytes());
        m
    };
    let ask = |m: &[u8]| -> Result<(u16, Vec<(u16, Vec<u8>)>), String> {
        sock.send_to(m, server).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 1500];
        let (n, _) = sock.recv_from(&mut buf).map_err(|e| format!("no answer from {server}: {e}"))?;
        let kind = u16::from_be_bytes([buf[0], buf[1]]);
        let mut attrs = Vec::new();
        let mut at = 20;
        while at + 4 <= n {
            let t = u16::from_be_bytes([buf[at], buf[at + 1]]);
            let l = u16::from_be_bytes([buf[at + 2], buf[at + 3]]) as usize;
            attrs.push((t, buf[at + 4..(at + 4 + l).min(n)].to_vec()));
            at += 4 + l.div_ceil(4) * 4;
        }
        Ok((kind, attrs))
    };
    let udp = (0x0019u16, vec![17, 0, 0, 0]);
    let (kind, attrs) = ask(&message(0x0003, std::slice::from_ref(&udp), None))?;
    let get = |attrs: &[(u16, Vec<u8>)], t: u16| attrs.iter().find(|a| a.0 == t).map(|a| a.1.clone());
    let (Some(realm), Some(nonce)) = (get(&attrs, 0x0014), get(&attrs, 0x0015)) else {
        return Err(format!("unexpected first answer {kind:#06x}"));
    };
    let key = Md5::digest(format!("{user}:{}:{pass}", String::from_utf8_lossy(&realm)).as_bytes());
    let signed = [(0x0006u16, user.as_bytes().to_vec()), (0x0014, realm.clone()), (0x0015, nonce.clone()), udp];
    let (kind, attrs) = ask(&message(0x0003, &signed, Some(&key)))?;
    if kind != 0x0103 {
        let code = get(&attrs, 0x0009).map(|e| format!("{} {}", e[2] as u16 * 100 + e[3] as u16, String::from_utf8_lossy(&e[4..]))).unwrap_or_default();
        return Err(format!("allocation refused: {code}"));
    }
    let relay = get(&attrs, 0x0016).ok_or("no relayed address")?;
    let port = u16::from_be_bytes([relay[2], relay[3]]) ^ 0x2112;
    let ip = std::net::Ipv4Addr::new(relay[4] ^ 0x21, relay[5] ^ 0x12, relay[6] ^ 0xA4, relay[7] ^ 0x42);
    // Release it: a Refresh with lifetime 0.
    let release = [(0x000Du16, vec![0, 0, 0, 0]), (0x0006, user.as_bytes().to_vec()), (0x0014, realm), (0x0015, nonce)];
    let _ = ask(&message(0x0004, &release, Some(&key)));
    Ok(SocketAddr::from((ip, port)))
}

fn read_secret(path: &str) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    text.lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("static-auth-secret=").map(|s| s.trim().to_string()))
        .unwrap_or_else(|| text.trim().to_string())
}

fn main() {
    let mut o = ServerOptions::lan(ns_net::DEFAULT_PORT, "NetStorm Server");
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().unwrap_or_else(|| panic!("{a} needs a value"));
        match a.as_str() {
            "--bind" => o.bind = val().parse().expect("--bind IP"),
            "--port" => o.port = val().parse().expect("--port N"),
            "--name" => o.name = val(),
            "--no-lan" => o.lan = false,
            "--stun" => o.stun.push(val()),
            "--turn" => o.turn.push(val()),
            "--turn-secret-file" => o.turn_secret = Some(read_secret(&val())),
            "--check" => {
                let target = val();
                if let Err(e) = check(&target) {
                    eprintln!("check failed: {e}");
                    std::process::exit(1);
                }
                return;
            }
            "--help" | "-h" => {
                println!("{}", include_str!("netstorm-server.rs").lines().take(17).collect::<Vec<_>>().join("\n"));
                return;
            }
            other => panic!("unknown argument {other}"),
        }
    }
    if !o.turn.is_empty() && o.turn_secret.is_none() {
        eprintln!("warning: --turn without --turn-secret-file: players get no TURN credentials");
    }
    let server = ChalServer::start_with(o.clone()).unwrap_or_else(|e| panic!("cannot serve on {}:{}: {e}", o.bind, o.port));
    println!(
        "{} serving on {} (LAN search {}; STUN {:?}; TURN {:?}{})",
        o.name,
        server.addr,
        if o.lan { "on" } else { "off" },
        o.stun,
        o.turn,
        if o.turn_secret.is_some() { " with credentials" } else { "" }
    );
    loop {
        std::thread::park();
    }
}
