//! Who has the cursor, and where each key goes. No OS calls, so it runs under `cargo test`.
use std::{collections::HashMap, sync::mpsc::Sender, time::{Duration, Instant}};

pub type Pt = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub l: i32, pub t: i32, pub r: i32, pub b: i32 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side { Left, Right, Center }

/// Mouse buttons travel as keys too: their virtual-key codes are 1, 2, 4, 5 and 6.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key { pub vk: u16, pub scan: u16, pub ext: bool, pub down: bool }

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Ping,
    /// "You have the cursor now", entering through this side at this height (0..=65535).
    Enter(Side, u16),
    Leave,
    Move(i32, i32),
    Key(Key),
    Wheel { horizontal: bool, delta: i32 },
    /// Controlled -> controller: the cursor was pushed past this side of my screens.
    Exit(Side, u16),
    Clip(Vec<u8>),
    /// Someone is using the sender: do not let a screen saver start here.
    Awake,
}

impl Side {
    fn opposite(self) -> Side {
        match self { Side::Left => Side::Right, Side::Right => Side::Left, Side::Center => Side::Center }
    }
    fn from(b: u8) -> Option<Side> {
        [Side::Left, Side::Right, Side::Center].get(b as usize).copied()
    }
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::new();
        match self {
            Msg::Ping => o.push(0),
            Msg::Enter(s, y) => { o.extend([1, *s as u8]); o.extend(y.to_le_bytes()) }
            Msg::Leave => o.push(2),
            Msg::Move(x, y) => { o.push(3); o.extend(x.to_le_bytes()); o.extend(y.to_le_bytes()) }
            Msg::Key(k) => {
                o.push(4);
                o.extend(k.vk.to_le_bytes());
                o.extend(k.scan.to_le_bytes());
                o.extend([k.ext as u8, k.down as u8]);
            }
            Msg::Wheel { horizontal, delta } => { o.extend([5, *horizontal as u8]); o.extend(delta.to_le_bytes()) }
            Msg::Exit(s, y) => { o.extend([6, *s as u8]); o.extend(y.to_le_bytes()) }
            Msg::Clip(b) => { o.push(7); o.extend(b) }
            Msg::Awake => o.push(8),
        }
        o
    }

    pub fn decode(b: &[u8]) -> Option<Msg> {
        let (&tag, b) = b.split_first()?;
        let i = |at: usize| Some(i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
        let u = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?));
        Some(match tag {
            0 => Msg::Ping,
            1 => Msg::Enter(Side::from(*b.first()?)?, u(1)?),
            2 => Msg::Leave,
            3 => Msg::Move(i(0)?, i(4)?),
            4 => Msg::Key(Key { vk: u(0)?, scan: u(2)?, ext: *b.get(4)? != 0, down: *b.get(5)? != 0 }),
            5 => Msg::Wheel { horizontal: *b.first()? != 0, delta: i(1)? },
            6 => Msg::Exit(Side::from(*b.first()?)?, u(1)?),
            7 => Msg::Clip(b.to_vec()),
            8 => Msg::Awake,
            _ => return None,
        })
    }
}

/// What the OS layer must do after the lock is released.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// Control went to another PC: hide the local cursor.
    Park,
    /// Control came back: show the local cursor here.
    Cursor(Pt),
    MoveTo(Pt),
    Key(Key),
    Wheel { horizontal: bool, delta: i32 },
    /// Looks like a hand on the mouse to Windows, so that no screen saver starts.
    Poke,
}

pub const INPUT: usize = 0;
pub const BULK: usize = 1;

const NOWHERE: usize = usize::MAX; // a hotkey we consumed
const REPEAT_WINDOW: Duration = Duration::from_millis(1500);
/// How often a PC in use tells the others. Well under a minute, the shortest screen saver wait.
pub const BEAT: Duration = Duration::from_secs(20);
const VK_F1: u16 = 0x70;

pub struct Core {
    pub names: Vec<String>,
    pub me: usize,
    /// The PC that every other one connects to. Only its links exist.
    pub master: usize,
    pub edges: bool,
    /// While this PC is used, keep the screen saver from starting on the others.
    pub awake: bool,
    /// A hand touched this PC's mouse or keyboard since the last beat.
    active: bool,
    /// This PC got input, by hand or from the PC that drives it, since the last `Awake` it heard.
    busy: bool,
    pub screens: Vec<Rect>,
    links: [Vec<Option<(u64, Sender<Msg>)>>; 2],
    generation: u64,
    /// PC that receives my physical mouse and keyboard.
    cur: usize,
    /// Physical keys held here, and which PC got the key-down. The key-up must follow it.
    held: HashMap<u16, (usize, Instant)>,
    /// PC driving me, with the keys it holds down here.
    controller: Option<usize>,
    injected: HashMap<u16, Key>,
    pos: Pt,
    last_move: Option<Instant>,
}

fn has_button<'a>(mut vks: impl Iterator<Item = &'a u16>) -> bool {
    vks.any(|v| matches!(v, 1 | 2 | 4 | 5 | 6))
}

impl Core {
    pub fn new(names: Vec<String>, me: usize) -> Core {
        let none = || names.iter().map(|_| None).collect::<Vec<_>>();
        Core {
            links: [none(), none()],
            names, me, master: 0, edges: true, awake: false, active: false, busy: false, screens: vec![], generation: 0, cur: me,
            held: HashMap::new(), controller: None, injected: HashMap::new(), pos: (0, 0), last_move: None,
        }
    }

    // ---- links ----

    pub fn link_up(&mut self, kind: usize, peer: usize, tx: Sender<Msg>) -> (u64, Vec<Act>) {
        let acts = self.drop_link(kind, peer);
        self.generation += 1;
        self.links[kind][peer] = Some((self.generation, tx));
        (self.generation, acts)
    }

    /// A late "down" from a link that was already replaced is ignored.
    pub fn link_down(&mut self, kind: usize, peer: usize, generation: u64) -> Vec<Act> {
        match &self.links[kind][peer] {
            Some((g, _)) if *g == generation => self.drop_link(kind, peer),
            _ => vec![],
        }
    }

    fn drop_link(&mut self, kind: usize, peer: usize) -> Vec<Act> {
        self.links[kind][peer] = None;
        let mut acts = vec![];
        if kind == INPUT {
            if self.controller == Some(peer) { self.release(&mut acts) }
            if self.cur == peer {
                self.cur = self.me;
                acts.push(Act::Cursor(self.entry(Side::Center, u16::MAX / 2)));
            }
        }
        acts
    }

    fn linked(&self, i: usize) -> bool { i == self.me || self.links[INPUT].get(i).is_some_and(|l| l.is_some()) }

    fn send(&self, to: usize, m: Msg) {
        if let Some(Some((_, tx))) = self.links[INPUT].get(to) { let _ = tx.send(m); }
    }

    /// To every clipboard link but `from`: the master passes a client's copy on to the others.
    pub fn send_clip(&self, data: &[u8], from: Option<usize>) {
        for (i, l) in self.links[BULK].iter().enumerate() {
            if let (Some((_, tx)), false) = (l, from == Some(i)) { let _ = tx.send(Msg::Clip(data.to_vec())); }
        }
    }

    pub fn status(&self) -> (bool, String) {
        let peers = (0..self.names.len()).filter(|&i| i != self.me && (self.me == self.master || i == self.master));
        let s = peers.clone().map(|i| format!("{}: {}", self.names[i], if self.linked(i) { "conectado" } else { "sem conexão" }));
        (peers.clone().all(|i| self.linked(i)), s.collect::<Vec<_>>().join("\n"))
    }

    pub fn away(&self) -> bool { self.cur != self.me }

    /// Called every `BEAT`. If this PC was used since the last one, the others are told. While
    /// it drives another PC its own input is swallowed, so it also has to poke itself.
    pub fn beat(&mut self) -> Vec<Act> {
        if !std::mem::take(&mut self.active) || !self.awake { return vec![] }
        for to in 0..self.names.len() { self.send(to, Msg::Awake) }
        if self.cur != self.me { vec![Act::Poke] } else { vec![] }
    }

    // ---- physical input on this PC; `true` means "swallow it" ----

    pub fn mouse(&mut self, pt: Pt, cursor: Pt) -> (bool, Vec<Act>) {
        (self.active, self.busy) = (true, true);
        if self.cur != self.me {
            // The swallowed cursor never moves, so the distance to it is the movement.
            let d = (pt.0 - cursor.0, pt.1 - cursor.1);
            if d != (0, 0) { self.send(self.cur, Msg::Move(d.0, d.1)) }
            return (true, vec![]);
        }
        let b = self.bounds();
        let side = if pt.0 <= b.l { Side::Left } else if pt.0 >= b.r - 1 { Side::Right } else { return (false, vec![]) };
        if !self.edges || has_button(self.held.keys()) { return (false, vec![]) }
        match self.neighbor(self.me, side) {
            Some(to) => (true, self.go(to, side.opposite(), self.height(pt.1))),
            None => (false, vec![]),
        }
    }

    pub fn wheel(&mut self, horizontal: bool, delta: i32) -> bool {
        (self.active, self.busy) = (true, true);
        self.send(self.cur, Msg::Wheel { horizontal, delta });
        self.cur != self.me
    }

    pub fn key(&mut self, k: Key, now: Instant) -> (bool, Vec<Act>) {
        (self.active, self.busy) = (true, true);
        if !k.down {
            let to = self.held.remove(&k.vk).map_or(self.me, |h| h.0);
            self.send(to, Msg::Key(k));
            return (to != self.me, vec![]);
        }
        if let Some((to, seen)) = self.held.get_mut(&k.vk) {
            // Older entries are key-ups we never saw (lock screen, UAC): treat as a new press.
            if now - *seen < REPEAT_WINDOW {
                *seen = now;
                let to = *to;
                if to == self.cur { self.send(to, Msg::Key(k)) }
                return (to != self.me || to != self.cur, vec![]);
            }
        }
        let ctrl = self.held.contains_key(&0xA2) || self.held.contains_key(&0xA3);
        if ctrl && self.held.contains_key(&0xA4) && (VK_F1..VK_F1 + 12).contains(&k.vk) {
            let n = (k.vk - VK_F1) as usize;
            if n == 11 || n < self.names.len() {
                self.held.insert(k.vk, (NOWHERE, now));
                if n == 11 { self.edges = !self.edges; return (true, vec![]) }
                return (true, self.go(n, Side::Center, u16::MAX / 2));
            }
        }
        self.held.insert(k.vk, (self.cur, now));
        self.send(self.cur, Msg::Key(k));
        (self.cur != self.me, vec![])
    }

    // ---- from another PC ----

    /// `cursor` is the real cursor position, used when the local mouse may have moved it.
    pub fn recv(&mut self, from: usize, m: Msg, cursor: Pt, now: Instant) -> Vec<Act> {
        let mut acts = vec![];
        match m {
            Msg::Enter(side, y) => {
                self.release(&mut acts);
                if self.cur != self.me {
                    self.send(self.cur, Msg::Leave);
                    self.cur = self.me;
                }
                self.controller = Some(from);
                self.pos = self.entry(side, y);
                self.last_move = Some(now);
                acts.push(Act::Cursor(self.pos));
                return acts;
            }
            Msg::Awake => {
                // Clients only talk to the master, so it passes the news on to the others.
                if self.me == self.master {
                    for to in (0..self.names.len()).filter(|&to| to != from) { self.send(to, Msg::Awake) }
                }
                // Nothing to do if this PC got input since the last time it heard this. With the
                // option off here, it is neither announced nor kept awake.
                if !std::mem::take(&mut self.busy) && self.awake { acts.push(Act::Poke) }
                return acts;
            }
            Msg::Exit(side, y) if from == self.cur && self.edges && !has_button(self.held.keys()) => {
                if let Some(to) = self.neighbor(from, side) { return self.go(to, side.opposite(), y) }
            }
            _ => {}
        }
        if self.controller != Some(from) { return acts }
        // Input from the PC that drives this one is use too, for as long as it keeps coming.
        self.busy |= matches!(m, Msg::Move(..) | Msg::Key(_) | Msg::Wheel { .. });
        match m {
            Msg::Leave => self.release(&mut acts),
            Msg::Move(dx, dy) => {
                if self.last_move.is_none_or(|t| now - t > Duration::from_millis(100)) { self.pos = cursor }
                self.last_move = Some(now);
                let p = (self.pos.0.saturating_add(dx), self.pos.1.saturating_add(dy));
                let b = self.bounds();
                let side = if p.0 < b.l { Side::Left } else if p.0 >= b.r { Side::Right } else { Side::Center };
                if side != Side::Center && !has_button(self.injected.keys()) {
                    self.send(from, Msg::Exit(side, self.height(p.1)));
                }
                self.pos = self.clamp(p);
                acts.push(Act::MoveTo(self.pos));
            }
            Msg::Key(k) => {
                let known = if k.down { self.injected.insert(k.vk, k); true } else { self.injected.remove(&k.vk).is_some() };
                if known { acts.push(Act::Key(k)) }
            }
            Msg::Wheel { horizontal, delta } => acts.push(Act::Wheel { horizontal, delta }),
            _ => {}
        }
        acts
    }

    // ---- helpers ----

    fn go(&mut self, to: usize, side: Side, y: u16) -> Vec<Act> {
        if to == self.cur || !self.linked(to) { return vec![] }
        let from = std::mem::replace(&mut self.cur, to);
        if from != self.me { self.send(from, Msg::Leave) }
        if to == self.me { return vec![Act::Cursor(self.entry(side, y))] }
        self.send(to, Msg::Enter(side, y));
        if from == self.me { vec![Act::Park] } else { vec![] }
    }

    /// Never leaves a key stuck down on the controlled PC.
    fn release(&mut self, acts: &mut Vec<Act>) {
        self.controller = None;
        acts.extend(self.injected.drain().map(|(_, k)| Act::Key(Key { down: false, ..k })));
    }

    /// Next connected PC in that direction (an offline one in the middle is skipped).
    fn neighbor(&self, of: usize, side: Side) -> Option<usize> {
        match side {
            Side::Left => (0..of).rev().find(|&i| self.linked(i)),
            Side::Right => (of + 1..self.names.len()).find(|&i| self.linked(i)),
            Side::Center => None,
        }
    }

    pub fn bounds(&self) -> Rect {
        self.screens.iter().copied().reduce(|a, s| Rect { l: a.l.min(s.l), t: a.t.min(s.t), r: a.r.max(s.r), b: a.b.max(s.b) })
            .unwrap_or(Rect { l: 0, t: 0, r: 1920, b: 1080 })
    }

    fn height(&self, y: i32) -> u16 {
        let b = self.bounds();
        ((y - b.t) as i64 * 65535 / (b.b - b.t - 1).max(1) as i64).clamp(0, 65535) as u16
    }

    fn entry(&self, side: Side, y: u16) -> Pt {
        let b = self.bounds();
        // A few pixels inside, so that arriving does not count as touching the edge.
        let x = match side { Side::Left => b.l + 3, Side::Right => b.r - 4, Side::Center => (b.l + b.r) / 2 };
        self.clamp((x, b.t + ((y as i64 * (b.b - b.t - 1) as i64 + 32767) / 65535) as i32))
    }

    /// Nearest point that some monitor really shows (layouts have holes).
    fn clamp(&self, p: Pt) -> Pt {
        self.screens.iter().chain(self.screens.is_empty().then_some(&Rect { l: 0, t: 0, r: 1920, b: 1080 }))
            .map(|s| (p.0.clamp(s.l, s.r - 1), p.1.clamp(s.t, s.b - 1)))
            .min_by_key(|q| (q.0 as i64 - p.0 as i64).pow(2) + (q.1 as i64 - p.1 as i64).pow(2)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    /// Two or three PCs wired together, delivering messages until quiet.
    struct Net { pcs: Vec<Core>, rx: Vec<(usize, usize, Receiver<Msg>)>, acts: Vec<Vec<Act>>, now: Instant }
    impl Net {
        fn new(n: usize) -> Net {
            let names: Vec<_> = (0..n).map(|i| format!("pc{i}")).collect();
            let mut pcs: Vec<_> = (0..n).map(|i| Core::new(names.clone(), i)).collect();
            let mut rx = vec![];
            for a in 0..n { for b in 0..n { if a != b {
                let (t, r) = channel();
                pcs[a].link_up(INPUT, b, t);
                rx.push((a, b, r));
            } } }
            Net { pcs, rx, acts: vec![vec![]; n], now: Instant::now() }
        }
        fn pump(&mut self) {
            loop {
                let mut quiet = true;
                for (from, to, r) in &self.rx {
                    while let Ok(m) = r.try_recv() {
                        quiet = false;
                        assert_eq!(Msg::decode(&m.encode()), Some(m.clone()));
                        let pos = self.pcs[*to].pos;
                        let acts = self.pcs[*to].recv(*from, m, pos, self.now);
                        self.acts[*to].extend(acts);
                    }
                }
                if quiet { return }
            }
        }
        fn mouse(&mut self, pc: usize, pt: Pt, cursor: Pt) -> bool {
            let (s, a) = self.pcs[pc].mouse(pt, cursor);
            self.acts[pc].extend(a);
            self.pump();
            s
        }
        fn key(&mut self, pc: usize, vk: u16, down: bool) -> bool {
            let (s, a) = self.pcs[pc].key(Key { vk, scan: 1, ext: false, down }, self.now);
            self.acts[pc].extend(a);
            self.pump();
            s
        }
    }

    #[test]
    fn crosses_types_and_returns() {
        let mut n = Net::new(2);
        assert!(!n.mouse(0, (500, 500), (499, 500)));
        assert!(n.mouse(0, (1920, 540), (1918, 540)));
        assert_eq!(n.acts[0], [Act::Park]);
        assert_eq!(n.acts[1], [Act::Cursor((3, 540))]);
        assert!(n.key(0, 0x41, true) && n.key(0, 0x41, false));
        assert!(n.mouse(0, (970, 545), (960, 540)));
        assert_eq!(*n.acts[1].last().unwrap(), Act::MoveTo((13, 545)));
        n.mouse(0, (900, 540), (960, 540));
        assert_eq!(*n.acts[0].last().unwrap(), Act::Cursor((1916, 545)));
        assert!(!n.key(0, 0x41, true));
    }

    #[test]
    fn key_up_follows_key_down_and_nothing_sticks() {
        let mut n = Net::new(2);
        assert!(!n.key(0, 0xA0, true)); // shift held here...
        n.mouse(0, (1920, 5), (1918, 5));
        assert!(n.key(0, 0xA0, true)); // ...its repeat is not typed on the other PC...
        assert!(!n.key(0, 0xA0, false)); // ...and its release stays here.
        n.key(0, 0x41, true);
        n.mouse(0, (0, 540), (960, 540)); // back with A held
        assert!(n.acts[1].contains(&Act::Key(Key { vk: 0x41, scan: 1, ext: false, down: false })));
        assert!(n.key(0, 0x41, false)); // this PC never saw the press
    }

    #[test]
    fn dropped_link_gives_control_back_and_releases_keys() {
        let mut n = Net::new(2);
        n.mouse(0, (1920, 5), (1918, 5));
        n.key(0, 0x41, true);
        let g = n.pcs[0].links[INPUT][1].as_ref().unwrap().0;
        assert_eq!(n.pcs[0].link_down(INPUT, 1, g + 7), []);
        assert_eq!(n.pcs[0].link_down(INPUT, 1, g), [Act::Cursor((960, 539))]);
        let g = n.pcs[1].links[INPUT][0].as_ref().unwrap().0;
        assert_eq!(n.pcs[1].link_down(INPUT, 0, g), [Act::Key(Key { vk: 0x41, scan: 1, ext: false, down: false })]);
        assert!(!n.mouse(0, (1919, 5), (1918, 5))); // offline neighbor: plain edge
    }

    #[test]
    fn drag_does_not_cross_hotkey_does_and_lost_key_up_heals() {
        let mut n = Net::new(3);
        n.key(0, 1, true);
        assert!(!n.mouse(0, (1920, 5), (1918, 5)));
        n.key(0, 1, false);
        n.key(0, 0xA2, true);
        n.key(0, 0xA4, true);
        assert!(n.key(0, VK_F1 + 2, true) && n.key(0, VK_F1 + 2, false));
        assert_eq!(n.pcs[0].cur, 2);
        n.mouse(0, (-960, 540), (960, 540)); // pc2 left edge -> pc1
        assert_eq!(n.pcs[0].cur, 1);
        assert_eq!(n.pcs[2].controller, None);
        n.now += Duration::from_secs(5);
        assert!(n.key(0, 0xA2, true));
        assert!(n.pcs[1].injected.contains_key(&0xA2));
    }

    #[test]
    fn controlled_pc_can_take_over() {
        let mut n = Net::new(2);
        n.mouse(0, (1920, 5), (1918, 5));
        n.mouse(1, (0, 5), (2, 5));
        assert_eq!((n.pcs[0].cur, n.pcs[0].controller, n.pcs[1].cur, n.pcs[1].controller), (0, Some(1), 0, None));
    }

    #[test]
    fn use_on_one_pc_keeps_the_others_awake() {
        // The real shape: pc0 is the master, and pc1 and pc2 are only linked to it.
        let names: Vec<_> = (0..3).map(|i| format!("pc{i}")).collect();
        let mut n = Net { pcs: (0..3).map(|i| Core::new(names.clone(), i)).collect(), rx: vec![], acts: vec![vec![]; 3], now: Instant::now() };
        for (a, b) in [(0, 1), (1, 0), (0, 2), (2, 0)] {
            let (t, r) = channel();
            n.pcs[a].link_up(INPUT, b, t);
            n.rx.push((a, b, r));
        }
        for p in &mut n.pcs { p.awake = true }
        let pokes = |n: &Net| n.acts.iter().map(|a| a.iter().filter(|a| **a == Act::Poke).count()).collect::<Vec<_>>();
        let beat = |n: &mut Net, pc: usize| { let a = n.pcs[pc].beat(); n.acts[pc].extend(a); n.pump(); };
        let tap = |n: &mut Net, pc: usize| { n.key(pc, 0x41, true); n.key(pc, 0x41, false); };

        // Nobody touched anything: nothing is sent.
        beat(&mut n, 0);
        assert_eq!(pokes(&n), [0, 0, 0]);
        // Typing on a client: the master is poked and passes it on to the other client, once.
        tap(&mut n, 1);
        beat(&mut n, 1);
        assert_eq!(pokes(&n), [1, 0, 1]);
        // One beat per use: without new input, the next beat is silent.
        beat(&mut n, 1);
        assert_eq!(pokes(&n), [1, 0, 1]);
        // A PC used by hand since it last heard the news is not poked; an idle one is.
        tap(&mut n, 1);
        tap(&mut n, 2);
        beat(&mut n, 1);
        assert_eq!(pokes(&n), [2, 0, 1]);
        // Switched off on pc1: its use is not announced, and it is not poked by the others.
        n.pcs[1].awake = false;
        tap(&mut n, 1);
        beat(&mut n, 1);
        tap(&mut n, 0);
        beat(&mut n, 0);
        assert_eq!(pokes(&n), [2, 0, 2]);
        n.pcs[1].awake = true;

        // The master drives pc1: its own input is swallowed, so it pokes itself. pc1 is getting
        // that input and is left alone; pc2 is poked.
        assert!(n.mouse(0, (1920, 540), (1918, 540)));
        assert!(n.mouse(0, (970, 545), (960, 540)));
        assert_eq!(n.pcs[1].controller, Some(0));
        beat(&mut n, 0);
        assert_eq!(pokes(&n), [3, 0, 3]);
        // The cursor is left on pc1 and the owner works by hand on pc2: pc1 gets no more input
        // from the master, so it is poked like any idle PC. The master's mouse was used a moment
        // ago, so it is only poked from the second beat on.
        tap(&mut n, 2);
        beat(&mut n, 2);
        assert_eq!(n.pcs[1].controller, Some(0));
        assert_eq!(pokes(&n), [3, 1, 3]);
        tap(&mut n, 2);
        beat(&mut n, 2);
        assert_eq!(pokes(&n), [4, 2, 3]);
        // Everybody stops: no more pokes, so the screen savers start as usual.
        beat(&mut n, 0);
        beat(&mut n, 1);
        beat(&mut n, 2);
        assert_eq!(pokes(&n), [4, 2, 3]);
    }

    #[test]
    fn monitors_with_holes() {
        let mut c = Core::new(vec!["a".into(), "b".into()], 0);
        c.screens = vec![Rect { l: 0, t: 0, r: 2560, b: 1440 }, Rect { l: -1920, t: 300, r: 0, b: 1380 }];
        assert_eq!(c.bounds(), Rect { l: -1920, t: 0, r: 2560, b: 1440 });
        assert_eq!(c.entry(Side::Left, 0), (-1917, 300));
        assert_eq!(c.clamp((-5, 100)), (0, 100));
    }
}
