//! The phone page behind the QR code of "Add a source": a tiny HTTP
//! server that lives only while that panel is open. The phone opens the page,
//! pastes an address, and the TV asks for confirmation before adding it.
//!
//! Adapted from `src/companion.rs` in Luma (MIT, <https://github.com/ecklf/lg-luma>), cut down
//! to one form with no JavaScript. A TV has no firewall and may well have a
//! public IPv6 address, so:
//! - it binds the private IPv4 of the LAN only, never `0.0.0.0` or IPv6;
//! - every path carries a random token, and anything else gets a 404;
//! - it takes at most `MAX_REQUESTS` requests and stops after `LIFETIME`;
//! - a POST must come from the page itself (Host and Origin checked). The
//!   referrer policy is `same-origin`, not `no-referrer`: with `no-referrer`
//!   Chrome sends a form's `Origin` as `null`, and every POST was refused;
//! - bodies, headers and reads are bounded, and nothing is ever opened from disk.
//!
//! Plain HTTP: the address travels unencrypted on the home network, which is
//! fine for a public repository URL and nothing else is sent.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_secs(10 * 60);
const MAX_REQUESTS: usize = 64;
/// Connections handled at once; more are closed straight away.
const MAX_OPEN: usize = 8;
const MAX_HEADERS: usize = 8 * 1024;
const MAX_BODY: usize = 4 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// For a whole request, however it trickles in.
const REQUEST_TIME: Duration = Duration::from_secs(10);
const TOKEN_ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// The page's words, in the TV's language.
pub struct Words {
    pub lang: String,
    pub title: String,
    pub label: String,
    pub button: String,
    pub sent: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    Nothing,
    Url(String),
    /// The page is over (`LIFETIME`, `MAX_REQUESTS`): its code no longer works.
    Stopped,
}

/// A running server. Dropping it stops it.
pub struct Companion {
    pub url: String,
    stop: Arc<AtomicBool>,
    urls: Receiver<String>,
}

impl Drop for Companion {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Companion {
    /// `loopback`: bind 127.0.0.1 instead of the LAN (screenshots, tests).
    pub fn start(loopback: bool, words: Words) -> Result<Self, String> {
        let ip = if loopback {
            Ipv4Addr::LOCALHOST
        } else {
            lan_ipv4()?
        };
        let listener = TcpListener::bind((ip, 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        let token = token()?;
        let url = format!("http://{addr}/{token}/");
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, urls) = channel();
        let page = Page {
            host: addr.to_string(),
            path: format!("/{token}/"),
            words,
        };
        let flag = stop.clone();
        thread::spawn(move || serve(listener, page, flag, tx));
        Ok(Companion { url, stop, urls })
    }

    /// An address the phone sent, if one came.
    pub fn received(&self) -> Received {
        match self.urls.try_recv() {
            Ok(url) => Received::Url(url),
            Err(TryRecvError::Empty) => Received::Nothing,
            Err(TryRecvError::Disconnected) => Received::Stopped,
        }
    }
}

/// The IPv4 the TV uses on its LAN: the source address of the default route
/// when that is private, else the first private address of an interface that
/// is up and not a tunnel (a VPN can own the default route). Connecting a UDP
/// socket sends nothing; it only asks for a route.
fn lan_ipv4() -> Result<Ipv4Addr, String> {
    let lan = |ip: Ipv4Addr| ip.is_private() || ip.is_link_local();
    let routed = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|s| s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).map(|_| s))
        .and_then(|s| s.local_addr());
    if let Ok(SocketAddr::V4(a)) = routed
        && lan(*a.ip())
    {
        return Ok(*a.ip());
    }
    interface_ipv4s()
        .into_iter()
        .find(|ip| lan(*ip))
        .ok_or_else(|| "no private IPv4 on this network".into())
}

/// IPv4 addresses of interfaces that are up, not loopback, not point-to-point.
fn interface_ipv4s() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list we walk read-only and free once.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut p = list;
        while !p.is_null() {
            let i = &*p;
            let flags = i.ifa_flags as libc::c_int;
            let wanted = flags & libc::IFF_UP != 0
                && flags & (libc::IFF_LOOPBACK | libc::IFF_POINTOPOINT) == 0;
            if wanted
                && !i.ifa_addr.is_null()
                && libc::c_int::from((*i.ifa_addr).sa_family) == libc::AF_INET
            {
                let sin = &*(i.ifa_addr as *const libc::sockaddr_in);
                out.push(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
            }
            p = i.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    out
}

/// 16 base58 characters, about 93 bits, read from the kernel's random source.
fn token() -> Result<String, String> {
    let mut f = std::fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
    let mut out = String::with_capacity(16);
    while out.len() < 16 {
        let mut b = [0u8; 32];
        f.read_exact(&mut b).map_err(|e| e.to_string())?;
        // 232 is the largest multiple of 58 below 256: no modulo bias.
        for x in b.into_iter().filter(|x| *x < 232).take(16 - out.len()) {
            out.push(TOKEN_ALPHABET[(x % 58) as usize] as char);
        }
    }
    Ok(out)
}

struct Page {
    host: String,
    path: String,
    words: Words,
}

fn serve(listener: TcpListener, page: Page, stop: Arc<AtomicBool>, urls: Sender<String>) {
    let until = Instant::now() + LIFETIME;
    let page = Arc::new(page);
    let busy = Arc::new(AtomicUsize::new(0));
    let mut served = 0;
    while !stop.load(Ordering::Relaxed) && Instant::now() < until && served < MAX_REQUESTS {
        match listener.accept() {
            Ok((mut stream, peer)) => {
                // Phone browsers open spare connections that may never send a
                // byte: each gets its own short-lived thread, so one of those
                // cannot hold up the real request behind it.
                if !local_peer(peer) || busy.load(Ordering::Relaxed) >= MAX_OPEN {
                    continue;
                }
                served += 1;
                busy.fetch_add(1, Ordering::Relaxed);
                let (page, stop, urls, busy) =
                    (page.clone(), stop.clone(), urls.clone(), busy.clone());
                thread::spawn(move || {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                    if let Some(url) = handle(&mut stream, &page, &stop)
                        && !stop.load(Ordering::Relaxed)
                    {
                        let _ = urls.send(url);
                    }
                    busy.fetch_sub(1, Ordering::Relaxed);
                });
            }
            // Nothing waiting: check the stop flag ten times a second.
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn local_peer(peer: SocketAddr) -> bool {
    match peer.ip() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(_) => false,
    }
}

/// Answer one request. Returns the address the phone sent, if any.
fn handle(stream: &mut TcpStream, page: &Page, stop: &AtomicBool) -> Option<String> {
    let Ok(req) = read_request(stream, stop) else {
        let _ = reply(stream, "400 Bad Request", &error_page("400 Bad Request"));
        return None;
    };
    if req.host.as_deref() != Some(page.host.as_str()) {
        let _ = reply(stream, "404 Not Found", &error_page("404 Not Found"));
        return None;
    }
    if req.target == page.path.trim_end_matches('/') {
        let _ = write!(
            stream,
            "HTTP/1.1 303 See Other\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            page.path
        );
        return None;
    }
    if req.target != page.path {
        let _ = reply(stream, "404 Not Found", &error_page("404 Not Found"));
        return None;
    }
    match req.method.as_str() {
        "GET" => {
            let _ = reply(stream, "200 OK", &form(page, None));
            None
        }
        "POST" => {
            let own = format!("http://{}", page.host);
            if req.origin.as_deref().is_some_and(|o| o != own) {
                let _ = reply(stream, "403 Forbidden", &error_page("403 Forbidden"));
                return None;
            }
            let url = form_value(&req.body, "url")
                .map(|u| u.trim().to_owned())
                .filter(|u| !u.is_empty() && crate::cli::is_plain_url(u));
            let _ = reply(stream, "200 OK", &form(page, url.as_deref()));
            url
        }
        _ => {
            let _ = reply(
                stream,
                "405 Method Not Allowed",
                &error_page("405 Method Not Allowed"),
            );
            None
        }
    }
}

struct Request {
    method: String,
    target: String,
    host: Option<String>,
    origin: Option<String>,
    body: String,
}

fn read_request(stream: &mut TcpStream, stop: &AtomicBool) -> Result<Request, ()> {
    let until = Instant::now() + REQUEST_TIME;
    let mut read = |chunk: &mut [u8]| {
        if stop.load(Ordering::Relaxed) || Instant::now() > until {
            return Err(());
        }
        stream.read(chunk).map_err(drop)
    };
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEADERS {
            return Err(());
        }
        let n = read(&mut chunk)?;
        if n == 0 {
            return Err(());
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = std::str::from_utf8(&buf[..head_end]).map_err(drop)?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().ok_or(())?.split(' ');
    let (method, target) = (first.next().ok_or(())?, first.next().ok_or(())?);
    let (mut host, mut origin, mut length) = (None, None, 0usize);
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(())?;
        let value = value.trim().to_owned();
        match name.to_ascii_lowercase().as_str() {
            "host" => host = Some(value),
            "origin" => origin = Some(value),
            "content-length" => length = value.parse().map_err(drop)?,
            "transfer-encoding" => return Err(()),
            _ => {}
        }
    }
    if length > MAX_BODY {
        return Err(());
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < length {
        let n = read(&mut chunk)?;
        if n == 0 {
            return Err(());
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    Ok(Request {
        method: method.to_owned(),
        target: target.to_owned(),
        host,
        origin,
        body: String::from_utf8(body).map_err(drop)?,
    })
}

fn reply(stream: &mut TcpStream, status: &str, html: &str) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nReferrer-Policy: same-origin\r\n\
         X-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; \
         style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'\r\n\r\n",
        html.len()
    )?;
    stream.write_all(html.as_bytes())
}

/// Errors say so in a line of text: an empty answer shows as a blank page.
fn error_page(status: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><title>{0}</title><p>Homecraft: {0}</p>",
        esc(status)
    )
}

/// The whole page: one field and one button, styled inline, no script.
fn form(page: &Page, sent: Option<&str>) -> String {
    let w = &page.words;
    let note = sent.map_or(String::new(), |u| {
        format!("<p class=ok>{}<br><b>{}</b></p>", esc(&w.sent), esc(u))
    });
    format!(
        "<!doctype html><html lang={lang}><meta charset=utf-8>\
<meta name=viewport content='width=device-width,initial-scale=1'><title>{title}</title>\
<style>body{{font:17px system-ui,sans-serif;background:#11151b;color:#e8ecef;margin:0;padding:28px}}\
h1{{font-size:24px;margin:0 0 20px}}label{{display:block;color:#9aa4ad;margin-bottom:8px}}\
input,button{{box-sizing:border-box;width:100%;font:inherit;border-radius:12px;border:0;padding:14px}}\
input{{background:#222831;color:inherit;margin-bottom:14px}}\
button{{background:#8fd8a8;color:#0d1a12;font-weight:600}}\
.ok{{background:#1d2b23;border-radius:12px;padding:14px;word-break:break-all}}</style>\
<h1>Homecraft · {title}</h1>{note}<form method=post><label for=u>{label}</label>\
<input id=u name=url type=url inputmode=url autocomplete=off autocapitalize=off required \
placeholder='https://github.com/…'><button>{button}</button></form></html>",
        lang = esc(&w.lang),
        title = esc(&w.title),
        label = esc(&w.label),
        button = esc(&w.button),
    )
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// `key`'s value in an `application/x-www-form-urlencoded` body.
fn form_value(body: &str, key: &str) -> Option<String> {
    body.split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .and_then(|(_, v)| percent_decode(v))
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = s.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words() -> Words {
        Words {
            lang: "en".into(),
            title: "Add a source".into(),
            label: "Address".into(),
            button: "Send to the TV".into(),
            sent: "Sent. Confirm it on the TV.".into(),
        }
    }

    fn http(addr: &str, raw: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn the_phone_sends_an_address_and_strangers_get_nothing() {
        let c = Companion::start(true, words()).unwrap();
        let rest = c.url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        let path = format!("/{path}");
        assert_eq!(path.len(), 18, "16-character token between slashes");

        let page = http(
            host,
            &format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        );
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.contains("<form method=post>"));
        // With no-referrer, Chrome posts the form with `Origin: null` (blank page on the TV, 0.2.6).
        assert!(page.contains("Referrer-Policy: same-origin"));
        assert!(!page.contains("no-referrer"));

        // Wrong token, wrong Host (DNS rebinding), another site's form.
        let wrong = http(
            host,
            &format!("GET /nope/ HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        );
        assert!(wrong.starts_with("HTTP/1.1 404"));
        let rebound = http(
            host,
            &format!("GET {path} HTTP/1.1\r\nHost: evil.example\r\n\r\n"),
        );
        assert!(rebound.starts_with("HTTP/1.1 404"));
        let body = "url=https%3A%2F%2Fevil";
        let foreign = http(
            host,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://evil.example\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(foreign.starts_with("HTTP/1.1 403"));

        let body = "url=https%3A%2F%2Fgithub.com%2Fecklf%2Flg-luma+";
        let sent = http(
            host,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(sent.contains("Confirm it on the TV"), "{sent}");
        assert_eq!(
            match c.received() {
                Received::Url(u) => Some(u),
                _ => None,
            }
            .as_deref(),
            Some("https://github.com/ecklf/lg-luma")
        );
        assert_eq!(c.received(), Received::Nothing, "only what the phone sent");
    }

    #[test]
    fn idle_connections_do_not_hold_up_the_real_one() {
        let c = Companion::start(true, words()).unwrap();
        let rest = c.url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        // What a phone browser opens ahead of time and never uses.
        let _idle: Vec<_> = (0..2).map(|_| TcpStream::connect(host).unwrap()).collect();
        thread::sleep(Duration::from_millis(250));
        let t = Instant::now();
        let page = http(
            host,
            &format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        );
        assert!(page.starts_with("HTTP/1.1 200"));
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    }

    #[test]
    fn stops_when_dropped() {
        let c = Companion::start(true, words()).unwrap();
        let host = c.url[7..].split('/').next().unwrap().to_owned();
        drop(c);
        thread::sleep(Duration::from_millis(300));
        assert!(TcpStream::connect(&host).is_err());
    }

    #[test]
    fn page_text_is_escaped() {
        assert_eq!(esc("<a href='x'>&"), "&lt;a href=&#39;x&#39;&gt;&amp;");
        assert_eq!(percent_decode("a%2Fb+c").as_deref(), Some("a/b c"));
        assert_eq!(percent_decode("bad%G1"), None);
    }
}

#[cfg(test)]
mod lan {
    use super::*;

    /// Binds the real LAN address: run by hand with `--ignored`, never in CI.
    #[test]
    #[ignore]
    fn serves_on_the_lan_ipv4_only() {
        let c = Companion::start(false, tests_words()).unwrap();
        eprintln!("{}", c.url);
        let host = c.url[7..].split('/').next().unwrap().to_owned();
        let ip: SocketAddr = host.parse().unwrap();
        assert!(matches!(ip.ip(), IpAddr::V4(v) if v.is_private()));
        // Not on loopback, nor on any other address.
        assert!(TcpStream::connect(("127.0.0.1", ip.port())).is_err());
        std::thread::sleep(Duration::from_secs(20));
        drop(c);
    }

    fn tests_words() -> Words {
        Words {
            lang: "es".into(),
            title: "Añadir una fuente".into(),
            label: "Dirección".into(),
            button: "Enviar a la TV".into(),
            sent: "Enviada. Confírmala en la TV:".into(),
        }
    }
}
