//! Attachments: sending a file with a message, fetching one from a device that has
//! it, and opening it safely (`docs/02` §9, `docs/05` §9).
//!
//! A message carries the file's SHA-256, name, size and, for images, a small preview.
//! Nothing of the content is fetched until the recipient accepts the file
//! (`docs/11` §6), and a file is one request per message that names it: the state,
//! the running transfer and the answer to the sender belong to (file, message)
//! (`docs/11` §8). Then the bytes come over the file port from the sender's device
//! or, if that fails, from any other connected member that has them. Whatever
//! arrives is checked against the hash in the message before it counts as received;
//! only then is the user's own copy placed in Received Files ([`crate::received`]),
//! and the sender is told with a signed `FileResponse` event.

use crate::api::messaging::{NotificationContent, ReceivedDirInfo, ReceivedFileView, TransferView};
use crate::app::AppCore;
use crate::bus::CoreEvent;
use crate::trust::{TrustStatus, TrustTable};
use anyhow::{anyhow, bail};
use qtonz_files::safe::{is_executable_content, is_executable_name, mime_from_name, sniff_mime};
use qtonz_files::{fetch, BlobStore, FetchRequest, FileAuthority, FilesError, Served};
use qtonz_proto::cbor;
use qtonz_proto::events::{
    AttachmentMeta, EventKind, FileResponse, FileResponseStatus, MessageCreated,
};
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
    /// How the user asked for it to stop, if they did.
    pub intent: StopIntent,
}

/// Why a running transfer is being stopped. Pausing keeps what has arrived;
/// cancelling discards it; with neither, the application itself is closing and the
/// transfer counts as interrupted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum StopIntent {
    #[default]
    None,
    Pause,
    Cancel,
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
                // And the file must be here *through that conversation*: sent in
                // it by this employee, or accepted and fetched in it. A message
                // there that only names the hash of a file this device holds from
                // elsewhere gives nobody the file (`attachments::servable`).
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

    /// Record that this device holds the files it has just sent in `message`.
    pub(crate) async fn mark_sent_files_local(
        &self,
        message: EventId,
        files: Vec<ImportedFile>,
    ) -> anyhow::Result<()> {
        let now = qtonz_store::now_ms();
        self.store
            .run(move |c| {
                for f in &files {
                    attachments::set_local(
                        c,
                        &f.meta.id,
                        &message,
                        &f.stored,
                        f.sniffed.as_deref(),
                        now,
                    )?;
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
        self.mark_sent_files_local(message, vec![file]).await?;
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

    /// Pause a transfer that is running or waiting for a slot. What has arrived
    /// stays on disk; accepting the file again continues from there.
    pub fn pause_transfer(&self, attachment_id: &str) -> anyhow::Result<()> {
        let id = hex_id(attachment_id)?;
        // At most one transfer of a file runs at a time, whichever message it was
        // accepted through.
        let mut map = self.transfers.lock().unwrap();
        match map.iter_mut().find(|(k, _)| k.0 == id).map(|(_, t)| t) {
            Some(t) => {
                t.intent = StopIntent::Pause;
                t.cancel.cancel();
                Ok(())
            }
            None => bail!("this file is not being transferred right now"),
        }
    }

    /// Cancel a transfer: stop it if it is running and discard what has arrived.
    /// The file can be accepted again, from the beginning. `message_id` names the
    /// message for a transfer that is not running (paused, interrupted, failed).
    pub async fn cancel_transfer(
        &self,
        attachment_id: &str,
        message_id: Option<&str>,
    ) -> anyhow::Result<()> {
        let id = hex_id(attachment_id)?;
        let message = match message_id {
            Some(m) => Some(EventId::parse(m).map_err(|_| anyhow!("invalid message id"))?),
            None => None,
        };
        {
            // The running transfer of this file, if it is the one meant: the
            // request of that message, or whichever runs when none is named.
            let mut map = self.transfers.lock().unwrap();
            if let Some(t) = map
                .iter_mut()
                .find(|(k, _)| k.0 == id && message.is_none_or(|m| k.1 == m))
                .map(|(_, t)| t)
            {
                // The task that runs it discards the partial file and tells the
                // sender.
                t.intent = StopIntent::Cancel;
                t.cancel.cancel();
                return Ok(());
            }
        }
        let Some(message) = message else {
            return Ok(());
        };
        let row = self
            .store
            .run(move |c| attachments::get(c, &id, &message))
            .await?
            .ok_or_else(|| anyhow!("this file is no longer part of the conversation"))?;
        if !matches!(
            row.state.as_str(),
            attachments::PAUSED
                | attachments::INTERRUPTED
                | attachments::FAILED
                | attachments::DOWNLOADING
        ) {
            return Ok(());
        }
        self.discard_part_of(id, message).await;
        self.store
            .run(move |c| attachments::stop(c, &id, &message, attachments::CANCELLED, None, 0))
            .await?;
        self.respond(&row, FileResponseStatus::Cancelled).await;
        self.attachment_changed(row.conversation_id);
        Ok(())
    }

    /// Decline a file on this device: nothing is fetched, a partial file is
    /// discarded and the sender is told. The sender still holds the file, so it can
    /// be accepted later all the same.
    pub async fn decline_attachment(
        &self,
        message_id: &str,
        attachment_id: &str,
    ) -> anyhow::Result<()> {
        let message = EventId::parse(message_id).map_err(|_| anyhow!("invalid message id"))?;
        let id = hex_id(attachment_id)?;
        let row = self
            .store
            .run(move |c| attachments::get(c, &id, &message))
            .await?
            .ok_or_else(|| anyhow!("this file is no longer part of the conversation"))?;
        if row.state == attachments::LOCAL {
            bail!("this file is already on this computer");
        }
        if self.transfers.lock().unwrap().contains_key(&(id, message)) {
            bail!("this file is being transferred; cancel the transfer instead");
        }
        self.discard_part_of(id, message).await;
        self.store
            .run(move |c| attachments::stop(c, &id, &message, attachments::DECLINED, None, 0))
            .await?;
        self.respond(&row, FileResponseStatus::Declined).await;
        self.attachment_changed(row.conversation_id);
        Ok(())
    }

    /// Discard what has arrived of a file for the request of `message`, unless
    /// another request for the same file still needs it (one that is paused,
    /// interrupted or under way): the partial file is kept per file.
    async fn discard_part_of(&self, id: ContentHash, message: EventId) {
        if self.transfers.lock().unwrap().keys().any(|k| k.0 == id) {
            return;
        }
        let wanted = self
            .store
            .run(move |c| attachments::part_wanted_elsewhere(c, &id, &message))
            .await
            .unwrap_or(true);
        if !wanted {
            self.blobs.discard_part(&id);
        }
    }

    /// The user accepted a file whose bytes are already on this device (received
    /// in another conversation, or sent from here): the request is complete at
    /// once, from those bytes, with nobody asked for anything. The user gets
    /// their copy and the sender is told, as for any received file. What it does
    /// not do is make this device give the file out in that conversation
    /// (`attachments::accept_held`): nobody there has shown that they hold it.
    /// Returns false when the bytes are not here after all.
    async fn accept_held(&self, row: &attachments::AttachmentRow) -> anyhow::Result<bool> {
        let (id, message, size) = (row.attachment_id, row.message_id, row.size);
        let Some((path, sniffed)) = self.store.run(move |c| attachments::held(c, &id)).await?
        else {
            return Ok(false);
        };
        let stored = PathBuf::from(&path);
        // Moved, deleted or changed behind our back: not here.
        if !std::fs::metadata(&stored).is_ok_and(|m| m.is_file() && m.len() == size) {
            return Ok(false);
        }
        let done = self
            .store
            .run(move |c| attachments::accept_held(c, &id, &message, &path, sniffed.as_deref()))
            .await?;
        if !done {
            return Ok(true);
        }
        info!(file = %id.short(), "file accepted; it was already on this computer");
        self.place_received(row, &stored).await;
        self.respond(row, FileResponseStatus::Completed).await;
        self.attachment_changed(row.conversation_id);
        Ok(true)
    }

    /// Tell the sender (and the other members) what this employee answered about a
    /// file: a signed event in the conversation, so that a sender who is away learns
    /// it later. Nothing is written where there is nobody to tell (one's own
    /// message, Notes to Self) or where answers are not kept (a broadcast), nor the
    /// same answer twice.
    pub(crate) async fn respond(
        &self,
        row: &attachments::AttachmentRow,
        status: FileResponseStatus,
    ) {
        let Some(me) = self.employee_id().map(|e| e.to_string()) else {
            return;
        };
        let (conv, message, id) = (row.conversation_id, row.message_id, row.attachment_id);
        let wanted = self
            .store
            .run(move |c| {
                let kind = qtonz_store::repo::groups::kind(c, &conv)?.unwrap_or_default();
                if kind == conversations::KIND_NOTES || qtonz_store::repo::broadcasts::is_kind(&kind)
                {
                    return Ok(false);
                }
                let sender: Option<String> = c
                    .query_row(
                        "SELECT sender_employee FROM messages WHERE message_id = ?1 AND deleted_ms IS NULL",
                        [&message],
                        |r| r.get(0),
                    )
                    .ok();
                if sender.is_none() || sender.as_deref() == Some(me.as_str()) {
                    return Ok(false);
                }
                Ok(attachments::response_of(c, &id, &message, &me)?.as_deref()
                    != Some(status.as_str()))
            })
            .await
            .unwrap_or(false);
        if !wanted {
            return;
        }
        let body = FileResponse {
            message_id: message,
            attachment_id: id,
            status,
        };
        let sent = match cbor::encode(&body) {
            Ok(b) => self.author(conv, EventKind::FileResponse, b).await,
            Err(e) => Err(e.into()),
        };
        if let Err(e) = sent {
            // No longer a member, or the message is gone: there is nobody to tell.
            debug!(file = %id.short(), "the sender was not told ({}): {e}", status.as_str());
        }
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

    /// Accept a file and fetch it in the background; also how a paused or
    /// interrupted transfer is continued and a failed one tried again. Nothing of a
    /// file's content is fetched before this is called for it (`docs/11` §6).
    /// Returns once the transfer is queued; progress and the result arrive as events.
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
        let key = (id, message);
        {
            let map = self.transfers.lock().unwrap();
            if map.contains_key(&key) {
                return Ok(()); // already on its way
            }
            // The partial file is kept per file: one transfer of it at a time.
            if map.keys().any(|k| k.0 == id) {
                bail!("this file is already being received through another message; accept it here when that has finished");
            }
        }
        // The same bytes are on this computer already: nothing to fetch.
        if self.accept_held(&row).await? {
            return Ok(());
        }
        if self.holders(row.conversation_id, sender).await.is_empty() {
            bail!("nobody who has this file is reachable right now");
        }
        // A transfer that was paused or interrupted was accepted before: the sender
        // knows. Anything else is news to them.
        let newly_accepted = !matches!(
            row.state.as_str(),
            attachments::PAUSED | attachments::INTERRUPTED | attachments::DOWNLOADING
        );
        let cancel = CancellationToken::new();
        {
            let mut map = self.transfers.lock().unwrap();
            if map.keys().any(|k| k.0 == id) {
                return Ok(());
            }
            map.insert(
                key,
                Transfer {
                    view: TransferView {
                        attachment_id: id.to_hex(),
                        message_id: message.to_string(),
                        conversation_id: row.conversation_id.to_string(),
                        name: row.name.clone(),
                        total_bytes: row.size,
                        done_bytes: self.blobs.part_len(&id).min(row.size),
                        state: "queued".into(),
                        bytes_per_sec: 0,
                    },
                    cancel: cancel.clone(),
                    last_emit: Instant::now(),
                    mark_at: Instant::now(),
                    mark_bytes: self.blobs.part_len(&id),
                    intent: StopIntent::None,
                },
            );
        }
        self.store
            .run(move |c| attachments::stop(c, &id, &message, attachments::DOWNLOADING, None, 0))
            .await?;
        self.attachment_changed(row.conversation_id);
        self.emit_transfers();
        if newly_accepted {
            self.respond(&row, FileResponseStatus::Accepted).await;
        }

        let core = self.clone();
        tokio::spawn(async move {
            let conv = row.conversation_id;
            let outcome = core.run_download(&row, sender, cancel).await;
            let intent = core
                .transfers
                .lock()
                .unwrap()
                .remove(&key)
                .map(|t| t.intent)
                .unwrap_or_default();
            let now = qtonz_store::now_ms();
            match outcome {
                Ok((path, fetched)) => {
                    let sniff_path = path.clone();
                    let sniffed = tokio::task::spawn_blocking(move || sniff_mime(&sniff_path))
                        .await
                        .ok()
                        .flatten();
                    let stored = path.display().to_string();
                    info!(file = %id.short(), fetched, "file received and verified");
                    let recorded = core
                        .store
                        .run(move |c| {
                            if fetched {
                                attachments::set_local(
                                    c,
                                    &id,
                                    &message,
                                    &stored,
                                    sniffed.as_deref(),
                                    now,
                                )
                            } else {
                                // The bytes turned up on this computer by another
                                // way while this request waited its turn: here,
                                // but not fetched through this conversation.
                                attachments::accept_held(
                                    c,
                                    &id,
                                    &message,
                                    &stored,
                                    sniffed.as_deref(),
                                )
                                .map(|_| ())
                            }
                        })
                        .await;
                    if let Err(e) = recorded {
                        warn!("could not record the download result: {e}");
                    }
                    // Only now, verified and recorded: the user's own copy. Its
                    // failure is noted and does not undo the transfer.
                    core.place_received(&row, &path).await;
                    core.respond(&row, FileResponseStatus::Completed).await;
                    core.file_notice(
                        &row,
                        format!("Received {}", row.name),
                        format!("file-received:{}:{}", row.message_id, id.to_hex()),
                    )
                    .await;
                }
                Err(FilesError::Cancelled) => {
                    let (state, error, tell) = match intent {
                        StopIntent::Pause => (attachments::PAUSED, None, None),
                        StopIntent::Cancel => {
                            core.discard_part_of(id, message).await;
                            (
                                attachments::CANCELLED,
                                None,
                                Some(FileResponseStatus::Cancelled),
                            )
                        }
                        // Nobody asked for it: the application is closing.
                        StopIntent::None => (
                            attachments::INTERRUPTED,
                            Some("The application was closed during the transfer".to_string()),
                            None,
                        ),
                    };
                    // A cancelled request keeps nothing, even where the partial
                    // file stays for another request of the same file.
                    let partial = if state == attachments::CANCELLED {
                        0
                    } else {
                        core.blobs.part_len(&id)
                    };
                    let recorded = core
                        .store
                        .run(move |c| {
                            attachments::stop(c, &id, &message, state, error.as_deref(), partial)
                        })
                        .await;
                    if let Err(e) = recorded {
                        warn!("could not record the stopped transfer: {e}");
                    }
                    if let Some(status) = tell {
                        core.respond(&row, status).await;
                    }
                }
                Err(e) => {
                    let partial = core.blobs.part_len(&id);
                    let state = state_after(&e, partial);
                    warn!(file = %id.short(), state, "download did not finish: {e}");
                    let reason = e.to_string();
                    let recorded = core
                        .store
                        .run(move |c| {
                            attachments::stop(c, &id, &message, state, Some(&reason), partial)
                        })
                        .await;
                    if let Err(e) = recorded {
                        warn!("could not record the download result: {e}");
                    }
                    // An interrupted transfer is still an accepted one: only a
                    // failure is news for the sender.
                    if state == attachments::FAILED {
                        core.respond(&row, FileResponseStatus::Failed).await;
                    }
                    core.file_notice(
                        &row,
                        if state == attachments::FAILED {
                            format!("Could not receive {}", row.name)
                        } else {
                            format!("Receiving {} was interrupted", row.name)
                        },
                        // A new attempt that fails is news again.
                        format!("file-failed:{}:{}:{now}", row.message_id, id.to_hex()),
                    )
                    .await;
                }
            };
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
    ) -> Result<(PathBuf, bool), FilesError> {
        let id = row.attachment_id;
        let key = (id, row.message_id);
        // At most MAX_DOWNLOADS at once; the rest wait here as "queued".
        let _slot = tokio::select! {
            _ = cancel.cancelled() => return Err(FilesError::Cancelled),
            s = self.download_slots.clone().acquire_owned() => s.map_err(|e| FilesError::Invalid(e.to_string()))?,
        };
        let mut last =
            FilesError::Invalid("nobody who has this file is reachable right now".into());
        for (device, addr) in self.holders(row.conversation_id, sender).await {
            // `fetch` answers at once with a file that is already in the store.
            // That is not a file a member of this conversation gave us.
            if let Some(have) = self.blobs.find(&id) {
                return Ok((have, false));
            }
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
                #[cfg(test)]
                {
                    let ms = core
                        .test_chunk_delay_ms
                        .load(std::sync::atomic::Ordering::Relaxed);
                    if ms > 0 {
                        std::thread::sleep(Duration::from_millis(ms));
                    }
                }
                let emit = {
                    let mut map = core.transfers.lock().unwrap();
                    match map.get_mut(&key) {
                        Some(t) => {
                            t.view.done_bytes = done;
                            t.view.state = "active".into();
                            // Measured over the last half second or more, then
                            // smoothed: the time remaining is worked out from it.
                            let dt = t.mark_at.elapsed();
                            if dt >= Duration::from_millis(500) {
                                let sample =
                                    done.saturating_sub(t.mark_bytes) as f64 / dt.as_secs_f64();
                                t.view.bytes_per_sec = smoothed_speed(t.view.bytes_per_sec, sample);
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
                Ok(path) => return Ok((path, true)),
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

    /// Accept without asking what the user has allowed: pictures, when they
    /// switched that on for this device, up to the size the organization's policy
    /// sets. Never anything that could run. Off by default.
    pub(crate) async fn auto_download(self: &Arc<Self>, conv: ConversationId) {
        if !self.config.read().await.ui.auto_accept_images {
            return;
        }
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
            // Only a request nobody has answered yet: not one the user declined or
            // cancelled, and not one that failed.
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

    /* ----------------------------------------------------- received files */

    /// Where received files are placed now: the folder the user chose, or
    /// `Received Files` in the operating system's Documents folder.
    pub async fn received_dir(&self) -> ReceivedDirInfo {
        let chosen = self.config.read().await.ui.download_dir.trim().to_string();
        let default_path = self.paths.received_dir.clone();
        let custom = !chosen.is_empty() && Path::new(&chosen).is_absolute();
        ReceivedDirInfo {
            path: if custom {
                chosen
            } else {
                default_path.display().to_string()
            },
            default_path: default_path.display().to_string(),
            custom,
        }
    }

    /// The folder of a conversation inside Received Files: the other person of a
    /// direct conversation, the name of a group or channel, "Notes to Self".
    async fn received_folder(&self, conv: ConversationId) -> String {
        let me = self
            .employee_id()
            .map(|e| e.to_string())
            .unwrap_or_default();
        self.store
            .run(move |c| {
                let kind = qtonz_store::repo::groups::kind(c, &conv)?.unwrap_or_default();
                if kind == conversations::KIND_NOTES {
                    return Ok(conversations::NOTES_TITLE.to_string());
                }
                if qtonz_store::repo::broadcasts::is_kind(&kind) {
                    return Ok("Broadcasts".to_string());
                }
                if kind == "dm" {
                    let other = conversations::members(c, &conv)?
                        .into_iter()
                        .find(|m| *m != me);
                    let name = other.and_then(|o| {
                        qtonz_store::repo::directory::list_users(c)
                            .ok()?
                            .into_iter()
                            .find(|u| u.employee_id == o)
                            .map(|u| u.display_name)
                    });
                    return Ok(name.unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string()));
                }
                Ok(conversations::title(c, &conv)?.unwrap_or_default())
            })
            .await
            .unwrap_or_default()
    }

    /// Put the user's copy of a verified file into Received Files and record where
    /// it is, or why it could not be made. Never fails the transfer: the file stays
    /// in the application's store either way.
    async fn place_received(&self, row: &attachments::AttachmentRow, stored: &Path) {
        let root = PathBuf::from(self.received_dir().await.path);
        let folder = self.received_folder(row.conversation_id).await;
        let (name, src, id) = (row.name.clone(), stored.to_path_buf(), row.attachment_id);
        let placed = tokio::task::spawn_blocking(move || {
            crate::received::place(&root, &folder, &name, &src, &id)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let (path, error) = match placed {
            Ok(p) => (Some(p.display().to_string()), None),
            Err(e) => {
                warn!(file = %id.short(), "no copy in Received Files: {e}");
                (None, Some(e))
            }
        };
        let message = row.message_id;
        let now = qtonz_store::now_ms();
        if let Err(e) = self
            .store
            .run(move |c| {
                attachments::set_received(c, &id, &message, path.as_deref(), error.as_deref(), now)
            })
            .await
        {
            warn!("could not record the copy in Received Files: {e}");
        }
    }

    /// Every file received on this device, the most recently downloaded first.
    pub async fn received_files(&self) -> Vec<ReceivedFileView> {
        let loaded = self
            .store
            .run(|c| {
                Ok((
                    attachments::received(c, 2000)?,
                    qtonz_store::repo::directory::list_users(c)?,
                    conversations::list(c)?,
                ))
            })
            .await;
        let Ok((rows, users, convs)) = loaded else {
            return vec![];
        };
        let me = self
            .employee_id()
            .map(|e| e.to_string())
            .unwrap_or_default();
        let name_of = |emp: &str| {
            users
                .iter()
                .find(|u| u.employee_id == emp)
                .map(|u| u.display_name.clone())
                .unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string())
        };
        let list: Vec<ReceivedFileView> = rows
            .into_iter()
            .map(|r| {
                let source = crate::source::of_kind(&r.conversation_kind);
                let conversation_title = match source {
                    crate::source::DIRECT => convs
                        .iter()
                        .find(|c| c.conversation_id == r.attachment.conversation_id)
                        .and_then(|c| c.members.iter().find(|m| **m != me))
                        .map(|m| name_of(m))
                        .unwrap_or_else(|| name_of(&r.sender_employee)),
                    crate::source::NOTES => conversations::NOTES_TITLE.to_string(),
                    crate::source::DEPARTMENT
                    | crate::source::EVERYONE
                    | crate::source::SELECTED => "Broadcast".to_string(),
                    _ => r
                        .conversation_title
                        .clone()
                        .unwrap_or_else(|| "Conversation".into()),
                };
                // A chat deleted on this computer is not in the list any more.
                let listed = convs
                    .iter()
                    .any(|c| c.conversation_id == r.attachment.conversation_id);
                ReceivedFileView {
                    sender_name: name_of(&r.sender_employee),
                    conversation_title,
                    source: source.to_string(),
                    is_program: Self::is_executable(&r.attachment),
                    can_jump: r.message_visible
                        && listed
                        && !qtonz_store::repo::broadcasts::is_kind(&r.conversation_kind),
                    missing: false,
                    copy_missing: false,
                    location: None,
                    attachment: r.attachment,
                }
            })
            .collect();
        // What is really on disk, off the async threads.
        tokio::task::spawn_blocking(move || {
            list.into_iter()
                .map(|mut v| {
                    let copy = v
                        .attachment
                        .received_path
                        .as_deref()
                        .filter(|p| Path::new(p).is_file());
                    let own = v.attachment.local_path.as_deref().filter(|p| {
                        v.attachment.state == attachments::LOCAL && Path::new(p).is_file()
                    });
                    v.copy_missing =
                        v.attachment.received_path.is_some() && copy.is_none() && own.is_some();
                    v.missing = copy.is_none() && own.is_none();
                    v.location = copy.or(own).map(str::to_string);
                    v
                })
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    /// Open the folder of received files in the file manager (created if it is not
    /// there yet).
    pub async fn open_received_folder(&self) -> anyhow::Result<()> {
        let root = PathBuf::from(self.received_dir().await.path);
        std::fs::create_dir_all(&root)
            .map_err(|e| anyhow!("cannot open {}: {e}", root.display()))?;
        crate::platform::open_path(&root)?;
        Ok(())
    }

    /// "Download again" on the Received Files screen: put the copy back from the
    /// application's store when it still holds the file, otherwise fetch the file
    /// again from someone who has it.
    pub async fn restore_received(
        self: &Arc<Self>,
        message_id: &str,
        attachment_id: &str,
    ) -> anyhow::Result<()> {
        let message = EventId::parse(message_id).map_err(|_| anyhow!("invalid message id"))?;
        let id = hex_id(attachment_id)?;
        let row = self
            .store
            .run(move |c| attachments::get(c, &id, &message))
            .await?
            .ok_or_else(|| anyhow!("this file is no longer part of the conversation"))?;
        let own = row
            .local_path
            .clone()
            .filter(|p| row.state == attachments::LOCAL && Path::new(p).is_file())
            .map(PathBuf::from);
        match own {
            Some(path) => {
                self.place_received(&row, &path).await;
                self.attachment_changed(row.conversation_id);
                let after = self
                    .store
                    .run(move |c| attachments::get(c, &id, &message))
                    .await?;
                match after.and_then(|r| r.copy_error) {
                    Some(e) => bail!("Could not copy to Received Files: {e}"),
                    None => Ok(()),
                }
            }
            None => {
                if row.state == attachments::LOCAL {
                    self.store
                        .run(move |c| attachments::forget_local(c, &id))
                        .await?;
                    self.attachment_changed(row.conversation_id);
                }
                self.download_attachment(message_id, attachment_id).await
            }
        }
    }

    /* ------------------------------------------------------ notifications */

    /// What the popup shows for news about a file of a message, or `None` when
    /// nothing should be shown: notifications or the "Files" kind switched off, Do
    /// not disturb, a muted conversation.
    async fn file_notice_content(
        &self,
        row: &attachments::AttachmentRow,
        title: String,
        key: String,
    ) -> Option<NotificationContent> {
        let ui = self.config.read().await.ui.clone();
        if !ui.notifications_enabled || !ui.notify_files {
            return None;
        }
        if self.presence.lock().unwrap().manual == qtonz_proto::hello::Presence::DoNotDisturb {
            return None;
        }
        let (conv, message) = (row.conversation_id, row.message_id);
        let (muted, kind, place, sender) = self
            .store
            .run(move |c| {
                let kind = qtonz_store::repo::groups::kind(c, &conv)?.unwrap_or_default();
                let place = if kind == "dm" {
                    None
                } else {
                    conversations::title(c, &conv)?
                };
                let sender: Option<String> = c
                    .query_row(
                        "SELECT sender_employee FROM messages WHERE message_id = ?1",
                        [&message],
                        |r| r.get(0),
                    )
                    .ok();
                let sender = sender.and_then(|s| {
                    qtonz_store::repo::directory::list_users(c)
                        .ok()?
                        .into_iter()
                        .find(|u| u.employee_id == s)
                        .map(|u| u.display_name)
                });
                Ok((conversations::is_muted(c, &conv)?, kind, place, sender))
            })
            .await
            .ok()?;
        if muted {
            return None;
        }
        let source = crate::source::of_kind(&kind);
        let sender = sender.unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string());
        Some(NotificationContent {
            conversation_id: conv.to_string(),
            source: source.to_string(),
            title,
            body: format!(
                "From {sender} · {}",
                crate::received::format_bytes(row.size)
            ),
            category: "file".into(),
            category_label: crate::source::category_label("file", source).to_string(),
            sender,
            place: place.unwrap_or_default(),
            message_id: Some(message.to_string()),
            sound: ui.notification_sound,
            key,
        })
    }

    /// Announce that a transfer finished or failed on this device.
    async fn file_notice(&self, row: &attachments::AttachmentRow, title: String, key: String) {
        if let Some(n) = self.file_notice_content(row, title, key).await {
            self.bus.emit(CoreEvent::FileNotice(n));
        }
    }

    /// Answers about files have arrived. The sender's bubble shows every one of
    /// them; a popup is raised only where it is one person's answer to this
    /// employee and bad news: in a direct conversation, a file of ours that was
    /// declined or could not be received. Never in a group.
    pub(crate) async fn announce_file_responses(&self, events: Vec<EventId>) {
        let Some(me) = self.employee_id().map(|e| e.to_string()) else {
            return;
        };
        for event in events {
            let found = self
                .store
                .run({
                    let me = me.clone();
                    move |c| {
                        let Some(e) = qtonz_store::repo::events::get(c, &event)? else {
                            return Ok(None);
                        };
                        let Ok(body) = cbor::decode::<FileResponse>(&e.body) else {
                            return Ok(None);
                        };
                        if qtonz_store::repo::groups::kind(c, &e.conversation_id)?.as_deref()
                            != Some("dm")
                        {
                            return Ok(None);
                        }
                        let mine: bool = c
                            .query_row(
                                "SELECT sender_employee = ?2 FROM messages WHERE message_id = ?1 AND deleted_ms IS NULL",
                                (&body.message_id, &me),
                                |r| r.get(0),
                            )
                            .unwrap_or(false);
                        if !mine {
                            return Ok(None);
                        }
                        let who = qtonz_store::repo::directory::list_users(c)?
                            .into_iter()
                            .find(|u| u.employee_id == e.author_employee.as_str())
                            .map(|u| u.display_name);
                        Ok(attachments::get(c, &body.attachment_id, &body.message_id)?
                            .map(|row| (row, body.status, who)))
                    }
                })
                .await
                .ok()
                .flatten();
            let Some((row, status, who)) = found else {
                continue;
            };
            let who = who.unwrap_or_else(|| crate::UNKNOWN_EMPLOYEE.to_string());
            let title = match status {
                FileResponseStatus::Declined => format!("{who} declined {}", row.name),
                FileResponseStatus::Failed => format!("{who} could not receive {}", row.name),
                _ => continue,
            };
            if let Some(mut n) = self
                .file_notice_content(&row, title, format!("file-response:{event}"))
                .await
            {
                // The file is this employee's own: the card names the other person.
                n.body = crate::received::format_bytes(row.size);
                n.sender = who;
                self.bus.emit(CoreEvent::FileNotice(n));
            }
        }
    }

    /* ----------------------------------------------------------- opening */

    /// A file that is on this computer, and where to open it: the user's copy in
    /// Received Files when there is one, otherwise the application's own.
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
        if let Some(copy) = row
            .received_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
        {
            return Ok((row, copy));
        }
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
        // By the name it was sent with, by what its content is, and by the name of
        // the file that would actually be launched.
        if Self::is_executable(&row) || is_executable_name(&path.to_string_lossy()) {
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

/// The state a transfer is left in when it ended with `e` (not by the user's
/// doing) and `partial` bytes of it are on disk.
///
/// *Failed*: what arrived was not the file (checksum), or the holder would not
/// give it. *Interrupted*: the connection or the disk gave out part-way; what
/// arrived is kept and a retry continues from it. With nothing on disk there is
/// nothing to continue, so that is a failure too.
pub(crate) fn state_after(e: &FilesError, partial: u64) -> &'static str {
    match e {
        FilesError::Mismatch
        | FilesError::Refused(_)
        | FilesError::WrongPeer
        | FilesError::Proto(_)
        | FilesError::Cancelled => attachments::FAILED,
        FilesError::Io(_) | FilesError::Net(_) | FilesError::Invalid(_) => {
            if partial > 0 {
                attachments::INTERRUPTED
            } else {
                attachments::FAILED
            }
        }
    }
}

/// The speed shown: each new half-second sample moves it by three tenths, so one
/// slow or fast moment does not make the time remaining jump.
pub(crate) fn smoothed_speed(previous: u64, sample: f64) -> u64 {
    if previous == 0 {
        sample.max(0.0) as u64
    } else {
        (previous as f64 * 0.7 + sample.max(0.0) * 0.3) as u64
    }
}

/// Where attachments are kept for a data directory.
pub(crate) fn blob_store(paths: &crate::paths::AppPaths) -> BlobStore {
    BlobStore::new(paths.attachments_dir.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_connection_is_interrupted_and_a_wrong_file_is_failed() {
        let io = || FilesError::Io(std::io::Error::other("connection reset"));
        assert_eq!(state_after(&io(), 4096), attachments::INTERRUPTED);
        assert_eq!(
            state_after(&FilesError::Invalid("the transfer ended early".into()), 1),
            attachments::INTERRUPTED
        );
        // Nothing arrived: there is nothing to continue from.
        assert_eq!(state_after(&io(), 0), attachments::FAILED);
        // The bytes were not the file, or the holder refused: never "interrupted",
        // however much is on disk.
        assert_eq!(state_after(&FilesError::Mismatch, 0), attachments::FAILED);
        assert_eq!(
            state_after(&FilesError::Mismatch, 9999),
            attachments::FAILED
        );
        assert_eq!(
            state_after(&FilesError::Refused("not_found".into()), 9999),
            attachments::FAILED
        );
        assert_eq!(
            state_after(&FilesError::WrongPeer, 9999),
            attachments::FAILED
        );
    }

    #[test]
    fn the_speed_shown_follows_the_samples_without_jumping() {
        assert_eq!(
            smoothed_speed(0, 1000.0),
            1000,
            "the first sample is the speed"
        );
        assert_eq!(smoothed_speed(1000, 1000.0), 1000);
        assert_eq!(smoothed_speed(1000, 0.0), 700);
        assert_eq!(smoothed_speed(1000, 2000.0), 1300);
        assert_eq!(smoothed_speed(1000, -5.0), 700);
    }
}
