//! Protocol-wide constants. Changing any of these is a protocol change.

/// QCP protocol version carried in `HELLO` and in discovery announcements. Devices
/// with different versions do not connect to each other.
///
/// * 1: Phases 1-12.
/// * 2: event kind 30 (`BroadcastCreated`). A version 1 build cannot decode a batch
///   that contains it, so the two must not exchange events.
/// * 3: event kind 31 (`ChannelCreated`), for the same reason. No version 2 build was
///   ever installed outside development.
/// * 4: the modules of `docs/09` (the `NameChanges` frame among them).
/// * 5: event kind 9 (`FileResponse`, a recipient's answer to an offered file), for
///   the same reason as 2 and 3: every computer is updated together.
pub const PROTOCOL_VERSION: u16 = 5;

/// Default UDP port for discovery (configurable).
pub const DEFAULT_DISCOVERY_PORT: u16 = 37020;
/// Default TCP port for the TLS control/messaging channel (configurable).
pub const DEFAULT_MESSAGING_PORT: u16 = 37021;
/// Default TCP port for the TLS file-transfer channel (configurable).
pub const DEFAULT_FILE_PORT: u16 = 37022;

/// Default steady-state discovery announce interval.
pub const DEFAULT_DISCOVERY_INTERVAL_SECS: u64 = 10;
/// Allowed range for the discovery interval.
pub const DISCOVERY_INTERVAL_RANGE_SECS: (u64, u64) = (3, 120);
/// Announce burst offsets after start / interface change / wake (seconds).
pub const DISCOVERY_BURST_OFFSETS_SECS: [u64; 3] = [0, 1, 3];

/// QDP fixed header: magic "QDP" (3), version (1), type (1), reserved (3) = 8 bytes.
pub const QDP_MAGIC: [u8; 3] = *b"QDP";
pub const QDP_VERSION: u8 = 1;
pub const QDP_HEADER_LEN: usize = 8;
/// Discovery packets must never fragment: hard cap on the whole datagram.
pub const QDP_MAX_PACKET: usize = 512;
/// Maximum display name length carried in an announce.
pub const QDP_MAX_DISPLAY_NAME: usize = 32;

/// Maximum control frame size on the messaging port (length prefix excluded).
pub const MAX_CONTROL_FRAME: usize = 1024 * 1024;
/// File chunk payload size.
pub const FILE_CHUNK_SIZE: usize = 256 * 1024;
/// Maximum frame size on the file port (chunk + headroom for CBOR overhead).
pub const MAX_FILE_FRAME: usize = FILE_CHUNK_SIZE + 4096;
/// Maximum events per `EVENTS` frame.
pub const MAX_EVENTS_PER_FRAME: usize = 256;

/// TLS ALPN identifiers.
pub const ALPN_CONTROL: &[u8] = b"qcp/1";
pub const ALPN_FILE: &[u8] = b"qcp-file/1";

/// Heartbeat.
pub const HEARTBEAT_INTERVAL_SECS: u64 = 15;
pub const HEARTBEAT_TIMEOUT_SECS: u64 = 45;

/// Connection timeouts (LAN).
pub const TCP_CONNECT_TIMEOUT_SECS: u64 = 3;
pub const TLS_HANDSHAKE_TIMEOUT_SECS: u64 = 5;
pub const HELLO_TIMEOUT_SECS: u64 = 5;

/// Dial backoff schedule in seconds; the last value repeats.
pub const DIAL_BACKOFF_SECS: [u64; 5] = [2, 5, 15, 30, 60];

/// UUIDv5 namespace used to derive deterministic DM conversation ids.
/// Fixed, randomly generated once; never change.
pub const DM_NAMESPACE: uuid::Uuid = uuid::uuid!("7f2b1c9e-4d3a-4b8e-9f1a-2c6d8e0a5b31");

/// UUIDv5 namespace used to derive an employee's Notes to Self conversation id.
/// A namespace of its own, so that such an id can never be the id of a direct
/// conversation. Fixed, randomly generated once; never change.
pub const NOTES_NAMESPACE: uuid::Uuid = uuid::uuid!("c41e7a52-9b0d-4f63-8a27-5de1b3f9c806");
