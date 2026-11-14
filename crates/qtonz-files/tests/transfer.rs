//! File transfer between a real server and client over TLS on loopback.

use qtonz_files::{fetch, BlobStore, FetchRequest, FileAuthority, FileServer, FilesError, Served};
use qtonz_identity::tls_cert::make_tls_identity;
use qtonz_identity::DeviceKey;
use qtonz_net::transport::{TlsConfigs, TrustDecision, TrustOracle};
use qtonz_proto::consts::ALPN_FILE;
use qtonz_proto::file::FileRequest;
use qtonz_proto::{ContentHash, ConversationId, DeviceId};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

struct Oracle(Mutex<HashSet<DeviceId>>);
impl TrustOracle for Oracle {
    fn check(&self, d: &DeviceId) -> TrustDecision {
        if self.0.lock().unwrap().contains(d) {
            TrustDecision::Trusted
        } else {
            TrustDecision::Unknown
        }
    }
    fn accept_unknown_inbound(&self) -> bool {
        // Like an administrator device with enrollment open: the TLS layer lets
        // unknown devices in, and the file server must still refuse them.
        true
    }
}

/// Serves the files it was given, to everyone the oracle trusts, unless forbidden.
#[derive(Default)]
struct Authority {
    files: Mutex<HashMap<ContentHash, Served>>,
    forbidden: Mutex<HashSet<ContentHash>>,
    offsets: Mutex<Vec<u64>>,
}
impl FileAuthority for Authority {
    fn locate(&self, _device: DeviceId, req: &FileRequest) -> Result<Served, String> {
        self.offsets.lock().unwrap().push(req.offset);
        if self.forbidden.lock().unwrap().contains(&req.attachment_id) {
            return Err("forbidden".into());
        }
        self.files
            .lock()
            .unwrap()
            .get(&req.attachment_id)
            .cloned()
            .ok_or_else(|| "not_found".to_string())
    }
}

struct Holder {
    key: DeviceKey,
    server: FileServer,
    authority: Arc<Authority>,
    oracle: Arc<Oracle>,
    dir: tempfile::TempDir,
}

impl Holder {
    async fn start() -> Self {
        qtonz_net::BIND_LOOPBACK_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
        let key = DeviceKey::generate();
        let oracle = Arc::new(Oracle(Mutex::new(HashSet::new())));
        let authority = Arc::new(Authority::default());
        let tls = TlsConfigs::build_with_alpn(
            &make_tls_identity(&key).unwrap(),
            oracle.clone(),
            ALPN_FILE,
        )
        .unwrap();
        let server = FileServer::start(0, tls, oracle.clone(), authority.clone())
            .await
            .unwrap();
        Self {
            key,
            server,
            authority,
            oracle,
            dir: tempfile::tempdir().unwrap(),
        }
    }
    fn addr(&self) -> SocketAddr {
        format!("127.0.0.1:{}", self.server.port()).parse().unwrap()
    }
    /// Put a file on the holder; returns its id.
    fn add(&self, name: &str, bytes: &[u8]) -> ContentHash {
        let id = ContentHash::digest(bytes);
        let path = self.dir.path().join(format!("{}.bin", id.to_hex()));
        std::fs::write(&path, bytes).unwrap();
        self.authority.files.lock().unwrap().insert(
            id,
            Served {
                path,
                size: bytes.len() as u64,
                name: name.into(),
                mime: "application/octet-stream".into(),
            },
        );
        id
    }
    fn path_of(&self, id: &ContentHash) -> PathBuf {
        self.authority.files.lock().unwrap()[id].path.clone()
    }
}

struct Puller {
    key: DeviceKey,
    tls: TlsConfigs,
    blobs: BlobStore,
    _dir: tempfile::TempDir,
}

impl Puller {
    fn new(trusts: &[&Holder]) -> Self {
        let key = DeviceKey::generate();
        let oracle = Arc::new(Oracle(Mutex::new(
            trusts.iter().map(|h| h.key.device_id()).collect(),
        )));
        let tls = TlsConfigs::build_with_alpn(&make_tls_identity(&key).unwrap(), oracle, ALPN_FILE)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        Self {
            key,
            tls,
            blobs: BlobStore::new(dir.path().join("attachments")),
            _dir: dir,
        }
    }
    fn request(&self, h: &Holder, id: ContentHash, name: &str, size: usize) -> FetchRequest {
        FetchRequest {
            addr: h.addr(),
            expect_device: h.key.device_id(),
            attachment_id: id,
            conversation_id: ConversationId::new(),
            name: name.into(),
            expected_size: size as u64,
            cancel: CancellationToken::new(),
        }
    }
    async fn get(
        &self,
        h: &Holder,
        id: ContentHash,
        name: &str,
        size: usize,
    ) -> Result<PathBuf, FilesError> {
        fetch(
            &self.tls,
            &self.blobs,
            &self.request(h, id, name, size),
            |_, _| {},
        )
        .await
    }
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

fn read(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

#[tokio::test]
async fn whole_file_arrives_verified_under_a_safe_name() {
    let h = Holder::start().await;
    let p = Puller::new(&[&h]);
    h.oracle.0.lock().unwrap().insert(p.key.device_id());
    let data = bytes(700_000, 7);
    let id = h.add("Budget: Q3/Q4?.xlsx", &data);

    let mut last = (0, 0);
    let mut calls = 0;
    let path = fetch(
        &p.tls,
        &p.blobs,
        &p.request(&h, id, "Budget: Q3/Q4?.xlsx", data.len()),
        |d, t| {
            last = (d, t);
            calls += 1;
        },
    )
    .await
    .unwrap();
    assert_eq!(read(&path), data);
    assert_eq!(last, (700_000, 700_000));
    assert!(calls >= 3, "progress per chunk");
    // "Budget: Q3/Q4?.xlsx" → the last path component, with unsafe characters replaced.
    assert_eq!(path.file_name().unwrap().to_string_lossy(), "Q4_.xlsx");
    assert_eq!(p.blobs.part_len(&id), 0);
    // Asking again finds it locally and does not contact the holder.
    let before = h.authority.offsets.lock().unwrap().len();
    p.get(&h, id, "x", data.len()).await.unwrap();
    assert_eq!(h.authority.offsets.lock().unwrap().len(), before);
    // An empty file works too.
    let empty = h.add("empty.txt", b"");
    assert_eq!(read(&p.get(&h, empty, "empty.txt", 0).await.unwrap()), b"");
}

#[tokio::test]
async fn a_partial_download_resumes_where_it_stopped() {
    let h = Holder::start().await;
    let p = Puller::new(&[&h]);
    h.oracle.0.lock().unwrap().insert(p.key.device_id());
    let data = bytes(900_000, 3);
    let id = h.add("video.mp4", &data);
    std::fs::create_dir_all(p.blobs.dir(&id)).unwrap();
    std::fs::write(p.blobs.part_path(&id), &data[..300_000]).unwrap();

    let path = p.get(&h, id, "video.mp4", data.len()).await.unwrap();
    assert_eq!(read(&path), data);
    assert_eq!(h.authority.offsets.lock().unwrap().as_slice(), &[300_000]);
}

#[tokio::test]
async fn cancel_keeps_the_partial_file_and_the_next_attempt_finishes_it() {
    let h = Holder::start().await;
    let p = Puller::new(&[&h]);
    h.oracle.0.lock().unwrap().insert(p.key.device_id());
    let data = bytes(6_000_000, 9);
    let id = h.add("big.bin", &data);

    let req = p.request(&h, id, "big.bin", data.len());
    let cancel = req.cancel.clone();
    let r = fetch(&p.tls, &p.blobs, &req, |done, _| {
        if done >= 1_000_000 {
            cancel.cancel();
        }
    })
    .await;
    assert!(matches!(r, Err(FilesError::Cancelled)), "{r:?}");
    let kept = p.blobs.part_len(&id);
    assert!(kept >= 1_000_000 && kept < data.len() as u64, "kept {kept}");
    assert!(p.blobs.find(&id).is_none());

    let path = p.get(&h, id, "big.bin", data.len()).await.unwrap();
    assert_eq!(read(&path), data);
    let offsets = h.authority.offsets.lock().unwrap().clone();
    assert_eq!(offsets[0], 0);
    assert_eq!(offsets[1], kept, "resumed from the bytes already on disk");
}

#[tokio::test]
async fn a_corrupted_copy_is_detected_and_another_holder_serves_the_file() {
    let bad = Holder::start().await;
    let good = Holder::start().await;
    let p = Puller::new(&[&bad, &good]);
    for h in [&bad, &good] {
        h.oracle.0.lock().unwrap().insert(p.key.device_id());
    }
    let data = bytes(400_000, 5);
    let id = bad.add("contract.pdf", &data);
    good.add("contract.pdf", &data);
    // One byte flipped on the first holder's disk: same size, different content.
    let path = bad.path_of(&id);
    let mut damaged = data.clone();
    damaged[123_456] ^= 0xFF;
    std::fs::write(&path, &damaged).unwrap();

    let r = p.get(&bad, id, "contract.pdf", data.len()).await;
    assert!(matches!(r, Err(FilesError::Mismatch)), "{r:?}");
    assert!(r.unwrap_err().try_elsewhere());
    assert_eq!(p.blobs.part_len(&id), 0, "the damaged download is not kept");
    assert!(p.blobs.find(&id).is_none());

    let got = p.get(&good, id, "contract.pdf", data.len()).await.unwrap();
    assert_eq!(read(&got), data);
}

#[tokio::test]
async fn refusals_and_wrong_sizes_do_not_produce_a_file() {
    let h = Holder::start().await;
    let p = Puller::new(&[&h]);
    h.oracle.0.lock().unwrap().insert(p.key.device_id());
    let data = bytes(10_000, 1);
    let id = h.add("secret.txt", &data);

    // The authority says no (not a member of the conversation).
    h.authority.forbidden.lock().unwrap().insert(id);
    match p.get(&h, id, "secret.txt", data.len()).await {
        Err(FilesError::Refused(r)) => assert_eq!(r, "forbidden"),
        other => panic!("{other:?}"),
    }
    h.authority.forbidden.lock().unwrap().clear();
    // Knowing a hash the holder does not have.
    let unknown = ContentHash::digest(b"something else");
    match p.get(&h, unknown, "x", 5).await {
        Err(FilesError::Refused(r)) => assert_eq!(r, "not_found"),
        other => panic!("{other:?}"),
    }
    // The message said another size than the holder has.
    assert!(matches!(
        p.get(&h, id, "secret.txt", data.len() + 1).await,
        Err(FilesError::Refused(_))
    ));
    assert!(p.blobs.find(&id).is_none());
    assert_eq!(
        read(&p.get(&h, id, "secret.txt", data.len()).await.unwrap()),
        data
    );
}

#[tokio::test]
async fn untrusted_devices_and_impostors_get_nothing() {
    let h = Holder::start().await;
    let data = bytes(10_000, 2);
    let id = h.add("payroll.csv", &data);

    // A device the holder does not trust (TLS lets it in here, as on an
    // administrator device with enrollment open; the file server refuses it).
    let stranger = Puller::new(&[&h]);
    let r = stranger.get(&h, id, "payroll.csv", data.len()).await;
    assert!(r.is_err(), "{r:?}");
    assert!(stranger.blobs.find(&id).is_none());
    assert!(
        h.authority.offsets.lock().unwrap().is_empty(),
        "never reached the authority"
    );

    // A trusted device answering at an address where another one was expected.
    let other = Holder::start().await;
    let p = Puller::new(&[&h, &other]);
    h.oracle.0.lock().unwrap().insert(p.key.device_id());
    let mut req = p.request(&h, id, "payroll.csv", data.len());
    req.expect_device = other.key.device_id();
    assert!(matches!(
        fetch(&p.tls, &p.blobs, &req, |_, _| {}).await,
        Err(FilesError::WrongPeer)
    ));
}

/// Measures what the transfer code itself allows, with the network taken out
/// (loopback). Not part of the normal run:
/// `cargo test --release -p qtonz-files --test transfer -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn throughput_on_loopback() {
    let h = Holder::start().await;
    let p = Puller::new(&[&h]);
    h.oracle.0.lock().unwrap().insert(p.key.device_id());
    let size = 1024 * 1024 * 1024usize; // 1 GiB
    let data = bytes(size, 11);
    let id = h.add("one-gigabyte.bin", &data);
    let started = std::time::Instant::now();
    let mut received_at = started;
    let path = fetch(
        &p.tls,
        &p.blobs,
        &p.request(&h, id, "one-gigabyte.bin", size),
        |done, total| {
            if done == total {
                received_at = std::time::Instant::now();
            }
        },
    )
    .await
    .unwrap();
    let total = started.elapsed().as_secs_f64();
    let wire = received_at.duration_since(started).as_secs_f64();
    let mb = size as f64 / (1024.0 * 1024.0);
    println!(
        "1 GiB: transfer {:.1} s = {:.0} MB/s ({:.1} Gbit/s); with final checksum {:.1} s",
        wire,
        mb / wire,
        mb * 8.0 / 1000.0 / wire,
        total
    );
    assert_eq!(std::fs::metadata(&path).unwrap().len(), size as u64);
}

/// Spec scenario 14: four transfers at the same time.
#[tokio::test]
async fn four_simultaneous_transfers() {
    let h = Holder::start().await;
    let p = Puller::new(&[&h]);
    h.oracle.0.lock().unwrap().insert(p.key.device_id());
    let files: Vec<(ContentHash, Vec<u8>, String)> = (0..4u8)
        .map(|i| {
            let data = bytes(1_500_000 + i as usize * 100_000, 40 + i);
            let name = format!("file-{i}.bin");
            (h.add(&name, &data), data, name)
        })
        .collect();
    let jobs = files
        .iter()
        .map(|(id, data, name)| p.get(&h, *id, name, data.len()));
    let results = futures_util::future::join_all(jobs).await;
    for ((_, data, _), r) in files.iter().zip(results) {
        assert_eq!(&read(&r.unwrap()), data);
    }
    // More than the per-device limit at once still completes (they queue).
    let more: Vec<(ContentHash, Vec<u8>, String)> = (0..7u8)
        .map(|i| {
            let data = bytes(200_000, 90 + i);
            let name = format!("more-{i}.bin");
            (h.add(&name, &data), data, name)
        })
        .collect();
    let results =
        futures_util::future::join_all(more.iter().map(|(id, d, n)| p.get(&h, *id, n, d.len())))
            .await;
    assert!(results.iter().all(|r| r.is_ok()));
}
