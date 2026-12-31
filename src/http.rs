//! A small HTTP/1.1 client that can only talk to 127.0.0.1.
//!
//! The address is a constant, there is no name lookup, no proxy and no redirect,
//! so nothing here can reach another machine.

use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::time::Duration;

const HOST: Ipv4Addr = Ipv4Addr::LOCALHOST;

pub struct Response {
    pub status: u16,
    pub body: Box<dyn BufRead + Send>,
}

impl Response {
    pub fn text(mut self) -> Result<String> {
        let mut s = String::new();
        self.body.read_to_string(&mut s)?;
        Ok(s)
    }
}

/// An open connection. Closing it makes the server stop generating.
pub struct Conn {
    stream: TcpStream,
    port: u16,
}

/// Ends a request from another thread.
pub struct Closer(TcpStream);

impl Closer {
    pub fn close(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

impl Conn {
    /// `timeout` limits each read. `None` waits as long as the server needs.
    pub fn open(port: u16, timeout: Option<Duration>) -> Result<Self> {
        let addr = SocketAddr::from((HOST, port));
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
        stream.set_read_timeout(timeout)?;
        stream.set_nodelay(true)?;
        Ok(Self { stream, port })
    }

    pub fn closer(&self) -> Result<Closer> {
        Ok(Closer(self.stream.try_clone()?))
    }

    pub fn send(mut self, method: &str, path: &str, body: Option<&str>) -> Result<Response> {
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {HOST}:{}\r\nConnection: close\r\n", self.port);
        if let Some(b) = body {
            head += &format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len());
        }
        head += "\r\n";
        self.stream.write_all(head.as_bytes())?;
        if let Some(b) = body {
            self.stream.write_all(b.as_bytes())?;
        }
        read_response(self.stream)
    }
}

fn bad(msg: &str) -> Error {
    Error::new(ErrorKind::InvalidData, msg)
}

fn read_response(stream: impl Read + Send + 'static) -> Result<Response> {
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line)?;
    if line.is_empty() {
        return Err(Error::new(ErrorKind::UnexpectedEof, "the server closed the connection"));
    }
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| bad("not an HTTP response"))?;
    let (mut length, mut chunked) = (None, false);
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Err(bad("incomplete HTTP response"));
        }
        let h = line.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            let v = v.trim();
            if k.eq_ignore_ascii_case("content-length") {
                length = v.parse::<u64>().ok();
            } else if k.eq_ignore_ascii_case("transfer-encoding") {
                chunked = v.eq_ignore_ascii_case("chunked");
            }
        }
    }
    let body: Box<dyn BufRead + Send> = match (chunked, length) {
        (true, _) => Box::new(BufReader::new(Chunked { inner: r, left: 0, done: false })),
        (_, Some(n)) => Box::new(r.take(n)),
        _ => Box::new(r),
    };
    Ok(Response { status, body })
}

struct Chunked<R> {
    inner: R,
    left: usize,
    done: bool,
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let mut line = String::new();
        while self.left == 0 {
            if self.done {
                return Ok(0);
            }
            line.clear();
            self.inner.read_line(&mut line)?;
            if line == "\r\n" {
                continue; // the end of the previous chunk
            }
            let size = line.trim().split(';').next().unwrap_or("");
            self.left = usize::from_str_radix(size, 16).map_err(|_| bad("bad chunk size"))?;
            self.done = self.left == 0;
        }
        let want = self.left.min(buf.len());
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 && want > 0 {
            return Err(Error::new(ErrorKind::UnexpectedEof, "the reply was cut off"));
        }
        self.left -= n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &'static str) -> Response {
        read_response(raw.as_bytes()).unwrap()
    }

    #[test]
    fn reads_the_three_body_kinds() {
        let r = parse("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokEXTRA");
        assert_eq!((r.status, r.text().unwrap().as_str()), (200, "ok"));
        let r = parse("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nall of it");
        assert_eq!(r.text().unwrap(), "all of it");
        let r = parse("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nfox\r\nA\r\n runs away\r\n0\r\n\r\n");
        assert_eq!(r.text().unwrap(), "fox runs away");
    }
}
