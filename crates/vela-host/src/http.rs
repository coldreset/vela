//! The smallest HTTP/1.1 client a download needs: one `GET` with a `Range`
//! header, no TLS.
//!
//! `https://` is refused here on purpose — no TLS library is linked into Vela.
//! When the machine has `curl`, [`CurlStream`] speaks TLS for it instead.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

use crate::fetch::StreamTransport;

/// Plain HTTP over a socket.
pub struct HttpTransport;

impl StreamTransport for HttpTransport {
    fn open(&self, url: &str, start: u64, end: Option<u64>) -> io::Result<Box<dyn Read>> {
        let target = parse_url(url)?;
        let mut stream = TcpStream::connect((target.host.as_str(), target.port))?;
        let range = match end {
            Some(end) => format!("bytes={start}-{end}"),
            None => format!("bytes={start}-"),
        };
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nRange: {range}\r\nUser-Agent: vela\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            target.path, target.host
        );
        stream.write_all(request.as_bytes())?;
        stream.flush()?;

        let mut reader = BufReader::new(stream);
        let status = read_status(&mut reader)?;
        let headers = read_headers(&mut reader)?;
        // a Range was asked for, so 206 is the only honest answer: 200 means the
        // server ignored it and is about to send the whole file
        let ranged = start > 0 || end.is_some();
        if ranged && status != 206 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("server answered {status} to a Range request"),
            ));
        }
        if status != 200 && status != 206 {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("server answered {status}"),
            ));
        }
        if headers.chunked {
            Ok(Box::new(ChunkedReader::new(reader)))
        } else {
            Ok(Box::new(reader))
        }
    }
}

/// `curl` as a streaming transport: it is the only thing here that can do TLS.
pub struct CurlStream;

impl StreamTransport for CurlStream {
    fn open(&self, url: &str, start: u64, end: Option<u64>) -> io::Result<Box<dyn Read>> {
        let range = match end {
            Some(end) => format!("{start}-{end}"),
            None => format!("{start}-"),
        };
        let mut child = Command::new("curl")
            .args([
                "-sSfL",
                "--retry",
                "3",
                "--retry-delay",
                "1",
                "--range",
                &range,
                url,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let out = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("curl gave no stdout"))?;
        Ok(Box::new(CurlReader {
            inner: out,
            child: Some(child),
            finished: false,
        }))
    }
}

struct CurlReader {
    inner: std::process::ChildStdout,
    child: Option<Child>,
    finished: bool,
}

impl Read for CurlReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n == 0 && !self.finished {
            self.finished = true;
            if let Some(mut child) = self.child.take() {
                let status = child.wait()?;
                if !status.success() {
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        format!("curl failed: {status}"),
                    ));
                }
            }
        }
        Ok(n)
    }
}

impl Drop for CurlReader {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct Target {
    host: String,
    port: u16,
    path: String,
}

/// Ask how big the file is without downloading it: one byte, and the
/// `Content-Range` header says what the whole thing weighs. `None` when the
/// server will not say.
pub fn total_size(url: &str) -> Option<u64> {
    let target = parse_url(url).ok()?;
    let mut stream = TcpStream::connect((target.host.as_str(), target.port)).ok()?;
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nRange: bytes=0-0\r\nUser-Agent: vela\r\nConnection: close\r\n\r\n",
        target.path, target.host
    );
    stream.write_all(request.as_bytes()).ok()?;
    stream.flush().ok()?;
    let mut reader = BufReader::new(stream);
    read_status(&mut reader).ok()?;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-range") {
                return value.trim().rsplit('/').next()?.trim().parse().ok();
            }
        }
    }
    None
}

fn parse_url(url: &str) -> io::Result<Target> {
    let Some(rest) = url.strip_prefix("http://") else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            if url.starts_with("https://") {
                "https needs curl or wget on this machine; plain http works"
            } else {
                "only http:// URLs work here"
            },
        ));
    };
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (
            host.to_string(),
            port.parse::<u16>()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad port"))?,
        ),
        None => (authority.to_string(), 80),
    };
    if host.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no host in URL"));
    }
    Ok(Target {
        host,
        port,
        path: path.to_string(),
    })
}

fn read_status<R: BufRead>(reader: &mut R) -> io::Result<u16> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "server closed before the status line",
        ));
    }
    line.split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no status code"))
}

struct Headers {
    chunked: bool,
}

fn read_headers<R: BufRead>(reader: &mut R) -> io::Result<Headers> {
    let mut chunked = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }
    Ok(Headers { chunked })
}

/// Decodes `Transfer-Encoding: chunked` bodies.
struct ChunkedReader<R: BufRead> {
    inner: R,
    left: u64,
    done: bool,
}

impl<R: BufRead> ChunkedReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            left: 0,
            done: false,
        }
    }
}

impl<R: BufRead> Read for ChunkedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done {
            return Ok(0);
        }
        if self.left == 0 {
            let mut line = String::new();
            if self.inner.read_line(&mut line)? == 0 {
                self.done = true;
                return Ok(0);
            }
            let size = line
                .trim()
                .split(';')
                .next()
                .unwrap_or("0")
                .trim();
            let size = u64::from_str_radix(size, 16)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad chunk size"))?;
            if size == 0 {
                self.done = true;
                return Ok(0);
            }
            self.left = size;
        }
        let want = buf.len().min(self.left as usize);
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "chunk ended early",
            ));
        }
        self.left -= n as u64;
        if self.left == 0 {
            // the CRLF that ends the chunk
            let mut line = String::new();
            let _ = self.inner.read_line(&mut line);
        }
        Ok(n)
    }
}
