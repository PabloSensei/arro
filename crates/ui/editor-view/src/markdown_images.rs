//! The pictures a markdown preview takes from the internet: a small queue of downloads
//! on threads of their own, the format of the bytes and the cache of the state folder.
//! Nothing here runs on the window thread.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

use futures_channel::oneshot;
use ui_kit::gpui::ImageFormat;

/// The pictures of one page that download at the same time: more of them wait in the
/// queue instead of taking threads of the background executor.
pub(crate) const MAX_WORKERS: usize = 4;
/// How long one picture may take before it is dropped.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);
/// The largest picture the preview takes, in bytes.
pub(crate) const MAX_BYTES: usize = 10 * 1024 * 1024;
/// The redirects followed, as the other client of the window does.
const REDIRECTS: u32 = 5;

/// Whether the address of a picture names a server rather than a file of the project.
pub(crate) fn is_remote(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// One picture to download and the channel the caller waits on.
struct Job {
    url: String,
    cache: Option<PathBuf>,
    reply: oneshot::Sender<Result<Vec<u8>, String>>,
}

/// The queue of downloads and the workers taking from it, started at the first picture.
/// A worker holds the receiver only while it waits for a job, so up to [`MAX_WORKERS`]
/// downloads run at once and the rest wait here rather than in the background executor.
fn queue() -> &'static mpsc::Sender<Job> {
    static QUEUE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        for index in 0..MAX_WORKERS {
            let receiver = Arc::clone(&receiver);
            let worker = std::thread::Builder::new()
                .name(format!("markdown-images-{index}"))
                .spawn(move || {
                    loop {
                        let next = {
                            let queue = receiver
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            queue.recv()
                        };
                        let Ok(job) = next else { break };
                        let bytes = fetch(&job.url, job.cache.as_deref());
                        // The preview may be closed by now: the answer goes nowhere.
                        let _ = job.reply.send(bytes);
                    }
                });
            if worker.is_err() {
                break;
            }
        }
        sender
    })
}

/// Puts a remote picture in the queue and returns the channel its bytes arrive on.
fn submit(url: String, cache: Option<PathBuf>) -> oneshot::Receiver<Result<Vec<u8>, String>> {
    let (reply, answer) = oneshot::channel();
    if let Err(error) = queue().send(Job { url, cache, reply }) {
        // No worker takes jobs: the caller reads the reason from the channel.
        let _ = error
            .0
            .reply
            .send(Err("the picture queue stopped".to_owned()));
    }
    answer
}

/// The bytes of a remote picture from the cache or the server, awaited away from the
/// window and from the background executor.
pub(crate) async fn request(url: String, cache: Option<PathBuf>) -> Result<Vec<u8>, String> {
    submit(url, cache)
        .await
        .map_err(|_| "the picture queue dropped the request".to_owned())?
}

/// The bytes of a remote picture: what the cache under `cache` holds, or the answer of
/// the server, which the next call finds in the cache too.
pub(crate) fn fetch(url: &str, cache: Option<&Path>) -> Result<Vec<u8>, String> {
    let cached = cache.map(|folder| folder.join(cache_name(url)));
    if let Some(path) = &cached
        && let Ok(bytes) = std::fs::read(path)
        && !bytes.is_empty()
        && bytes.len() <= MAX_BYTES
    {
        return Ok(bytes);
    }
    let bytes = download(url)?;
    if let (Some(folder), Some(path)) = (cache, cached)
        && std::fs::create_dir_all(folder).is_ok()
    {
        let _ = std::fs::write(path, &bytes);
    }
    Ok(bytes)
}

/// The name of the file a picture of `url` is kept under in the cache.
fn cache_name(url: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// One request with the time and the size the preview allows.
fn download(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .timeout_connect(Some(TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(REDIRECTS)
        .max_redirects_will_error(true)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let response = agent
        .get(url)
        .call()
        .map_err(|error| format!("the picture did not come: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("the server answered {}", status.as_u16()));
    }
    let length = response
        .headers()
        .get("content-length")
        .and_then(|value| std::str::from_utf8(value.as_bytes()).ok())
        .and_then(|value| value.parse::<u64>().ok());
    if length.is_some_and(|length| length > MAX_BYTES as u64) {
        return Err(format!("the picture is larger than {MAX_BYTES} bytes"));
    }
    let mut reader = response.into_body().into_reader();
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                if bytes.len() + read > MAX_BYTES {
                    return Err(format!("the picture is larger than {MAX_BYTES} bytes"));
                }
                bytes.extend_from_slice(&buffer[..read]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("the picture did not come: {error}")),
        }
    }
    if bytes.is_empty() {
        return Err("the server sent no picture".to_owned());
    }
    Ok(bytes)
}

/// The format of the bytes, from their first characters and then from the address.
pub(crate) fn format_of(bytes: &[u8], url: &str) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    if head.contains("<svg") {
        return Some(ImageFormat::Svg);
    }
    let path = url.split(['#', '?']).next().unwrap_or_default();
    let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        "svg" => Some(ImageFormat::Svg),
        "bmp" => Some(ImageFormat::Bmp),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use futures_channel::oneshot;
    use ui_kit::gpui::ImageFormat;

    use super::{MAX_WORKERS, cache_name, format_of, is_remote, submit};

    /// A server of pictures on the loopback, which remembers how many connections it
    /// answered at once.
    struct PictureServer {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        peak: Arc<AtomicUsize>,
        served: Arc<AtomicUsize>,
    }

    impl PictureServer {
        fn start(body: Vec<u8>, hold: Duration) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a loopback port");
            listener
                .set_nonblocking(true)
                .expect("a non-blocking listener");
            let addr = listener.local_addr().expect("the address of the server");
            let stop = Arc::new(AtomicBool::new(false));
            let active = Arc::new(AtomicUsize::new(0));
            let peak = Arc::new(AtomicUsize::new(0));
            let served = Arc::new(AtomicUsize::new(0));
            let accept_stop = Arc::clone(&stop);
            let accept_active = Arc::clone(&active);
            let accept_peak = Arc::clone(&peak);
            let accept_served = Arc::clone(&served);
            std::thread::spawn(move || {
                while !accept_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let active = Arc::clone(&accept_active);
                            let peak = Arc::clone(&accept_peak);
                            let served = Arc::clone(&accept_served);
                            let body = body.clone();
                            std::thread::spawn(move || {
                                // The accepted socket inherits the non-blocking mode on
                                // Windows, where a read before the request arrives fails.
                                let _ = stream.set_nonblocking(false);
                                // Closing a socket with an unread request resets the
                                // connection, so the request is read before the answer.
                                let mut received = Vec::new();
                                let mut buffer = [0u8; 1024];
                                while !received.windows(4).any(|window| window == b"\r\n\r\n") {
                                    match stream.read(&mut buffer) {
                                        Ok(0) | Err(_) => break,
                                        Ok(read) => received.extend_from_slice(&buffer[..read]),
                                    }
                                }
                                let running = active.fetch_add(1, Ordering::SeqCst) + 1;
                                peak.fetch_max(running, Ordering::SeqCst);
                                // The answer waits, so the pictures of a burst overlap.
                                std::thread::sleep(hold);
                                let head = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\
                                     Content-Type: image/png\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(head.as_bytes());
                                let _ = stream.write_all(&body);
                                let _ = stream.flush();
                                served.fetch_add(1, Ordering::SeqCst);
                                active.fetch_sub(1, Ordering::SeqCst);
                            });
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                addr,
                stop,
                peak,
                served,
            }
        }

        fn url(&self, name: &str) -> String {
            format!("http://{}/{name}", self.addr)
        }

        fn peak(&self) -> usize {
            self.peak.load(Ordering::SeqCst)
        }

        fn served(&self) -> usize {
            self.served.load(Ordering::SeqCst)
        }
    }

    impl Drop for PictureServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    /// Waits for the answer of one queued picture, as the window's executor would.
    fn wait(mut answer: oneshot::Receiver<Result<Vec<u8>, String>>) -> Result<Vec<u8>, String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match answer.try_recv() {
                Ok(Some(bytes)) => return bytes,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(None) => panic!("a picture did not arrive"),
                Err(_) => return Err("the queue dropped the request".to_owned()),
            }
        }
    }

    #[test]
    fn an_address_of_a_server_is_remote_and_a_file_is_not() {
        assert!(is_remote("https://example.com/a.png"));
        assert!(is_remote("HTTP://example.com/a.png"));
        assert!(is_remote("  http://example.com/a.png  "));
        assert!(!is_remote("docs/a.png"));
        assert!(!is_remote("file:///C:/work/a.png"));
        assert!(!is_remote(""));
    }

    #[test]
    fn the_format_comes_from_the_bytes_first_and_the_address_after() {
        assert_eq!(
            format_of(
                &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0],
                "a.bin"
            ),
            Some(ImageFormat::Png)
        );
        assert_eq!(format_of(b"GIF89a....", "a.bin"), Some(ImageFormat::Gif));
        assert_eq!(
            format_of(b"RIFF\x00\x00\x00\x00WEBPVP8 ", "a.bin"),
            Some(ImageFormat::Webp)
        );
        assert_eq!(
            format_of(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", "a.bin"),
            Some(ImageFormat::Svg)
        );
        assert_eq!(format_of(b"not a picture", "a.png"), Some(ImageFormat::Png));
        assert_eq!(format_of(b"not a picture", "a.txt"), None);
    }

    #[test]
    fn the_name_of_a_cached_picture_tells_one_address_from_another() {
        assert_ne!(
            cache_name("https://example.com/a.png"),
            cache_name("https://example.com/b.png")
        );
        assert_eq!(
            cache_name("https://example.com/a.png"),
            cache_name("https://example.com/a.png")
        );
    }

    #[test]
    fn more_pictures_than_workers_wait_in_the_queue_and_all_arrive() {
        let body = b"\x89PNG\r\n\x1a\n".to_vec();
        let server = PictureServer::start(body.clone(), Duration::from_millis(50));
        let answers: Vec<_> = (0..12)
            .map(|index| submit(server.url(&format!("picture-{index}.png")), None))
            .collect();
        for answer in answers {
            assert_eq!(wait(answer).expect("a picture of the server"), body);
        }
        assert_eq!(server.served(), 12);
        assert!(
            server.peak() <= MAX_WORKERS,
            "{} downloads went at once",
            server.peak()
        );
    }

    #[test]
    fn an_answer_nobody_reads_does_not_stop_the_queue() {
        let body = b"\x89PNG\r\n\x1a\n".to_vec();
        let server = PictureServer::start(body.clone(), Duration::from_millis(50));
        // The preview closes before the worker answers: the channel goes with it.
        drop(submit(server.url("closed.png"), None));
        assert_eq!(
            wait(submit(server.url("after.png"), None)).expect("the next picture"),
            body
        );
        assert!(
            server.peak() <= MAX_WORKERS,
            "{} downloads went at once",
            server.peak()
        );
    }
}
