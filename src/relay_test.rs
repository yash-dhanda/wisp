//! Proxies for tests: they want a login, really connect, and note what they were asked for. Any
//! host name leads to `site` on this PC. Used by `apptest`.

use crate::network::{Kind, basic};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
};

pub struct Upstream {
    pub port: u16,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Upstream {
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

pub fn upstream(kind: Kind, site: u16, user: &'static str, pass: &'static str) -> Upstream {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let up = Upstream { port: listener.local_addr().expect("its address").port(), asked: Arc::default() };
    let asked = up.asked.clone();
    thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let asked = asked.clone();
            thread::spawn(move || if kind == Kind::Socks5 { socks(client, site, user, pass, &asked) } else { http(client, site, user, pass, &asked) });
        }
    });
    up
}

fn field(s: &mut TcpStream) -> io::Result<String> {
    let mut len = [0u8];
    s.read_exact(&mut len)?;
    let mut text = vec![0u8; len[0].into()];
    s.read_exact(&mut text)?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

fn socks(mut s: TcpStream, site: u16, user: &str, pass: &str, asked: &Mutex<Vec<String>>) -> io::Result<()> {
    let mut one = [0u8; 1];
    s.read_exact(&mut one)?;
    if !field(&mut s)?.contains('\u{2}') {
        return s.write_all(&[5, 0xff]);
    }
    s.write_all(&[5, 2])?;
    s.read_exact(&mut one)?;
    let good = field(&mut s)? == user && field(&mut s)? == pass;
    s.write_all(&[1, u8::from(!good)])?;
    if !good {
        return Ok(());
    }
    let mut ask = [0u8; 4];
    s.read_exact(&mut ask)?;
    let host = if ask[3] == 1 {
        let mut ip = [0u8; 4];
        s.read_exact(&mut ip)?;
        std::net::Ipv4Addr::from(ip).to_string()
    } else {
        field(&mut s)?
    };
    let mut port = [0u8; 2];
    s.read_exact(&mut port)?;
    asked.lock().unwrap().push(format!("{host}:{}", u16::from_be_bytes(port)));
    s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    pipe(s, TcpStream::connect(("127.0.0.1", site))?)
}

fn http(mut s: TcpStream, site: u16, user: &str, pass: &str, asked: &Mutex<Vec<String>>) -> io::Result<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") && head.len() < 65_536 {
        let mut byte = [0u8];
        s.read_exact(&mut byte)?;
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let what = text.split(' ').nth(1).unwrap_or_default();
    if !text.contains(&format!("Proxy-Authorization: {}\r\n", basic(user, pass))) {
        return s.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"up\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
    asked.lock().unwrap().push(what.to_string());
    let mut up = TcpStream::connect(("127.0.0.1", site))?;
    if text.starts_with("CONNECT ") {
        s.write_all(b"HTTP/1.1 200 OK\r\n\r\n")?;
    } else {
        up.write_all(&head)?;
    }
    pipe(s, up)
}

fn pipe(client: TcpStream, up: TcpStream) -> io::Result<()> {
    let (mut a, mut b) = (client.try_clone()?, up.try_clone()?);
    thread::spawn(move || {
        let _ = io::copy(&mut a, &mut b);
        let _ = b.shutdown(Shutdown::Write);
    });
    let (mut a, mut b) = (up, client);
    let _ = io::copy(&mut a, &mut b);
    b.shutdown(Shutdown::Write)
}
