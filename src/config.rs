//! zero-board.conf: the same file on every PC. PCs are IPv4 addresses, left to right.
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};

/// Same as PowerToys Mouse Without Borders, whose firewall rule may already allow it.
pub const PORT: u16 = 15100;

#[derive(Debug, PartialEq)]
pub struct Config { pub key: [u8; 32], pub names: Vec<String>, pub addrs: Vec<String>, pub me: usize, pub master: usize, pub awake: bool }

/// "192.168.0.10" or "192.168.0.10:15100".
pub fn addr(s: &str) -> Option<SocketAddr> {
    s.parse::<SocketAddrV4>().ok().or_else(|| Some(SocketAddrV4::new(s.parse::<Ipv4Addr>().ok()?, PORT))).map(Into::into)
}

/// The IP this PC would send from to reach `to`. A UDP "connect" only asks the routing table.
pub fn route(to: &SocketAddr) -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect(to).ok()?;
    Some(s.local_addr().ok()?.ip())
}

pub fn new_key() -> String {
    let mut key = [0; 32];
    getrandom::fill(&mut key).expect("o sistema não gerou números aleatórios");
    key.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn text(key: &str, ips: &[String], master: &str, awake: bool) -> String {
    format!("# Use este mesmo arquivo em todos os PCs. A chave é uma senha: não compartilhe.\n\
        key = {key}\n\n# IP de cada PC, da esquerda para a direita. Reserve esses IPs no roteador.\n\
        layout = {}\n\n# O PC principal, com o mouse e o teclado. Os outros se conectam nele.\nmaster = {master}\n{}", ips.join(" "),
        // Only written when on, so that a file with it off still loads in older versions.
        if awake { "\n# Enquanto um PC é usado, o protetor de tela não começa nos outros.\nawake = on\n" } else { "" })
}

pub fn template(ips: &[String]) -> Result<String, String> {
    if let Some(bad) = ips.iter().find(|i| addr(i).is_none()) { return Err(format!("'{bad}' não é um IP (ex.: 192.168.0.10)")) }
    Ok(text(&new_key(), ips, &ips[0], false))
}

/// `key`, `layout`, `master` and `awake` as written, for the settings window to show even a broken file.
pub fn fields(text: &str) -> [Option<String>; 4] {
    ["key", "layout", "master", "awake"].map(|k| text.lines().filter_map(|l| l.split_once('='))
        .find(|(a, _)| a.trim().eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string()))
}

/// The IP this PC uses on the local network (nothing is sent).
pub fn my_ip() -> Option<String> {
    route(&"192.0.2.1:9".parse().unwrap()).filter(|ip| !ip.is_unspecified()).map(|ip| ip.to_string())
}

/// `me` forces which entry is this PC; otherwise it is the entry whose IP this PC uses to reach
/// the others.
pub fn parse(text: &str, me: Option<&str>, route: impl Fn(&SocketAddr) -> Option<IpAddr>) -> Result<Config, String> {
    let pairs: Vec<(&str, &str)> = text.trim_start_matches('\u{feff}').lines().map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split_once('=').map(|(k, v)| (k.trim(), v.trim())).ok_or(format!("linha sem '=': {l}")))
        .collect::<Result<_, _>>()?;
    if let Some((k, _)) = pairs.iter().find(|p| !["key", "layout", "master", "awake"].contains(&p.0.to_lowercase().as_str())) {
        return Err(format!("linha desconhecida: '{k}'"));
    }
    let get = |k: &str| pairs.iter().find(|p| p.0.eq_ignore_ascii_case(k)).map(|p| p.1);
    let hex = get("key").ok_or("falta a linha 'key'")?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("'key' precisa ter 64 dígitos hexadecimais".into()) }
    let mut key = [0; 32];
    for (i, b) in key.iter_mut().enumerate() { *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap() }
    let names: Vec<String> = get("layout").ok_or("falta a linha 'layout'")?.split_whitespace().map(String::from).collect();
    if names.len() < 2 { return Err("'layout' precisa de pelo menos dois IPs".into()) }
    let addrs: Vec<SocketAddr> = names.iter().map(|n| addr(n).ok_or(format!("'{n}' não é um IP"))).collect::<Result<_, _>>()?;
    let master = get("master").ok_or("falta a linha 'master'")?;
    let master = names.iter().position(|n| n == master).ok_or(format!("'master = {master}' não está no 'layout'"))?;
    let mine: Vec<usize> = match me {
        Some(m) => names.iter().position(|n| n == m).into_iter().collect(),
        None => {
            let mut from: Vec<IpAddr> = addrs.iter().filter_map(&route).collect();
            from.dedup();
            (0..addrs.len()).filter(|&i| from.contains(&addrs[i].ip())).collect()
        }
    };
    // A file from before this line existed has no 'awake': the screen saver is left alone.
    let awake = match get("awake").map(str::to_lowercase).as_deref() {
        None | Some("off") => false,
        Some("on") => true,
        Some(v) => return Err(format!("'awake = {v}' precisa ser 'on' ou 'off'")),
    };
    let me = match mine[..] {
        [i] => i,
        [] => return Err("nenhum IP do 'layout' é deste PC (veja o seu com: ipconfig)".into()),
        _ => return Err("mais de um IP do 'layout' é deste PC".into()),
    };
    Ok(Config { key, names, addrs: addrs.iter().map(ToString::to_string).collect(), me, master, awake })
}

#[test]
fn config() {
    let ips = ["192.168.0.10".to_string(), "192.168.0.11:2000".into()];
    let t = template(&ips).unwrap();
    let ip = |s: &str| s.parse::<IpAddr>().ok();
    let c = parse(&t, None, |to| if to.port() == 15100 { ip("192.168.0.11") } else { None }).unwrap();
    assert_eq!(c.master, 0);
    assert_eq!(fields(&t)[1..], [Some("192.168.0.10 192.168.0.11:2000".into()), Some("192.168.0.10".into()), None]);
    // Off is the file as it was before 'awake' existed; on adds the line; a wrong value is refused.
    assert!(!c.awake && !t.contains("awake"));
    let on = text(&new_key(), &ips, &ips[0], true);
    assert!(parse(&on, Some("192.168.0.10"), |_| None).unwrap().awake && fields(&on)[3].as_deref() == Some("on"));
    assert!(!parse(&on.replace("awake = on", "awake = off"), Some("192.168.0.10"), |_| None).unwrap().awake);
    assert!(parse(&on.replace("awake = on", "awake = maybe"), Some("192.168.0.10"), |_| None).is_err());
    assert_eq!(parse(&text(&new_key(), &ips, &ips[1], false), None, |_| None).unwrap_err(), "nenhum IP do 'layout' é deste PC (veja o seu com: ipconfig)");
    assert!(parse(&t.replace("master = 192.168.0.10", "master = 1.2.3.4"), None, |_| None).is_err());
    assert_eq!((c.me, c.addrs), (1, vec!["192.168.0.10:15100".to_string(), "192.168.0.11:2000".into()]));
    assert_eq!(parse(&t, Some("192.168.0.10"), |_| None).unwrap().me, 0);
    assert!(parse(&t, None, |_| ip("192.168.0.99")).is_err());
    assert!(template(&["pc-a".into()]).is_err() && parse(&(t + "x = 1"), None, |_| None).is_err());
    assert_eq!(route(&addr("127.0.0.1").unwrap()), ip("127.0.0.1"));
}
