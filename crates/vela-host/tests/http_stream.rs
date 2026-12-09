//! The streaming downloader and the plain-HTTP client, exercised against a
//! loopback server: no network, no phone.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use vela_host::fetch::{fetch_stream, FetchOutcome, FetchPlan, StreamTransport, Verified};
use vela_host::http::HttpTransport;
use vela_host::sha256::sha256_hex;

fn dir() -> std::path::PathBuf {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-tmp")
        .join(format!("http-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&p);
    p
}

/// One connection, one response built from the request text.
fn serve<F>(handler: F) -> (String, std::thread::JoinHandle<()>)
where
    F: Fn(&str) -> Vec<u8> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        if let Ok((mut sock, _)) = listener.accept() {
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let mut request = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
                request.push_str(&line);
            }
            let _ = sock.write_all(&handler(&request));
            let _ = sock.flush();
        }
    });
    (format!("http://127.0.0.1:{port}/file.bin"), handle)
}

/// Pull `bytes=a-b` (or `bytes=a-`) out of a request.
fn asked_range(request: &str) -> (u64, Option<u64>) {
    let line = request
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
        .expect("a Range header");
    let spec = line.split(':').nth(1).unwrap().trim();
    let spec = spec.strip_prefix("bytes=").unwrap();
    match spec.split_once('-') {
        Some((start, "")) => (start.parse().unwrap(), None),
        Some((start, end)) => (start.parse().unwrap(), Some(end.parse().unwrap())),
        None => (0, None),
    }
}

fn ranged_response(body: &[u8], start: u64, end: Option<u64>, chunked: bool) -> Vec<u8> {
    let end = end.unwrap_or(body.len() as u64 - 1);
    let slice = &body[start as usize..=end as usize];
    if chunked {
        let mut out = b"HTTP/1.1 206 Partial Content\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
        for piece in slice.chunks(7) {
            out.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
            out.extend_from_slice(piece);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"0\r\n\r\n");
        out
    } else {
        let mut out = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            slice.len()
        )
        .into_bytes();
        out.extend_from_slice(slice);
        out
    }
}

fn whole_response(body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

fn clean(name: &str) -> std::path::PathBuf {
    let dest = dir().join(name);
    let _ = std::fs::remove_file(&dest);
    let _ = std::fs::remove_file(FetchPlan::part_path(&dest));
    dest
}

#[test]
fn a_known_size_downloads_and_lands_after_the_hash_matches() {
    let body = b"vela http fixture bytes".to_vec();
    let want = sha256_hex(&body);
    let served = body.clone();
    let (url, handle) = serve(move |request| {
        let (start, end) = asked_range(request);
        ranged_response(&served, start, end, false)
    });

    let dest = clean("known.bin");
    let plan = FetchPlan::new(&url, Some(body.len() as u64), Some(&want), 0);
    let mut seen: Vec<(u64, Option<u64>)> = Vec::new();
    let mut progress = |written: u64, total: Option<u64>| seen.push((written, total));
    let mut never = || false;
    let out = fetch_stream(&plan, &dest, &HttpTransport, &mut progress, &mut never).unwrap();
    handle.join().unwrap();

    assert!(
        matches!(out, FetchOutcome::Verified(Verified::Ok { .. })),
        "{out:?}"
    );
    assert_eq!(std::fs::read(&dest).unwrap(), body);
    assert!(!FetchPlan::part_path(&dest).exists());
    assert_eq!(seen.last().unwrap().0, body.len() as u64);
}

#[test]
fn an_unknown_size_streams_to_the_end() {
    let body = b"unknown size body, sent in one open response".to_vec();
    let want = sha256_hex(&body);
    let served = body.clone();
    let (url, handle) = serve(move |_| whole_response(&served));

    let dest = clean("unknown.bin");
    let plan = FetchPlan::new(&url, None, Some(&want), 0);
    let mut progress = |_: u64, _: Option<u64>| {};
    let mut never = || false;
    let out = fetch_stream(&plan, &dest, &HttpTransport, &mut progress, &mut never).unwrap();
    handle.join().unwrap();

    assert!(
        matches!(out, FetchOutcome::Verified(Verified::Ok { .. })),
        "{out:?}"
    );
    assert_eq!(std::fs::read(&dest).unwrap(), body);
}

#[test]
fn a_chunked_body_is_decoded() {
    let body = b"chunked body that arrives in pieces".to_vec();
    let want = sha256_hex(&body);
    let served = body.clone();
    let (url, handle) = serve(move |request| {
        let (start, end) = asked_range(request);
        ranged_response(&served, start, end, true)
    });

    let dest = clean("chunked.bin");
    let plan = FetchPlan::new(&url, Some(body.len() as u64), Some(&want), 0);
    let mut progress = |_: u64, _: Option<u64>| {};
    let mut never = || false;
    let out = fetch_stream(&plan, &dest, &HttpTransport, &mut progress, &mut never).unwrap();
    handle.join().unwrap();

    assert!(
        matches!(out, FetchOutcome::Verified(Verified::Ok { .. })),
        "{out:?}"
    );
    assert_eq!(std::fs::read(&dest).unwrap(), body);
}

#[test]
fn a_server_that_ignores_range_is_refused() {
    let body = b"whole file".to_vec();
    let served = body.clone();
    let (url, handle) = serve(move |_| whole_response(&served));

    let dest = clean("ignores-range.bin");
    // asking for the tail only: a 200 here would land the wrong bytes
    let plan = FetchPlan::new(&url, Some(body.len() as u64), None, 4);
    let mut progress = |_: u64, _: Option<u64>| {};
    let mut never = || false;
    let err = fetch_stream(&plan, &dest, &HttpTransport, &mut progress, &mut never)
        .expect_err("must refuse");
    handle.join().unwrap();

    assert!(err.to_string().contains("Range"), "{err}");
    assert!(!dest.exists());
}

#[test]
fn a_resume_appends_to_the_part_file() {
    let body = b"resume me from the middle of this body".to_vec();
    let want = sha256_hex(&body);
    let have = 10u64;
    let served = body.clone();
    let (url, handle) = serve(move |request| {
        let (start, end) = asked_range(request);
        ranged_response(&served, start, end, false)
    });

    let dest = clean("resume.bin");
    std::fs::write(FetchPlan::part_path(&dest), &body[..have as usize]).unwrap();
    let plan = FetchPlan::new(&url, Some(body.len() as u64), Some(&want), have);
    let mut progress = |_: u64, _: Option<u64>| {};
    let mut never = || false;
    let out = fetch_stream(&plan, &dest, &HttpTransport, &mut progress, &mut never).unwrap();
    handle.join().unwrap();

    assert!(
        matches!(out, FetchOutcome::Verified(Verified::Ok { .. })),
        "{out:?}"
    );
    assert_eq!(std::fs::read(&dest).unwrap(), body);
}

#[test]
fn asking_to_stop_keeps_the_part_file() {
    let body = b"this download is told to stop".to_vec();
    let served = body.clone();
    let (url, handle) = serve(move |request| {
        let (start, end) = asked_range(request);
        ranged_response(&served, start, end, false)
    });

    let dest = clean("stopped.bin");
    let plan = FetchPlan::new(&url, Some(body.len() as u64), None, 0);
    let mut progress = |_: u64, _: Option<u64>| {};
    let mut always = || true;
    let out = fetch_stream(&plan, &dest, &HttpTransport, &mut progress, &mut always).unwrap();
    // the download never connected, so the server thread is still waiting; it
    // dies with the test process
    drop(handle);

    assert_eq!(out, FetchOutcome::Stopped { have: 0 });
    assert!(
        FetchPlan::part_path(&dest).exists(),
        "a paused download keeps what it has"
    );
    assert!(!dest.exists());
}

#[test]
fn https_is_refused_with_a_reason() {
    let err = match HttpTransport.open("https://example.com/a.img", 0, None) {
        Ok(_) => panic!("no TLS here"),
        Err(e) => e,
    };
    assert!(err.to_string().contains("https"), "{err}");
}

#[test]
fn a_url_without_a_scheme_is_refused() {
    let err = match HttpTransport.open("example.com/a.img", 0, None) {
        Ok(_) => panic!("needs a scheme"),
        Err(e) => e,
    };
    assert!(err.to_string().contains("http://"), "{err}");
}

/// The reader must not be handed a body it cannot finish.
#[test]
fn a_reader_is_readable_to_the_end() {
    let body = b"short".to_vec();
    let served = body.clone();
    let (url, handle) = serve(move |_| whole_response(&served));
    let mut reader = HttpTransport.open(&url, 0, None).unwrap();
    let mut got = Vec::new();
    reader.read_to_end(&mut got).unwrap();
    handle.join().unwrap();
    assert_eq!(got, body);
}
