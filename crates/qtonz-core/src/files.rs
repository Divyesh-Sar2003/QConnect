//! Attachments: sending a file with a message, fetching one from a device that has
//! it, and opening it safely (`docs/02` §9, `docs/05` §9).
//!
//! A message carries the file's SHA-256, name, size and, for images, a small preview.
//! The bytes are fetched over the file port from the sender's device or, if that
//! fails, from any other connected member that has them. Whatever arrives is checked
//! against the hash in the message before it counts as received.

use crate::api::messaging::TransferView;
use crate::app::AppCore;
use crate::bus::CoreEvent;
use crate::trust::{TrustStatus, TrustTable};
use anyhow::{anyhow, bail};
use qtonz_files::safe::{is_executable_content, is_executable_name, mime_from_name, sniff_mime};
use qtonz_files::{fetch, BlobStore, FetchRequest, FileAuthority, FilesError, Served};
use qtonz_proto::cbor;
use qtonz_proto::events::{AttachmentMeta, EventKind, MessageCreated};
use qtonz_proto::file::FileRequest;
use qtonz_proto::{ContentHash, ConversationId, DeviceId, EventId};
use qtonz_store::repo::{attachments, conversations};
use qtonz_store::Store;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// Downloads running at once on this device; more wait their turn.
pub const MAX_DOWNLOADS: usize = 4;
/// Longest edge of the preview embedded in a message.
const THUMB_EDGE: u32 = 320;
const THUMB_MAX_BYTES: usize = 32 * 1024;
/// Images larger than this are not decoded for a preview.
const THUMB_MAX_PIXELS: u64 = 50_000_000;
const PROGRESS_EVERY: Duration = Duration::from_millis(150);

/// A file copied into the attachment store, ready to be named by a message.
pub(crate) struct ImportedFile {
    pub meta: AttachmentMeta,
    /// Where this device keeps it.
    pub stored: String,
    /// Type determined from the content, if recognized.
    pub sniffed: Option<String>,
}

impl ImportedFile {
    /// Opening it would run a program: by its name, or by what its content is.
    pub fn is_program(&self) -> bool {
        is_executable_name(&self.meta.name)
            || self.sniffed.as_deref().is_some_and(is_executable_content)
    }
}

/// One download in progress.
#[derive(Clone)]
pub(crate) struct Transfer {
    pub view: TransferView,
    pub cancel: CancellationToken,
    pub last_emit: Instant,
    /// Start of the current speed sample and the bytes done at that moment.
    pub mark_at: Instant,
    pub mark_bytes: u64,
}

/// Answers the file server's question "may this device have this file?" from the
/// trust table and the database.
pub(crate) struct CoreAuthority {
    pub store: Arc<Store>,
    pub trust: Arc<TrustTable>,
}

impl FileAuthority for CoreAuthority {
    fn locate(&self, device: DeviceId, req: &FileRequest) -> Result<Served, String> {
        let entry = self
            .trust
            .get(&device)
            .filter(|e| e.status == TrustStatus::Trusted)
            .ok_or("forbidden")?;
        let employee = entry.employee_id.to_string();
        let (conv, id) = (req.conversation_id, req.attachment_id);
        let found = self
            .store
            .with_conn(|c| {
                // Must be a current member of the conversation whose message names the file.
                if !conversations::is_member(c, &conv, &employee)? {
                    return Ok(Err("forbidden"));
                }
                Ok(attachments::servable(c, &conv, &id)?.ok_or("not_found"))
            })
            .map_err(|e| e.to_string())??;
        let (name, size, mime, path) = found;
        let path = PathBuf::from(path);
        match std::fs::metadata(&path) {
            Ok(m) if m.is_file() && m.len() == size => Ok(Served {
                path,
                size,
                name,
                mime,
            }),
            // Moved, deleted or changed behind our back.
            _ => Err("not_found".into()),
        }
    }
}

fn hex_id(s: &str) -> anyhow::Result<ContentHash> {
    ContentHash::from_hex(s.trim()).map_err(|_| anyhow!("invalid attachment id"))
}

/// A JPEG preview no larger than [`THUMB_MAX_BYTES`], with the image's dimensions.
/// `None` if the file is not an image this build can decode, or is too large.
fn make_thumb(path: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let (w, h) = reader.into_dimensions().ok()?;
    if u64::from(w) * u64::from(h) > THUMB_MAX_PIXELS {
        return None;
    }
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let mut edge = THUMB_EDGE;
    loop {
        let small = img.thumbnail(edge, edge).to_rgb8();
        for quality in [75u8, 55, 40] {
            let mut out = Vec::new();
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
            if small.write_with_encoder(enc).is_ok() && out.len() <= THUMB_MAX_BYTES {
                return Some((out, w, h));
            }
        }
        edge = edge * 3 / 4;
        if edge < 48 {
            return None;
        }
    }
}

/// Edge of the picture of a group or channel, in pixels.
pub(crate) const AVATAR_EDGE: u32 = 128;

/// The picture of a group or channel from a file the user chose: the middle square
/// of the image, [`AVATAR_EDGE`] pixels wide, as a JPEG of at most
/// [`qtonz_sync::group::MAX_AVATAR_BYTES`]. Transparent parts become white. An error
/// says why the file cannot be used; nothing is taken from a file that is not an
/// image.
pub(crate) fn make_avatar(path: &Path) -> anyhow::Result<Vec<u8>> {
    use image::ImageDecoder;
    const NOT_A_PICTURE: &str =
        "that file is not a picture this application can read (JPEG, PNG, GIF, WebP or BMP)";
    let open = || -> anyhow::Result<image::ImageReader<std::io::BufReader<std::fs::File>>> {
        let mut reader = image::ImageReader::open(path)
            .map_err(|e| anyhow!("cannot read the picture: {e}"))?
            .with_guessed_format()
            .map_err(|e| anyhow!("cannot read the picture: {e}"))?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(512 * 1024 * 1024);
        reader.limits(limits);
        Ok(reader)
    };
    let (w, h) = open()?
        .into_dimensions()
        .map_err(|_| anyhow!(NOT_A_PICTURE))?;
    if w == 0 || h == 0 {
        bail!(NOT_A_PICTURE);
    }
    if u64::from(w) * u64::from(h) > THUMB_MAX_PIXELS {
        bail!("that picture is too large ({w} × {h} pixels)");
    }
    let mut decoder = open()?.into_decoder().map_err(|_| anyhow!(NOT_A_PICTURE))?;
    // A photograph says which way up it is; without this it would lie on its side.
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|_| anyhow!(NOT_A_PICTURE))?;
    img.apply_orientation(orientation);
    let (w, h) = (img.width(), img.height());
    let edge = w.min(h);
    let small = img
        .crop_imm((w - edge) / 2, (h - edge) / 2, edge, edge)
        .resize_exact(
            AVATAR_EDGE,
            AVATAR_EDGE,
            image::imageops::FilterType::Lanczos3,
        )
        .to_rgba8();
    let mut flat = image::RgbImage::new(AVATAR_EDGE, AVATAR_EDGE);
    for (x, y, p) in small.enumerate_pixels() {
        let a = u32::from(p[3]);
        let on_white = |c: u8| ((u32::from(c) * a + 255 * (255 - a)) / 255) as u8;
        flat.put_pixel(
            x,
            y,
            image::Rgb([on_white(p[0]), on_white(p[1]), on_white(p[2])]),
        );
    }
    for quality in [85u8, 75, 65, 55, 45, 35, 25, 15] {
        let mut out = Vec::new();
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
        if flat.write_with_encoder(enc).is_ok() && out.len() <= qtonz_sync::group::MAX_AVATAR_BYTES
        {
            return Ok(out);
        }
    }
    bail!("that picture could not be made small enough")
}

impl AppCore {
    /* ------------------------------------------------------------- sending */

    /// Copy a file into this device's attachment store and describe it for a
    /// message: hash, size, type and, for images, a small preview. The original is
    /// not touched. There is no size limit.
    pub(crate) async fn import_attachment(&self, path: &str) -> anyhow::Result<ImportedFile> {
        let src = PathBuf::from(path);
        let meta = std::fs::metadata(&src).map_err(|e| anyhow!("cannot read {path}: {e}"))?;
        if !meta.is_file() {
            bail!("{path} is not a file");
        }
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| anyhow!("{path} has no file name"))?;
        // Hash, copy, sniff and (for images) make the preview off the async threads.
        let blobs = self.blobs.clone();
        let import_name = name.clone();
        let (id, size, stored, sniffed, thumb) = tokio::task::spawn_blocking(move || {
            let (id, size, stored) = blobs.import(&src, &import_name)?;
            let sniffed = sniff_mime(&stored);
            let thumb = sniffed
                .as_deref()
                .is_some_and(|m| m.starts_with("image/"))
                .then(|| make_thumb(&stored))
                .flatten();
            Ok::<_, FilesError>((id, size, stored, sniffed, thumb))
        })
        .await??;
        let mime = sniffed
            .clone()
            .unwrap_or_else(|| mime_from_name(&name).to_string());
        let (thumb, width, height) = match thumb {
            Some((t, w, h)) => (t, Some(w), Some(h)),
            None => (vec![], None, None),
        };
        Ok(ImportedFile {
            meta: AttachmentMeta {
                id,
                name,
                size,
                mime,
                width,
                height,
                thumb,
            },
            stored: stored.display().to_string(),
            sniffed,
        })
    }

    /// Record that this device holds the files it has just sent.
    pub(crate) async fn mark_sent_files_local(
        &self,
        files: Vec<ImportedFile>,
    ) -> anyhow::Result<()> {
        let now = qtonz_store::now_ms();
        self.store
            .run(move |c| {
                for f in &files {
                    attachments::set_local(c, &f.meta.id, &f.stored, f.sniffed.as_deref(), now)?;
                }
                Ok(())
            })
            .await?;
        Ok(())
    }

    /// Send a file in a conversation, with an optional caption. The file is copied
    /// into this device's attachment store; the original is not touched.
    /// Returns the new message id.
    pub async fn send_file(
        &self,
        conversation_id: &str,
        path: &str,
        caption: &str,
    ) -> anyhow::Result<String> {
        let conv = Self::parse_conv(conversation_id)?;
        let caption = caption.trim().to_string();
        if caption.chars().count() > crate::messaging::MAX_MESSAGE_CHARS {
            bail!("the caption is too long");
        }
        let file = self.import_attachment(path).await?;
        let (id, size) = (file.meta.id, file.meta.size);
        let body = MessageCreated {
            text: caption,
            mentions: vec![],
            reply_to: None,
            attachments: vec![file.meta.clone()],
            forwarded_from: None,
        };
        let message = self
            .author(conv, EventKind::MessageCreated, cbor::encode(&body)?)
            .await?;
        // The sender has the file from the start.
        self.mark_sent_files_local(vec![file]).await?;
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: conv.to_string(),
            new_messages: 0,
        });
        info!(file = %id.short(), size, "file sent");
        Ok(message.to_string())
    }

    /* ---------------------------------------------------------- receiving */

    pub fn transfers(&self) -> Vec<TransferView> {
        let mut list: Vec<TransferView> = self
            .transfers
            .lock()
            .unwrap()
            .values()
            .map(|t| t.view.clone())
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    fn emit_transfers(&self) {
        self.bus.emit(CoreEvent::TransfersChanged(self.transfers()));
    }

    /// Stop a download. What has arrived stays on disk and is used when it is resumed.
    pub fn cancel_transfer(&self, attachment_id: &str) -> anyhow::Result<()> {
        let id = hex_id(attachment_id)?;
        if let Some(t) = self.transfers.lock().unwrap().get(&id) {
            t.cancel.cancel();
        }
        Ok(())
    }

    /// Devices to ask for the file: the one that sent the message first, then any
    /// other connected device of a member. (Only a device that has the file serves it;
    /// the others answer `not_found` at once.)
    async fn holders(&self, conv: ConversationId, sender: DeviceId) -> Vec<(DeviceId, SocketAddr)> {
        let members = self
            .store
            .run(move |c| conversations::members(c, &conv))
            .await
            .unwrap_or_default();
        let ours = self.key.device_id();
        let mut out: Vec<(DeviceId, SocketAddr)> = self
            .peers
            .connected()
            .await
            .into_iter()
            .filter(|c| {
                c.device_id() != ours
                    && c.info.listen_ports.file != 0
                    && members.iter().any(|m| m == c.info.employee_id.as_str())
            })
            .map(|c| {
                (
                    c.device_id(),
                    SocketAddr::new(c.remote.ip(), c.info.listen_ports.file),
                )
            })
            .collect();
        out.sort_by_key(|(d, _)| *d != sender);
        out
    }

    /// Fetch an attachment in the background. Returns once the download is queued;
    /// progress and the result arrive as events.
    pub async fn download_attachment(
        self: &Arc<Self>,
        message_id: &str,
        attachment_id: &str,
    ) -> anyhow::Result<()> {
        let message = EventId::parse(message_id).map_err(|_| anyhow!("invalid message id"))?;
        let id = hex_id(attachment_id)?;
        let row = self
            .store
            .run(move |c| {
                let row = attachments::get(c, &id, &message)?;
                let sender: Option<DeviceId> = c
                    .query_row(
                        "SELECT sender_device FROM messages WHERE message_id = ?1 AND deleted_ms IS NULL",
                        [&message],
                        |r| r.get(0),
                    )
                    .ok();
                Ok(row.zip(sender))
            })
            .await?;
        let Some((row, sender)) = row else {
            bail!("this file is no longer part of the conversation");
        };
        if row.state == attachments::LOCAL {
            return Ok(());
        }
        if self.holders(row.conversation_id, sender).await.is_empty() {
            bail!("nobody who has this file is reachable right now");
        }
        let cancel = CancellationToken::new();
        {
            let mut map = self.transfers.lock().unwrap();
            if map.contains_key(&id) {
                return Ok(()); // already on its way
            }
            map.insert(
                id,
                Transfer {
                    view: TransferView {
                        attachment_id: id.to_hex(),
                        message_id: message.to_string(),
                        conversation_id: row.conversation_id.to_string(),
                        name: row.name.clone(),
                        total_bytes: row.size,
                        done_bytes: self.blobs.part_len(&id),
                        state: "queued".into(),
                        bytes_per_sec: 0,
                    },
                    cancel: cancel.clone(),
                    last_emit: Instant::now(),
                    mark_at: Instant::now(),
                    mark_bytes: self.blobs.part_len(&id),
                },
            );
        }
        self.store
            .run(move |c| attachments::set_state(c, &id, attachments::DOWNLOADING))
            .await?;
        self.attachment_changed(row.conversation_id);
        self.emit_transfers();

        let core = self.clone();
        tokio::spawn(async move {
            let conv = row.conversation_id;
            let outcome = core.run_download(&row, sender, cancel).await;
            core.transfers.lock().unwrap().remove(&id);
            let now = qtonz_store::now_ms();
            let result = match outcome {
                Ok(path) => {
                    let sniff_path = path.clone();
                    let sniffed = tokio::task::spawn_blocking(move || sniff_mime(&sniff_path))
                        .await
                        .ok()
                        .flatten();
                    let stored = path.display().to_string();
                    info!(file = %id.short(), "file received and verified");
                    core.store
                        .run(move |c| {
                            attachments::set_local(c, &id, &stored, sniffed.as_deref(), now)
                        })
                        .await
                }
                Err(FilesError::Cancelled) => {
                    core.store
                        .run(move |c| attachments::set_state(c, &id, attachments::REMOTE))
                        .await
                }
                Err(e) => {
                    warn!(file = %id.short(), "download failed: {e}");
                    core.store
                        .run(move |c| attachments::set_state(c, &id, attachments::FAILED))
                        .await
                }
            };
            if let Err(e) = result {
                warn!("could not record the download result: {e}");
            }
            core.attachment_changed(conv);
            core.emit_transfers();
            let status = core.network_status().await;
            core.bus.emit(CoreEvent::NetworkStatus(status));
        });
        Ok(())
    }

    async fn run_download(
        self: &Arc<Self>,
        row: &attachments::AttachmentRow,
        sender: DeviceId,
        cancel: CancellationToken,
    ) -> Result<PathBuf, FilesError> {
        let id = row.attachment_id;
        // At most MAX_DOWNLOADS at once; the rest wait here as "queued".
        let _slot = tokio::select! {
            _ = cancel.cancelled() => return Err(FilesError::Cancelled),
            s = self.download_slots.clone().acquire_owned() => s.map_err(|e| FilesError::Invalid(e.to_string()))?,
        };
        let mut last =
            FilesError::Invalid("nobody who has this file is reachable right now".into());
        for (device, addr) in self.holders(row.conversation_id, sender).await {
            let req = FetchRequest {
                addr,
                expect_device: device,
                attachment_id: id,
                conversation_id: row.conversation_id,
                name: row.name.clone(),
                expected_size: row.size,
                cancel: cancel.clone(),
            };
            let core = self.clone();
            let result = fetch(&self.file_tls, &self.blobs, &req, |done, _total| {
                let emit = {
                    let mut map = core.transfers.lock().unwrap();
                    match map.get_mut(&id) {
                        Some(t) => {
                            t.view.done_bytes = done;
                            t.view.state = "active".into();
                            // Measured rate over the last half second or more.
                            let dt = t.mark_at.elapsed();
                            if dt >= Duration::from_millis(500) {
                                t.view.bytes_per_sec = (done.saturating_sub(t.mark_bytes) as f64
                                    / dt.as_secs_f64())
                                    as u64;
                                t.mark_at = Instant::now();
                                t.mark_bytes = done;
                            }
                            let due = t.last_emit.elapsed() >= PROGRESS_EVERY || done == row.size;
                            if due {
                                t.last_emit = Instant::now();
                            }
                            due
                        }
                        None => false,
                    }
                };
                if emit {
                    core.emit_transfers();
                }
            })
            .await;
            match result {
                Ok(path) => return Ok(path),
                Err(e) if e.try_elsewhere() => {
                    debug!(file = %id.short(), holder = %device.short(), "holder could not provide the file: {e}");
                    last = e;
                }
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    fn attachment_changed(&self, conv: ConversationId) {
        self.bus.emit(CoreEvent::MessagesChanged {
            conversation_id: conv.to_string(),
            new_messages: 0,
        });
    }

    /// Fetch what the policy allows without asking: images up to the configured size.
    /// Never anything that could run.
    pub(crate) async fn auto_download(self: &Arc<Self>, conv: ConversationId) {
        let limit = u64::from(self.current_policy().await.auto_download_mb) * 1024 * 1024;
        if limit == 0 {
            return;
        }
        let me = self
            .employee_id()
            .map(|e| e.to_string())
            .unwrap_or_default();
        let rows = self
            .store
            .run(move |c| {
                let rows = attachments::for_conversation(c, &conv, 50)?;
                // Not our own messages: the sender already has the file.
                let mut out = Vec::new();
                for r in rows {
                    let mine: bool = c
                        .query_row(
                            "SELECT sender_employee = ?2 FROM messages WHERE message_id = ?1",
                            (&r.message_id, &me),
                            |x| x.get(0),
                        )
                        .unwrap_or(true);
                    if !mine {
                        out.push(r);
                    }
                }
                Ok(out)
            })
            .await
            .unwrap_or_default();
        for r in rows {
            if r.state == attachments::REMOTE
                && r.mime.starts_with("image/")
                && r.size <= limit
                && !is_executable_name(&r.name)
            {
                if let Err(e) = self
                    .download_attachment(&r.message_id.to_string(), &r.attachment_id.to_hex())
                    .await
                {
                    debug!(file = %r.attachment_id.short(), "automatic download not started: {e}");
                }
            }
        }
    }

    pub(crate) fn spawn_auto_download(
        self: &Arc<Self>,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<ConversationId>,
    ) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(conv) = rx.recv().await {
                let Some(core) = weak.upgrade() else { break };
                core.auto_download(conv).await;
            }
        });
    }

    /// Every file in a conversation, newest message first.
    pub async fn conversation_files(
        &self,
        conversation_id: &str,
    ) -> anyhow::Result<Vec<attachments::AttachmentRow>> {
        let conv = Self::parse_conv(conversation_id)?;
        Ok(self
            .store
            .run(move |c| attachments::for_conversation(c, &conv, 500))
            .await?)
    }

    /* ----------------------------------------------------------- opening */

    async fn local_attachment(
        &self,
        message_id: &str,
        attachment_id: &str,
    ) -> anyhow::Result<(attachments::AttachmentRow, PathBuf)> {
        let message = EventId::parse(message_id).map_err(|_| anyhow!("invalid message id"))?;
        let id = hex_id(attachment_id)?;
        let row = self
            .store
            .run(move |c| attachments::get(c, &id, &message))
            .await?
            .ok_or_else(|| anyhow!("this file is no longer part of the conversation"))?;
        let path = row
            .local_path
            .clone()
            .filter(|_| row.state == attachments::LOCAL)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow!("this file has not been downloaded yet"))?;
        if !path.is_file() {
            // Deleted or moved outside the app: offer it for download again.
            self.store
                .run(move |c| attachments::forget_local(c, &id))
                .await?;
            self.attachment_changed(row.conversation_id);
            bail!("the file is no longer on this computer; download it again");
        }
        Ok((row, path))
    }

    /// Whether opening this attachment would run a program: by its name as sent, or
    /// by what its content turned out to be.
    pub fn is_executable(row: &attachments::AttachmentRow) -> bool {
        is_executable_name(&row.name)
            || row
                .mime_sniffed
                .as_deref()
                .is_some_and(is_executable_content)
    }

    /// Open a downloaded file with the operating system's default application.
    /// Programs and scripts are never opened this way.
    pub async fn open_attachment(
        &self,
        message_id: &str,
        attachment_id: &str,
    ) -> anyhow::Result<()> {
        let (row, path) = self.local_attachment(message_id, attachment_id).await?;
        if Self::is_executable(&row) {
            bail!("\"{}\" is a program or script and is not opened from here. Use \"Show in folder\" if you trust its sender.", row.name);
        }
        crate::platform::open_path(&path)?;
        Ok(())
    }

    /// Show a downloaded file in the file manager.
    pub async fn reveal_attachment(
        &self,
        message_id: &str,
        attachment_id: &str,
    ) -> anyhow::Result<()> {
        let (_, path) = self.local_attachment(message_id, attachment_id).await?;
        crate::platform::reveal_path(&path)?;
        Ok(())
    }
}

/// Where attachments are kept for a data directory.
pub(crate) fn blob_store(paths: &crate::paths::AppPaths) -> BlobStore {
    BlobStore::new(paths.attachments_dir.clone())
}
