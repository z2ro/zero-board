//! Encrypted links. The master listens and every other PC dials it, with two TCP connections
//! (input, clipboard) so that a big clipboard never delays the mouse. Clients never talk to each
//! other: the master routes the cursor between them and passes the clipboard on.
use crate::core::{Act, BEAT, BULK, Core, INPUT, Msg, Pt};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, MutexGuard, atomic::{AtomicUsize, Ordering}, mpsc::{Receiver, RecvTimeoutError, channel}},
    thread,
    time::{Duration, Instant},
};

const PING_EVERY: Duration = Duration::from_secs(1);
const DEAD_AFTER: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_millis(500);
pub const MAX_CLIP: usize = 100 << 20;
const CHUNK: usize = 60_000;
const NOISE: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";

pub struct Node {
    pub core: Mutex<Core>,
    pub key: [u8; 32],
    pub addrs: Vec<String>,
    pub cursor: Box<dyn Fn() -> Pt + Send + Sync>,
    pub apply: Box<dyn Fn(Vec<Act>) + Send + Sync>,
    pub clip: Box<dyn Fn(Vec<u8>) + Send + Sync>,
    pub log: Box<dyn Fn(&str) + Send + Sync>,
}

impl Node {
    pub fn core(&self) -> MutexGuard<'_, Core> { self.core.lock().unwrap_or_else(|e| e.into_inner()) }
}

fn bad(m: impl ToString) -> io::Error { io::Error::other(m.to_string()) }

pub fn start(node: Arc<Node>) {
    let (me, master) = { let c = node.core(); (c.me, c.master) };
    {
        let node = node.clone();
        thread::spawn(move || loop {
            thread::sleep(BEAT);
            let acts = node.core().beat();
            (node.apply)(acts);
        });
    }
    if me == master {
        thread::spawn(move || listen(node));
        return;
    }
    for kind in [INPUT, BULK] {
        let node = node.clone();
        thread::spawn(move || dial(node, master, kind));
    }
}

fn dial(node: Arc<Node>, peer: usize, kind: usize) {
    let name = node.core().names[peer].clone();
    let mut last_error = String::new();
    loop {
        let r = connect(&node.addrs[peer])
            .and_then(|s| handshake(&node, s, Some((peer, kind))))
            .and_then(|l| { last_error.clear(); run(&node, l) });
        if let Err(e) = r {
            let e = e.to_string();
            if e != last_error {
                (node.log)(&format!("{name}: {e}; tentando de novo a cada {} ms", RETRY.as_millis()));
                last_error = e;
            }
        }
        thread::sleep(RETRY);
    }
}

fn connect(addr: &str) -> io::Result<TcpStream> {
    let a: SocketAddr = addr.parse().map_err(bad)?;
    TcpStream::connect_timeout(&a, Duration::from_secs(2))
}

fn listen(node: Arc<Node>) {
    let me = node.core().me;
    // Only on this PC's layout IP, not on every network card.
    let at: SocketAddr = node.addrs[me].parse().unwrap();
    static PENDING: AtomicUsize = AtomicUsize::new(0);
    let mut warned = false;
    loop {
        match TcpListener::bind(at) {
            Ok(l) => {
                (node.log)(&format!("escutando em {at}"));
                warned = false;
                for s in l.incoming() {
                    let Ok(s) = s else { break };
                    if PENDING.load(Ordering::Relaxed) >= 32 { continue }
                    PENDING.fetch_add(1, Ordering::Relaxed);
                    let node = node.clone();
                    thread::spawn(move || {
                        let from = s.peer_addr();
                        let h = handshake(&node, s, None);
                        PENDING.fetch_sub(1, Ordering::Relaxed);
                        if let Err(e) = h.and_then(|l| run(&node, l)) { (node.log)(&format!("{from:?}: {e}")) }
                    });
                }
            }
            Err(e) if !warned => { warned = true; (node.log)(&format!("{at}: {e} (o IP deste PC mudou?)")) }
            Err(_) => {}
        }
        thread::sleep(RETRY);
    }
}

struct Link { s: TcpStream, cipher: Arc<snow::StatelessTransportState>, peer: usize, kind: usize, read: u64 }

fn write_frame(s: &mut TcpStream, b: &[u8]) -> io::Result<()> {
    s.write_all(&[&(b.len() as u16).to_le_bytes()[..], b].concat())
}

fn read_frame(s: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut n = [0; 2];
    s.read_exact(&mut n)?;
    let mut b = vec![0; u16::from_le_bytes(n) as usize];
    s.read_exact(&mut b)?;
    Ok(b)
}

/// Mutual proof of the shared key, plus fresh session keys. `dial` is set on the calling side.
fn handshake(node: &Node, mut s: TcpStream, dial: Option<(usize, usize)>) -> io::Result<Link> {
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(DEAD_AFTER))?;
    s.set_write_timeout(Some(DEAD_AFTER))?;
    let (me, names) = { let c = node.core(); (c.me, c.names.clone()) };
    let b = snow::Builder::new(NOISE.parse().unwrap()).prologue(b"zero-board/1").map_err(bad)?.psk(0, &node.key).map_err(bad)?;
    let mut buf = vec![0; 65535];
    let hello = |kind: usize| [&[kind as u8], names[me].as_bytes()].concat();
    let parse = |b: &[u8]| -> Option<(usize, usize)> {
        let (&kind, name) = b.split_first()?;
        Some((names.iter().position(|n| n.as_bytes() == name)?, kind as usize)).filter(|p| p.1 <= BULK)
    };
    let wrong_key = |_| bad("chave diferente: o zero-board.conf precisa ser o mesmo nos dois PCs");
    let unknown = || bad("o outro PC não está no mesmo lugar do layout: use o mesmo zero-board.conf");
    if let Some((peer, kind)) = dial {
        let mut h = b.build_initiator().map_err(bad)?;
        let n = h.write_message(&hello(kind), &mut buf).map_err(bad)?;
        write_frame(&mut s, &buf[..n])?;
        let f = read_frame(&mut s).map_err(|e| bad(format!("o outro PC recusou (zero-board.conf diferente?): {e}")))?;
        let n = h.read_message(&f, &mut buf).map_err(wrong_key)?;
        if parse(&buf[..n]) != Some((peer, kind)) { return Err(unknown()) }
        Ok(Link { s, cipher: Arc::new(h.into_stateless_transport_mode().map_err(bad)?), peer, kind, read: 0 })
    } else {
        let mut h = b.build_responder().map_err(bad)?;
        let f = read_frame(&mut s)?;
        let n = h.read_message(&f, &mut buf).map_err(wrong_key)?;
        let (peer, kind) = parse(&buf[..n]).filter(|p| p.0 != me).ok_or_else(unknown)?;
        let n = h.write_message(&hello(kind), &mut buf).map_err(bad)?;
        write_frame(&mut s, &buf[..n])?;
        let mut l = Link { s, cipher: Arc::new(h.into_stateless_transport_mode().map_err(bad)?), peer, kind, read: 0 };
        // A replayed first message gets this far; only the real peer can send the next one.
        l.recv()?;
        Ok(l)
    }
}

impl Link {
    fn recv(&mut self) -> io::Result<Msg> {
        let (mut msg, mut plain) = (Vec::new(), vec![0; 65535]);
        loop {
            let f = read_frame(&mut self.s)?;
            let n = self.cipher.read_message(self.read, &f, &mut plain).map_err(bad)?;
            self.read += 1;
            let (more, data) = plain[..n].split_first().ok_or_else(|| bad("quadro vazio"))?;
            msg.extend_from_slice(data);
            if msg.len() > if self.kind == BULK { MAX_CLIP + (1 << 20) } else { 64 } { return Err(bad("mensagem grande demais")) }
            if *more == 0 { return Msg::decode(&msg).ok_or_else(|| bad("mensagem inválida: versões diferentes do zero-board?")) }
        }
    }
}

fn run(node: &Node, mut l: Link) -> io::Result<()> {
    let (tx, rx) = channel();
    let _ = tx.send(Msg::Ping);
    let (w, cipher) = (l.s.try_clone()?, l.cipher.clone());
    let ((generation, acts), name) = {
        let mut c = node.core();
        (c.link_up(l.kind, l.peer, tx), c.names[l.peer].clone())
    };
    (node.apply)(acts);
    if l.kind == INPUT { (node.log)(&format!("{name}: conectado")) }
    thread::spawn(move || {
        let _ = writer(rx, &w, &cipher);
        let _ = w.shutdown(Shutdown::Both);
    });
    let err = loop {
        match l.recv() {
            Ok(Msg::Clip(b)) if l.kind == BULK => {
                node.core().send_clip(&b, Some(l.peer));
                (node.clip)(b);
            }
            Ok(m) if l.kind == INPUT && m != Msg::Ping => {
                let at = (node.cursor)();
                let acts = node.core().recv(l.peer, m, at, Instant::now());
                (node.apply)(acts);
            }
            Ok(_) => {}
            Err(e) => break e,
        }
    };
    // Dropping the sender ends the writer thread.
    let acts = node.core().link_down(l.kind, l.peer, generation);
    (node.apply)(acts);
    let _ = l.s.shutdown(Shutdown::Both);
    Err(bad(format!("conexão caiu: {err}")))
}

fn writer(rx: Receiver<Msg>, mut s: &TcpStream, cipher: &snow::StatelessTransportState) -> io::Result<()> {
    let (mut nonce, mut sealed) = (0, vec![0; 65535]);
    loop {
        let first = match rx.recv_timeout(PING_EVERY) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => Msg::Ping,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        let mut out = Vec::new();
        for m in squash(first, &rx) {
            let b = m.encode();
            let mut chunks = b.chunks(CHUNK).peekable();
            while let Some(c) = chunks.next() {
                let n = cipher.write_message(nonce, &[&[chunks.peek().is_some() as u8], c].concat(), &mut sealed).map_err(bad)?;
                nonce += 1;
                out.extend((n as u16).to_le_bytes());
                out.extend(&sealed[..n]);
                if out.len() > CHUNK { s.write_all(&out)?; out.clear() }
            }
        }
        s.write_all(&out)?;
    }
}

/// After a network hiccup, sends one big move instead of replaying hundreds of small ones,
/// and only the newest clipboard.
fn squash(first: Msg, rx: &Receiver<Msg>) -> Vec<Msg> {
    let mut v = vec![first];
    for m in rx.try_iter() {
        match (v.last_mut().unwrap(), m) {
            (Msg::Move(x, y), Msg::Move(a, b)) => (*x, *y) = (x.saturating_add(a), y.saturating_add(b)),
            (Msg::Clip(old), Msg::Clip(new)) => *old = new,
            (_, m) => v.push(m),
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Key, Side};
    use std::sync::mpsc::Sender;

    type Seen<T> = Receiver<T>;

    fn node(me: usize, key: u8, dial_port: u16, listen_port: u16) -> (Arc<Node>, Seen<Act>, Seen<Vec<u8>>, Seen<String>) {
        let ((a, ra), (c, rc), (l, rl)) = (channel(), channel(), channel());
        let port = if me == 0 { dial_port } else { listen_port };
        let (a, c, l): (Mutex<Sender<_>>, Mutex<Sender<_>>, Mutex<Sender<_>>) = (a.into(), c.into(), l.into());
        let n = Arc::new(Node {
            core: Mutex::new({ let mut c = Core::new(vec!["a".into(), "b".into()], me); c.master = 1; c }),
            key: [key; 32],
            addrs: vec!["127.0.0.1:1".into(), format!("127.0.0.1:{port}")],
            cursor: Box::new(|| (0, 0)),
            apply: Box::new(move |v| v.into_iter().for_each(|x| { let _ = a.lock().unwrap().send(x); })),
            clip: Box::new(move |b| { let _ = c.lock().unwrap().send(b); }),
            log: Box::new(move |m| { let _ = l.lock().unwrap().send(m.into()); }),
        });
        start(n.clone());
        (n, ra, rc, rl)
    }

    fn wait(what: &str, limit: Duration, mut f: impl FnMut() -> bool) -> Duration {
        let t = Instant::now();
        while !f() { assert!(t.elapsed() < limit, "timeout: {what}"); thread::sleep(Duration::from_millis(5)) }
        t.elapsed()
    }

    fn free_port() -> u16 { TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() }

    /// A cable we can cut (close) or freeze (stay open, deliver nothing: Wi-Fi gone, PC asleep).
    struct Cable { frozen: Arc<Mutex<bool>>, socks: Arc<Mutex<Vec<TcpStream>>> }
    fn cable(from: u16, to: u16) -> Cable {
        let c = Cable { frozen: Default::default(), socks: Default::default() };
        let (frozen, socks) = (c.frozen.clone(), c.socks.clone());
        let l = TcpListener::bind(("127.0.0.1", from)).unwrap();
        thread::spawn(move || for a in l.incoming().flatten() {
            let Ok(b) = TcpStream::connect(("127.0.0.1", to)) else { continue };
            socks.lock().unwrap().extend([a.try_clone().unwrap(), b.try_clone().unwrap()]);
            for (mut r, mut w) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
                let frozen = frozen.clone();
                thread::spawn(move || {
                    let mut buf = [0; 65536];
                    while let Ok(n) = r.read(&mut buf) {
                        while *frozen.lock().unwrap() { thread::sleep(Duration::from_millis(5)) }
                        if n == 0 || w.write_all(&buf[..n]).is_err() { break }
                    }
                    let _ = (r.shutdown(Shutdown::Both), w.shutdown(Shutdown::Both));
                });
            }
        });
        c
    }

    #[test]
    fn survives_cuts_and_freezes() {
        let (near, far) = (free_port(), free_port());
        let cable = cable(near, far);
        let (b, b_acts, b_clip, _) = node(1, 7, near, far);
        let (a, a_acts, _, _) = node(0, 7, near, far);
        let up = || a.core().status().0 && b.core().status().0;
        let s5 = Duration::from_secs(5);
        wait("first connection", s5, up);

        let cross = || {
            let (_, v) = a.core().mouse((1920, 5), (1918, 5));
            assert_eq!(v, [Act::Park]);
            let k = Key { vk: 0x41, scan: 30, ext: false, down: true };
            a.core().key(k, Instant::now());
            assert!(matches!(b_acts.recv_timeout(s5).unwrap(), Act::Cursor(_)));
            assert_eq!(b_acts.recv_timeout(s5).unwrap(), Act::Key(k));
        };
        for round in 0..20 {
            cross();
            for s in cable.socks.lock().unwrap().drain(..) { let _ = s.shutdown(Shutdown::Both); }
            assert!(matches!(a_acts.recv_timeout(s5).unwrap(), Act::Cursor(_)), "control comes back");
            assert!(matches!(b_acts.recv_timeout(s5).unwrap(), Act::Key(Key { down: false, .. })), "key released");
            let t = wait("reconnect after cut", s5, up);
            if round == 0 { println!("reconnected after a cut in {t:?}") }
            a.core().key(Key { vk: 0x41, scan: 30, ext: false, down: false }, Instant::now());
        }

        cross();
        *cable.frozen.lock().unwrap() = true;
        let t = Instant::now();
        assert!(matches!(a_acts.recv_timeout(Duration::from_secs(6)).unwrap(), Act::Cursor(_)));
        println!("frozen network: control back after {:?}", t.elapsed());
        assert!(matches!(b_acts.recv_timeout(s5).unwrap(), Act::Key(Key { down: false, .. })));
        *cable.frozen.lock().unwrap() = false;
        wait("reconnect after freeze", Duration::from_secs(10), up);

        // A large clipboard arrives intact while input keeps flowing on its own connection.
        wait("clipboard link", s5, || { a.core().send_clip(b"x", None); b_clip.try_recv().is_ok() });
        let big: Vec<u8> = (0..30_000_000u32).map(|i| (i % 251) as u8).collect();
        a.core().send_clip(&big, None);
        wait("big clipboard", Duration::from_secs(60), || b_clip.try_recv().is_ok_and(|c| c == big));
    }

    #[test]
    fn rejects_wrong_key_and_garbage() {
        let port = free_port();
        let (b, _, _, _) = node(1, 1, port, port);
        let (a, _, _, log) = node(0, 2, port, port);
        // The first attempt may come before the listener is up ("connection refused").
        wait("wrong key reported", Duration::from_secs(8), || log.try_iter().any(|m| m.contains("recusou")));
        for junk in [&[0u8; 2][..], &[255; 4000], b"\x05\x00hello"] {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let _ = s.write_all(junk);
        }
        thread::sleep(Duration::from_millis(500));
        assert!(!a.core().status().0 && !b.core().status().0);
    }

    #[test]
    fn master_passes_clipboard_between_clients() {
        let port = free_port();
        let names: Vec<String> = ["x", "m", "y"].map(String::from).into();
        let pcs: Vec<_> = (0..3).map(|me| {
            let (c, rc) = channel();
            let c = Mutex::new(c);
            let n = Arc::new(Node {
                core: Mutex::new({ let mut c = Core::new(names.clone(), me); c.master = 1; c }),
                key: [9; 32],
                addrs: vec!["127.0.0.1:1".into(), format!("127.0.0.1:{port}"), "127.0.0.1:1".into()],
                cursor: Box::new(|| (0, 0)), apply: Box::new(|_| {}), log: Box::new(|_| {}),
                clip: Box::new(move |b| { let _ = c.lock().unwrap().send(b); }),
            });
            start(n.clone());
            (n, rc)
        }).collect();
        wait("all linked", Duration::from_secs(5), || pcs.iter().all(|p| p.0.core().status().0));
        assert_eq!(pcs[0].0.core().status().1, "m: conectado");
        // The clipboard links may come up a moment after the input links: send until it lands.
        wait("relayed clipboard", Duration::from_secs(5), || {
            pcs[0].0.core().send_clip(b"hi", None);
            thread::sleep(Duration::from_millis(50));
            [1, 2].iter().all(|&i| pcs[i].1.try_iter().count() > 0)
        });
        assert!(pcs[0].1.try_recv().is_err());
    }

    #[test]
    fn squashes_moves_but_keeps_order() {
        let (t, r) = channel();
        for m in [Msg::Move(2, 2), Msg::Leave, Msg::Move(1, 0), Msg::Enter(Side::Left, 3)] { t.send(m).unwrap() }
        assert_eq!(squash(Msg::Move(1, 1), &r), [Msg::Move(3, 3), Msg::Leave, Msg::Move(1, 0), Msg::Enter(Side::Left, 3)]);
    }
}
